//! Three-way merge (spec/SYNC.md, "Conflict handling").
//!
//! `base` is the version last synced, `local` this device's version and `remote` the server's
//! current one. The merging device writes after the remote version, so where both sides changed
//! the same thing, local wins; for note blocks the remote version is kept as a conflict copy
//! directly below.

use std::collections::{HashMap, HashSet};

use opennotes_core::{Block, NoteDocument};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::names::record_type;

fn index(document: &NoteDocument) -> HashMap<&str, &Block> {
    let mut map = HashMap::with_capacity(document.blocks.len());
    for block in &document.blocks {
        map.entry(block.id()).or_insert(block);
    }
    map
}

fn order(document: &NoteDocument) -> Vec<&str> {
    let mut seen = HashSet::new();
    document
        .blocks
        .iter()
        .map(Block::id)
        .filter(|id| seen.insert(*id))
        .collect()
}

/// Merges note documents by block id.
pub fn merge_documents(
    base: Option<&NoteDocument>,
    local: &NoteDocument,
    remote: &NoteDocument,
) -> NoteDocument {
    let empty = NoteDocument {
        version: local.version,
        ..NoteDocument::default()
    };
    let base = base.unwrap_or(&empty);
    let (b, l, r) = (index(base), index(local), index(remote));
    let (bo, lo, ro) = (order(base), order(local), order(remote));

    // Which version of each block survives, and the conflict copies to insert below blocks.
    let mut chosen: HashMap<&str, &Block> = HashMap::new();
    let mut copies: HashMap<&str, Block> = HashMap::new();
    for &id in lo.iter().chain(ro.iter()) {
        if chosen.contains_key(id) {
            continue;
        }
        let (bv, lv, rv) = (b.get(id), l.get(id), r.get(id));
        let pick = match (lv != bv, rv != bv) {
            (false, false) | (true, false) => lv,
            (false, true) => rv,
            (true, true) => match (lv, rv) {
                _ if lv == rv => lv,
                (None, changed) | (changed, None) => changed,
                (Some(mine), Some(theirs)) => {
                    let copy = conflict_copy(theirs);
                    if !l.contains_key(copy.id()) && !r.contains_key(copy.id()) {
                        copies.insert(id, copy);
                    }
                    Some(mine)
                }
            },
        };
        if let Some(block) = pick {
            chosen.insert(id, block);
        }
    }

    // Order: local's if only local reordered the blocks all three versions share, else remote's;
    // the other side's additions go after their nearest preceding block.
    let shared: HashSet<&str> = bo
        .iter()
        .copied()
        .filter(|id| l.contains_key(id) && r.contains_key(id))
        .collect();
    fn shared_order<'a>(o: &[&'a str], shared: &HashSet<&str>) -> Vec<&'a str> {
        o.iter().copied().filter(|id| shared.contains(id)).collect()
    }
    let base_shared = shared_order(&bo, &shared);
    let local_reordered = shared_order(&lo, &shared) != base_shared;
    let remote_reordered = shared_order(&ro, &shared) != base_shared;
    let (primary, secondary) = if local_reordered && !remote_reordered {
        (&lo, &ro)
    } else {
        (&ro, &lo)
    };
    let mut ids: Vec<&str> = primary
        .iter()
        .copied()
        .filter(|id| chosen.contains_key(id))
        .collect();
    let mut placed: HashSet<&str> = ids.iter().copied().collect();
    let mut previous: Option<&str> = None;
    let mut at_start = 0;
    for &id in secondary.iter() {
        if !chosen.contains_key(id) {
            continue;
        }
        if placed.insert(id) {
            let position = match previous {
                Some(p) => ids
                    .iter()
                    .position(|x| *x == p)
                    .map_or(ids.len(), |i| i + 1),
                None => {
                    at_start += 1;
                    at_start - 1
                }
            };
            ids.insert(position, id);
        }
        previous = Some(id);
    }

    let mut blocks = Vec::with_capacity(ids.len() + copies.len());
    for id in ids {
        blocks.push(chosen[id].clone());
        if let Some(copy) = copies.remove(id) {
            blocks.push(copy);
        }
    }
    // Note options: a local change wins, otherwise the remote value.
    let sort_checked = if local.sort_checked != base.sort_checked {
        local.sort_checked
    } else {
        remote.sort_checked
    };
    NoteDocument {
        version: local.version.max(remote.version),
        blocks,
        sort_checked,
    }
}

/// JSON with object keys sorted, compact (the input of conflict copy ids).
pub fn canonical_json(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                Value::Object(
                    keys.into_iter()
                        .map(|k| (k.clone(), sorted(&map[k])))
                        .collect(),
                )
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

/// The deterministic id of the conflict copy of `block` (a UUIDv8 from SHA-256).
pub fn conflict_copy_id(block: &Block) -> String {
    let json = serde_json::to_value(block).expect("blocks always serialize");
    let mut hash = Sha256::new();
    hash.update(b"open-notes/conflict-copy/v1\n");
    hash.update(block.id().as_bytes());
    hash.update(b"\n");
    hash.update(canonical_json(&json).as_bytes());
    let digest = hash.finalize();
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&digest[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x80;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &hex[0..8],
        &hex[8..12],
        &hex[12..16],
        &hex[16..20],
        &hex[20..32]
    )
}

/// A copy of `block` with its conflict copy id.
pub fn conflict_copy(block: &Block) -> Block {
    let id = conflict_copy_id(block);
    let mut json = serde_json::to_value(block).expect("blocks always serialize");
    if let Value::Object(map) = &mut json {
        map.insert("id".into(), Value::String(id));
    }
    serde_json::from_value(json).expect("a block with a new id is still a block")
}

fn field<'a>(map: &'a Map<String, Value>, key: &str) -> Option<&'a Value> {
    map.get(key).filter(|v| !v.is_null())
}

fn is_tombstone(record: &Map<String, Value>) -> bool {
    field(record, "deletedAt").is_some()
}

fn decode_document(value: Option<&Value>) -> Option<NoteDocument> {
    value.and_then(|v| serde_json::from_value(v.clone()).ok())
}

/// Merges two versions of a record (FORMAT.md JSON) field by field. Notes merge their `document`
/// by block id; a note tombstone loses against content changes made since `base`.
pub fn merge_records(
    record_type_name: &str,
    base: Option<&Value>,
    local: &Value,
    remote: &Value,
) -> Value {
    let (Some(l), Some(r)) = (local.as_object(), remote.as_object()) else {
        return local.clone();
    };
    let empty = Map::new();
    let b = base.and_then(Value::as_object).unwrap_or(&empty);
    let is_note = record_type_name == record_type::NOTE;
    let max = |key: &str, pick_max: bool| -> Option<Value> {
        match (
            field(l, key).and_then(Value::as_i64),
            field(r, key).and_then(Value::as_i64),
        ) {
            (Some(x), Some(y)) => Some(Value::from(if pick_max { x.max(y) } else { x.min(y) })),
            (x, y) => x.or(y).map(Value::from),
        }
    };

    if record_type_name == record_type::CLIP && (is_tombstone(l) || is_tombstone(r)) {
        // Deleting a clip is the user's explicit wish: the tombstone wins.
        let mut out = if is_tombstone(l) {
            l.clone()
        } else {
            r.clone()
        };
        for (key, pick_max) in [("updatedAt", true), ("createdAt", false)] {
            if let Some(v) = max(key, pick_max) {
                out.insert(key.into(), v);
            }
        }
        match field(l, "revision") {
            Some(revision) => out.insert("revision".into(), revision.clone()),
            None => out.remove("revision"),
        };
        return Value::Object(out);
    }

    if is_note && is_tombstone(l) != is_tombstone(r) {
        let alive = if is_tombstone(l) { r } else { l };
        if base.is_none() || field(alive, "document") != field(b, "document") {
            let mut out = alive.clone();
            if let Some(updated) = max("updatedAt", true) {
                out.insert("updatedAt".into(), updated);
            }
            if let Some(revision) = field(l, "revision") {
                out.insert("revision".into(), revision.clone());
            }
            return Value::Object(out);
        }
    }

    let mut out = Map::new();
    let keys = l.keys().chain(r.keys().filter(|k| !l.contains_key(*k)));
    for key in keys {
        let value = match key.as_str() {
            "revision" => field(l, key).cloned(),
            "updatedAt" => max(key, true),
            "createdAt" => max(key, false),
            "expiresAt" if record_type_name == record_type::CLIP => max(key, true),
            "views" if record_type_name == record_type::SETTINGS => {
                Some(merge_maps(field(b, key), field(l, key), field(r, key)))
            }
            "document" if is_note => {
                match (
                    decode_document(field(l, key)),
                    decode_document(field(r, key)),
                ) {
                    (Some(ld), Some(rd)) => {
                        let bd = decode_document(field(b, key));
                        serde_json::to_value(merge_documents(bd.as_ref(), &ld, &rd)).ok()
                    }
                    _ => field(l, key).cloned(),
                }
            }
            _ => {
                let (bv, lv) = (field(b, key), field(l, key));
                if lv != bv { lv } else { field(r, key) }.cloned()
            }
        };
        if let Some(value) = value {
            out.insert(key.clone(), value);
        }
    }
    Value::Object(out)
}

/// Merges two JSON objects key by key: local where it differs from base, otherwise remote (a key
/// removed on one side stays removed if the other side did not change it).
fn merge_maps(base: Option<&Value>, local: Option<&Value>, remote: Option<&Value>) -> Value {
    let empty = Map::new();
    let obj = |v: Option<&Value>| v.and_then(Value::as_object).unwrap_or(&empty).clone();
    let (b, l, r) = (obj(base), obj(local), obj(remote));
    let mut out = Map::new();
    for key in l.keys().chain(r.keys().filter(|k| !l.contains_key(*k))) {
        let (bv, lv) = (b.get(key), l.get(key));
        if let Some(v) = if lv != bv { lv } else { r.get(key) } {
            out.insert(key.clone(), v.clone());
        }
    }
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use opennotes_core::{BlockStyle, RichText, TextBlock};
    use serde_json::json;

    fn text(id: &str, s: &str) -> Block {
        Block::Text(TextBlock {
            id: id.into(),
            ..TextBlock::new(BlockStyle::Body, RichText::plain(s))
        })
    }

    fn doc(blocks: &[(&str, &str)]) -> NoteDocument {
        NoteDocument::new(blocks.iter().map(|(id, s)| text(id, s)).collect())
    }

    fn texts(d: &NoteDocument) -> Vec<String> {
        d.blocks
            .iter()
            .map(|b| b.as_text().unwrap().content.text.clone())
            .collect()
    }

    #[test]
    fn different_blocks_merge_cleanly() {
        let base = doc(&[("a", "1"), ("b", "2"), ("c", "3")]);
        let local = doc(&[("a", "1 local"), ("b", "2"), ("c", "3")]);
        let remote = doc(&[("a", "1"), ("b", "2"), ("c", "3 remote"), ("d", "4")]);
        let merged = merge_documents(Some(&base), &local, &remote);
        assert_eq!(texts(&merged), ["1 local", "2", "3 remote", "4"]);
    }

    #[test]
    fn same_block_keeps_a_copy_below() {
        let base = doc(&[("a", "x"), ("b", "y")]);
        let local = doc(&[("a", "x local"), ("b", "y")]);
        let remote = doc(&[("a", "x remote"), ("b", "y")]);
        let merged = merge_documents(Some(&base), &local, &remote);
        assert_eq!(texts(&merged), ["x local", "x remote", "y"]);
        // Merging again with the merged result on the other side is stable.
        let again = merge_documents(Some(&remote), &merged, &remote);
        assert_eq!(again, merged);
        // Both devices derive the same copy id.
        let copy_id = merged.blocks[1].id().to_owned();
        assert_eq!(copy_id, conflict_copy_id(&text("a", "x remote")));
        assert_eq!(&copy_id[14..15], "8");
    }

    #[test]
    fn deletion_loses_against_edit() {
        let base = doc(&[("a", "x"), ("b", "y")]);
        let local = doc(&[("b", "y")]);
        let remote = doc(&[("a", "x edited"), ("b", "y")]);
        assert_eq!(
            texts(&merge_documents(Some(&base), &local, &remote)),
            ["x edited", "y"]
        );
        assert_eq!(
            texts(&merge_documents(Some(&base), &remote, &local)),
            ["x edited", "y"]
        );
    }

    #[test]
    fn additions_follow_their_predecessor() {
        let base = doc(&[("a", "1"), ("b", "2")]);
        let local = doc(&[
            ("n0", "new first"),
            ("a", "1"),
            ("n1", "after a"),
            ("b", "2"),
        ]);
        let remote = doc(&[("a", "1"), ("b", "2"), ("r", "remote end")]);
        assert_eq!(
            texts(&merge_documents(Some(&base), &local, &remote)),
            ["new first", "1", "after a", "2", "remote end"]
        );
    }

    #[test]
    fn local_reorder_wins_when_remote_kept_order() {
        let base = doc(&[("a", "1"), ("b", "2"), ("c", "3")]);
        let local = doc(&[("c", "3"), ("a", "1"), ("b", "2")]);
        let remote = doc(&[("a", "1"), ("b", "2 edited"), ("c", "3")]);
        assert_eq!(
            texts(&merge_documents(Some(&base), &local, &remote)),
            ["3", "1", "2 edited"]
        );
    }

    #[test]
    fn without_base_both_versions_survive() {
        let local = doc(&[("a", "same"), ("b", "mine")]);
        let remote = doc(&[("a", "same"), ("b", "theirs")]);
        assert_eq!(
            texts(&merge_documents(None, &local, &remote)),
            ["same", "mine", "theirs"]
        );
    }

    #[test]
    fn record_fields_merge_and_timestamps() {
        let base = json!({"id": "f", "name": "Old", "sortOrder": 1, "createdAt": 5, "updatedAt": 10, "revision": 3});
        let local = json!({"id": "f", "name": "Old", "sortOrder": 2, "createdAt": 5, "updatedAt": 20, "revision": 7});
        let remote = json!({"id": "f", "name": "New", "sortOrder": 1, "createdAt": 4, "updatedAt": 15, "revision": 1, "future": true});
        let merged = merge_records("folder", Some(&base), &local, &remote);
        assert_eq!(
            merged,
            json!({"id": "f", "name": "New", "sortOrder": 2, "createdAt": 4, "updatedAt": 20, "revision": 7, "future": true})
        );
    }

    #[test]
    fn note_tombstone_loses_against_new_content() {
        let d = |s: &str| serde_json::to_value(doc(&[("a", s)])).unwrap();
        let base =
            json!({"id": "n", "document": d("x"), "createdAt": 1, "updatedAt": 1, "revision": 1});
        let local = json!({"id": "n", "document": d("x typed"), "createdAt": 1, "updatedAt": 3, "revision": 2});
        let remote = json!({"id": "n", "document": {"version": 1, "blocks": []}, "createdAt": 1, "updatedAt": 2, "deletedAt": 2, "revision": 1});
        let merged = merge_records("note", Some(&base), &local, &remote);
        assert_eq!(merged, local);
        // Without local content changes the tombstone wins.
        let untouched = json!({"id": "n", "document": d("x"), "pinned": true, "createdAt": 1, "updatedAt": 3, "revision": 2});
        let merged = merge_records("note", Some(&base), &untouched, &remote);
        assert_eq!(merged["deletedAt"], json!(2));
        assert_eq!(merged["document"]["blocks"], json!([]));
    }

    #[test]
    fn clips_keep_the_later_expiry_and_tombstones_win() {
        let base = json!({"id": "c", "text": "x", "createdAt": 1, "updatedAt": 1, "expiresAt": 100, "revision": 1});
        let local = json!({"id": "c", "text": "x", "createdAt": 1, "updatedAt": 5, "expiresAt": 105, "revision": 2});
        let remote = json!({"id": "c", "text": "x", "createdAt": 1, "updatedAt": 9, "expiresAt": 109, "revision": 1});
        let merged = merge_records("clip", Some(&base), &local, &remote);
        assert_eq!(
            (merged["updatedAt"].clone(), merged["expiresAt"].clone()),
            (json!(9), json!(109))
        );
        let deleted = json!({"id": "c", "text": "", "createdAt": 1, "updatedAt": 3, "expiresAt": 100, "deletedAt": 3, "revision": 1});
        let merged = merge_records("clip", Some(&base), &local, &deleted);
        assert_eq!(merged["deletedAt"], json!(3));
        assert_eq!(merged["text"], json!(""));
        assert_eq!(merged["revision"], json!(2));
    }

    #[test]
    fn settings_views_merge_per_list() {
        let base = json!({"id": "settings", "views": {"all": {"sort": "edited", "group": true}}});
        let local = json!({"id": "settings", "clipLifetimeMinutes": 5, "views": {"all": {"sort": "title", "group": true}}});
        let remote = json!({"id": "settings", "showSubfolderNotes": false, "views": {"all": {"sort": "edited", "group": true}, "notes": {"sort": "created", "group": false}}});
        let merged = merge_records("settings", Some(&base), &local, &remote);
        assert_eq!(
            merged,
            json!({"id": "settings", "clipLifetimeMinutes": 5, "showSubfolderNotes": false,
                   "views": {"all": {"sort": "title", "group": true}, "notes": {"sort": "created", "group": false}}})
        );
    }
}
