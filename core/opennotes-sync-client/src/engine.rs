//! One sync pass (spec/SYNC.md, "Client sync engine") on any [`SyncStorage`] (decision 0009):
//! pull and merge, push dirty records with compare-and-swap (blobs first), download missing
//! images, and after a key rotation re-encrypt what is still stored with an older key. Other
//! files are downloaded on demand ([`download_blob`], decision 0018).

use std::collections::HashSet;

use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::keys::Keyring;
use opennotes_sync::merge;
use opennotes_sync::names::record_type;
use opennotes_sync::protocol::{
    Envelope, MAX_ENVELOPE_BYTES, MAX_PUSH_BYTES, MAX_PUSH_ENVELOPES, PushResult, error_code,
};
use opennotes_sync::records::{expires_at, is_deleted, normalize, without_revision};
use opennotes_sync::storage::{RecordState, SyncStorage};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::account;
use crate::http::HttpClient;
use crate::{Result, SyncError};

/// What a pass did. `changed` lists records written from the server (for refreshing the UI).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub pulled: usize,
    pub pushed: usize,
    pub conflicts: usize,
    pub blobs_uploaded: usize,
    pub blobs_downloaded: usize,
    /// Envelopes and blobs moved to the new key after a rotation.
    pub reencrypted: usize,
    /// `(type, id)` of records changed by remote versions.
    pub changed: Vec<(String, String)>,
    /// Records the server refused or envelopes that could not be read; sync goes on without them.
    pub problems: Vec<String>,
    /// The account's cloud storage is full: some changes stayed on this device (they go out
    /// on a later pass once there is space).
    pub storage_full: bool,
}

impl SyncReport {
    pub fn changed_notes(&self) -> impl Iterator<Item = &str> {
        self.changed
            .iter()
            .filter(|(t, _)| t == record_type::NOTE)
            .map(|(_, id)| id.as_str())
    }
}

/// Push rounds in a row without any accepted record before a pass gives up (conflicts need a
/// second round; more means something keeps failing). Rounds that make progress don't count.
const MAX_IDLE_PUSH_ROUNDS: usize = 8;
/// Request body budget for one push: the server accepts [`MAX_PUSH_BYTES`]; Base64 and JSON
/// overhead are estimated, so stay well below.
const PUSH_BUDGET: usize = MAX_PUSH_BYTES * 3 / 4;

/// Estimated size of a record's envelope in a push request (Base64 of nonce, encoding byte,
/// JSON and tag, plus the envelope's fields).
fn envelope_size(json_len: usize) -> usize {
    (json_len + 1 + 28) * 4 / 3 + 512
}
/// Attempts to apply a remote version while the user keeps changing the same record.
const MAX_APPLY_ATTEMPTS: usize = 5;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn parse(json: &str) -> Result<Value> {
    serde_json::from_str(json).map_err(|e| SyncError::Core(e.into()))
}

/// A dirty record ready to be sealed.
struct Outgoing {
    record_type: String,
    id: String,
    local_revision: i64,
    deleted: bool,
    /// Clips: when the server may delete the record.
    expires_at: Option<i64>,
    /// Normalized FORMAT.md JSON.
    json: String,
    state: RecordState,
    needs_blob: bool,
}

/// Runs one pass for the account stored in `store`. If the server no longer knows this device
/// (it was removed), its sync data is deleted and [`SyncError::Removed`] returned; notes stay.
pub fn sync_once(store: &mut dyn SyncStorage) -> Result<SyncReport> {
    match pass(store) {
        Err(SyncError::Unauthorized) => {
            account::forget(store)?;
            Err(SyncError::Removed)
        }
        other => other,
    }
}

/// The local keyring, read again after it changed.
fn keyring(store: &dyn SyncStorage) -> Result<Keyring> {
    Ok(store
        .account()?
        .ok_or(SyncError::NotConfigured)?
        .keyring()?)
}

fn pass(store: &mut dyn SyncStorage) -> Result<SyncReport> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    // Secrets that don't read are a protocol 1 account (a bare key): it can't sync any more.
    let mut key = account.keyring().map_err(|_| SyncError::Unauthorized)?;
    let mut report = SyncReport::default();

    retry_unreadable(store, &key, &mut report)?;
    let mut last_seq = pull_all(store, &client, &mut key, account.last_seq, &mut report)?;

    let mut refused: HashSet<(String, String)> = HashSet::new();
    let mut idle_rounds = 0;
    while idle_rounds < MAX_IDLE_PUSH_ROUNDS {
        let outgoing = outgoing(store, &mut refused, &mut report)?;
        if outgoing.is_empty() {
            break;
        }
        for record in outgoing.iter().filter(|r| r.needs_blob) {
            if let Some(bytes) = store.attachment_bytes(&record.id)? {
                let blob = envelope::seal_blob(&key, &record.id, &bytes)?;
                match client.put_blob(&record.id, &blob) {
                    Err(SyncError::Server { code, .. }) if code == error_code::QUOTA_EXCEEDED => {
                        // No room for the bytes: the record waits too (it must not arrive
                        // without its blob).
                        report.storage_full = true;
                        refused.insert((record.record_type.clone(), record.id.clone()));
                        continue;
                    }
                    result => result?,
                }
                store.set_record_state(
                    &record.record_type,
                    &record.id,
                    &RecordState {
                        blob_uploaded: true,
                        ..record.state.clone()
                    },
                )?;
                report.blobs_uploaded += 1;
            }
        }
        let outgoing: Vec<_> = outgoing
            .into_iter()
            .filter(|r| !refused.contains(&(r.record_type.clone(), r.id.clone())))
            .collect();
        if outgoing.is_empty() {
            // All waiting for room; the next round takes the records after them.
            continue;
        }
        let envelopes = outgoing
            .iter()
            .map(|r| {
                envelope::seal_snapshot(
                    &key,
                    &SnapshotInput {
                        record_type: &r.record_type,
                        id: &r.id,
                        base_revision: r.state.server_revision,
                        deleted: r.deleted,
                        expires_at: r.expires_at,
                        record_json: &r.json,
                    },
                )
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let response = client.push(envelopes)?;
        let mut accepted = 0i64;
        for (record, result) in outgoing.iter().zip(response.results) {
            match result {
                PushResult::Ok { revision, .. } => {
                    mark_pushed(store, record, revision)?;
                    report.pushed += 1;
                    accepted += 1;
                }
                PushResult::Conflict {
                    current: Some(current),
                } => {
                    report.conflicts += 1;
                    if current.revision <= record.state.server_revision {
                        // The server lost newer versions of this record: our base is not on
                        // the server any more, merge without it.
                        store.set_record_state(
                            &record.record_type,
                            &record.id,
                            &RecordState::default(),
                        )?;
                    }
                    apply_envelope(store, &key, &current, &mut report)?;
                }
                PushResult::Conflict { current: None } => {
                    store.set_record_state(
                        &record.record_type,
                        &record.id,
                        &RecordState::default(),
                    )?;
                }
                PushResult::Rejected { error, .. } if error == error_code::STALE_KEY => {
                    // Rotated meanwhile: read the new key; the next round seals again.
                    if !account::refresh_keyring(store, &client)? {
                        refused.insert((record.record_type.clone(), record.id.clone()));
                    }
                    key = keyring(store)?;
                }
                PushResult::Rejected { error, .. } if error == error_code::QUOTA_EXCEEDED => {
                    report.storage_full = true;
                    refused.insert((record.record_type.clone(), record.id.clone()));
                }
                PushResult::Rejected { error, message } => {
                    refused.insert((record.record_type.clone(), record.id.clone()));
                    report.problems.push(format!(
                        "{} {} refused by the server: {error} {message}",
                        record.record_type, record.id
                    ));
                }
                PushResult::Unknown => {
                    refused.insert((record.record_type.clone(), record.id.clone()));
                }
            }
        }
        if accepted == 0 {
            idle_rounds += 1;
        } else {
            idle_rounds = 0;
        }
        // Without writes of other devices in between, the accepted envelopes got exactly the
        // seqs after ours, so there is nothing new to pull.
        if accepted > 0 && response.seq == last_seq + accepted {
            last_seq = response.seq;
            store.set_last_seq(last_seq)?;
        }
    }
    if key.versions().count() > 1 {
        reencrypt(store, &client, &mut key, &mut report)?;
    }
    // Writes of other devices interleaved with ours: pull them (our own come back and are skipped).
    pull_all(store, &client, &mut key, last_seq, &mut report)?;

    download_blobs(store, &client, &key, &mut report)?;
    Ok(report)
}

/// After a rotation (spec/SYNC.md, "Key rotation"): seals envelopes and blobs still stored with
/// an older key again with the current one. When nothing is left, the admin device gives every
/// device a box with only the current key, and this device reads its box again.
fn reencrypt(
    store: &mut dyn SyncStorage,
    client: &HttpClient,
    key: &mut Keyring,
    report: &mut SyncReport,
) -> Result<()> {
    loop {
        let stale = client.stale()?;
        if stale.envelopes.is_empty() && stale.blobs.is_empty() {
            match account::drop_old_keys(store, client) {
                Ok(()) | Err(SyncError::AdminDevice(_)) => {}
                Err(e) => return Err(e),
            }
            account::refresh_keyring(store, client)?;
            *key = keyring(store)?;
            return Ok(());
        }
        let before = report.reencrypted;
        let mut batch = Vec::new();
        let mut bytes = 0;
        for old in &stale.envelopes {
            let Ok(json) = envelope::open_envelope(key, old) else {
                continue;
            };
            let sealed = envelope::seal_snapshot(
                key,
                &SnapshotInput {
                    record_type: &old.record_type,
                    id: &old.id,
                    base_revision: old.revision,
                    deleted: old.deleted,
                    expires_at: old.expires_at,
                    record_json: &json,
                },
            )?;
            let size = envelope_size(json.len());
            if !batch.is_empty() && bytes + size > PUSH_BUDGET {
                report.reencrypted += push_reencrypted(client, std::mem::take(&mut batch))?;
                bytes = 0;
            }
            bytes += size;
            batch.push(sealed);
        }
        if !batch.is_empty() {
            report.reencrypted += push_reencrypted(client, batch)?;
        }
        for id in &stale.blobs {
            let Some(blob) = client.get_blob(id)? else {
                continue;
            };
            let Ok(bytes) = envelope::open_blob(key, id, &blob) else {
                continue;
            };
            client.replace_blob(id, &envelope::seal_blob(key, id, &bytes)?)?;
            report.reencrypted += 1;
        }
        if report.reencrypted == before {
            // Nothing could be moved (unreadable or changing): try again next pass.
            report
                .problems
                .push("some data on the server could not be re-encrypted yet".into());
            return Ok(());
        }
    }
}

/// Pushes re-sealed envelopes; conflicts mean another device wrote a newer version (already with
/// the new key). Returns how many were accepted.
fn push_reencrypted(client: &HttpClient, envelopes: Vec<Envelope>) -> Result<usize> {
    let response = client.push(envelopes)?;
    Ok(response
        .results
        .iter()
        .filter(|r| matches!(r, PushResult::Ok { .. }))
        .count())
}

/// Dirty records for one push request: at most [`MAX_PUSH_ENVELOPES`] and about
/// [`PUSH_BUDGET`] bytes. Tombstones of records the server never had are settled locally instead
/// of being sent; records too large for the server are reported and skipped.
fn outgoing(
    store: &mut dyn SyncStorage,
    refused: &mut HashSet<(String, String)>,
    report: &mut SyncReport,
) -> Result<Vec<Outgoing>> {
    let limit = (MAX_PUSH_ENVELOPES + refused.len()) as u32;
    let mut out = Vec::new();
    let mut bytes = 0;
    for dirty in store.dirty_records(limit)? {
        if out.len() >= MAX_PUSH_ENVELOPES
            || refused.contains(&(dirty.record_type.clone(), dirty.id.clone()))
        {
            continue;
        }
        let Some(local) = store.record(&dirty.record_type, &dirty.id)? else {
            continue;
        };
        let value = normalize(&dirty.record_type, &dirty.id, &parse(&local.json)?)?;
        let deleted = is_deleted(&value);
        let expires = expires_at(&value);
        if expires.is_some_and(|t| t <= now()) {
            // Expired: never sent; the client removes it on its own.
            refused.insert((dirty.record_type, dirty.id));
            continue;
        }
        let state = store
            .record_state(&dirty.record_type, &dirty.id)?
            .unwrap_or_default();
        if deleted && state.server_revision == 0 {
            store.mark_synced(&dirty.record_type, &dirty.id, local.revision)?;
            continue;
        }
        let json = value.to_string();
        // Large records are compressed before sealing, so measure what is actually sent.
        if json.len() + 1 + 28 > MAX_ENVELOPE_BYTES
            && envelope::payload(&json).len() + 28 > MAX_ENVELOPE_BYTES
        {
            report.problems.push(format!(
                "{} {} is too large to sync ({} MB, the limit is {} MB)",
                dirty.record_type,
                dirty.id,
                json.len() / (1024 * 1024),
                MAX_ENVELOPE_BYTES / (1024 * 1024)
            ));
            refused.insert((dirty.record_type, dirty.id));
            continue;
        }
        let size = envelope_size(json.len());
        if !out.is_empty() && bytes + size > PUSH_BUDGET {
            break;
        }
        bytes += size;
        let needs_blob = has_blob(&dirty.record_type, &value)
            && !deleted
            && !state.blob_uploaded
            && store.has_attachment_bytes(&dirty.id)?;
        out.push(Outgoing {
            record_type: dirty.record_type,
            id: dirty.id,
            local_revision: local.revision,
            deleted,
            expires_at: expires,
            json,
            state,
            needs_blob,
        });
    }
    Ok(out)
}

/// The server accepted `record` as `server_revision`.
fn mark_pushed(store: &mut dyn SyncStorage, record: &Outgoing, server_revision: i64) -> Result<()> {
    store.mark_synced(&record.record_type, &record.id, record.local_revision)?;
    if record.record_type == record_type::NOTE
        && !record.deleted
        && store.record(&record.record_type, &record.id)?.is_none()
    {
        // Deleted for good while the push was on its way: send a tombstone next time.
        let mut note = parse(&record.json)?;
        let now = now();
        if let Value::Object(map) = &mut note {
            map.insert(
                "document".into(),
                serde_json::json!({ "version": 1, "blocks": [] }),
            );
            map.remove("locked");
            map.insert("deletedAt".into(), now.into());
            map.insert("updatedAt".into(), now.into());
        }
        store.write_record(&record.record_type, &note.to_string(), None, false)?;
    }
    store.set_record_state(
        &record.record_type,
        &record.id,
        &RecordState {
            server_revision,
            base: Some(record.json.clone()),
            blob_uploaded: record.state.blob_uploaded || record.needs_blob,
        },
    )?;
    Ok(())
}

/// Applies a remote version: not dirty locally → written as is; dirty → merged with the last
/// synced version as base and kept dirty unless the merge equals the remote version. Versions
/// this device already has are ignored. Returns whether anything changed.
pub fn apply_remote(
    store: &mut dyn SyncStorage,
    record_type_name: &str,
    id: &str,
    server_revision: i64,
    json: &str,
) -> Result<bool> {
    let remote = normalize(record_type_name, id, &parse(json)?)?;
    if expires_at(&remote).is_some_and(|t| t <= now()) {
        // Expired on the way (or a server that does not sweep): drop it.
        return Ok(false);
    }
    let remote_json = remote.to_string();
    for _ in 0..MAX_APPLY_ATTEMPTS {
        let state = store.record_state(record_type_name, id)?;
        if state
            .as_ref()
            .is_some_and(|s| server_revision <= s.server_revision)
        {
            return Ok(false);
        }
        let written = match store.record(record_type_name, id)? {
            Some(local) if local.is_dirty() => {
                let base = state
                    .as_ref()
                    .and_then(|s| s.base.as_deref())
                    .map(parse)
                    .transpose()?;
                let local_value = parse(&local.json)?;
                let merged =
                    merge::merge_records(record_type_name, base.as_ref(), &local_value, &remote);
                let merged = normalize(record_type_name, id, &merged)?;
                let clean = without_revision(&merged) == without_revision(&remote);
                store.write_record(
                    record_type_name,
                    &merged.to_string(),
                    Some(local.revision),
                    clean,
                )?
            }
            Some(local) => {
                store.write_record(record_type_name, &remote_json, Some(local.revision), true)?
            }
            None => store.write_record(record_type_name, &remote_json, None, true)?,
        };
        if written {
            store.set_record_state(
                record_type_name,
                id,
                &RecordState {
                    server_revision,
                    base: Some(remote_json),
                    // Another device uploaded the record, so its blob is on the server.
                    blob_uploaded: has_blob(record_type_name, &remote)
                        || state.is_some_and(|s| s.blob_uploaded),
                },
            )?;
            return Ok(true);
        }
        // Changed locally between reading and writing: read again and merge.
    }
    Err(SyncError::Core(opennotes_core::Error::Io(format!(
        "{record_type_name} {id} keeps changing, try again later"
    ))))
}

/// Pulls everything after `after` and returns the new seq. Reads the key box first when the
/// server has a newer key than `key`.
fn pull_all(
    store: &mut dyn SyncStorage,
    client: &HttpClient,
    key: &mut Keyring,
    mut after: i64,
    report: &mut SyncReport,
) -> Result<i64> {
    loop {
        let page = client.pull(after)?;
        if page.key_version > key.current_version() {
            account::refresh_keyring(store, client)?;
            *key = keyring(store)?;
        }
        if page.seq < after {
            // The server knows less than we do: it was restored from an older backup.
            report.problems.push(
                "the server went back in time (restored backup?): merging everything again".into(),
            );
            store.reset_sync_state()?;
            store.set_last_seq(0)?;
            after = 0;
            continue;
        }
        for envelope in &page.envelopes {
            report.pulled += 1;
            apply_envelope(store, key, envelope, report)?;
        }
        if page.seq != after {
            after = page.seq;
            store.set_last_seq(after)?;
        }
        if !page.more {
            return Ok(after);
        }
    }
}

fn is_known_type(name: &str) -> bool {
    record_type::ALL.contains(&name)
}

/// Decrypts and applies one envelope; unreadable ones are kept for a later version.
fn apply_envelope(
    store: &mut dyn SyncStorage,
    key: &Keyring,
    envelope: &Envelope,
    report: &mut SyncReport,
) -> Result<()> {
    let keep = |store: &mut dyn SyncStorage| -> Result<()> {
        let json = serde_json::to_string(envelope).map_err(|e| SyncError::Core(e.into()))?;
        store.keep_unreadable(&envelope.record_type, &envelope.id, &json)?;
        Ok(())
    };
    if !is_known_type(&envelope.record_type) {
        return keep(store);
    }
    match envelope::open_envelope(key, envelope) {
        Ok(json) => {
            match apply_remote(
                store,
                &envelope.record_type,
                &envelope.id,
                envelope.revision,
                &json,
            ) {
                Ok(true) => {
                    report
                        .changed
                        .push((envelope.record_type.clone(), envelope.id.clone()));
                    Ok(())
                }
                Ok(false) => Ok(()),
                Err(SyncError::Core(
                    e @ (opennotes_core::Error::InvalidData(_)
                    | opennotes_core::Error::Unsupported(_)),
                )) => {
                    report.problems.push(format!(
                        "{} {} could not be applied: {e}",
                        envelope.record_type, envelope.id
                    ));
                    Ok(())
                }
                Err(e) => Err(e),
            }
        }
        Err(opennotes_core::Error::Unsupported(_)) => keep(store),
        Err(e) => {
            // Wrong key or tampered: never apply, never stop the whole sync for it.
            report.problems.push(format!(
                "{} {} could not be decrypted: {e}",
                envelope.record_type, envelope.id
            ));
            Ok(())
        }
    }
}

/// Envelopes kept by an older version are applied once this version can read them.
fn retry_unreadable(
    store: &mut dyn SyncStorage,
    key: &Keyring,
    report: &mut SyncReport,
) -> Result<()> {
    for json in store.unreadable()? {
        let Ok(envelope) = serde_json::from_str::<Envelope>(&json) else {
            continue;
        };
        if !is_known_type(&envelope.record_type) {
            continue;
        }
        if let Ok(record) = envelope::open_envelope(key, &envelope) {
            store.remove_unreadable(&envelope.record_type, &envelope.id)?;
            if apply_remote(
                store,
                &envelope.record_type,
                &envelope.id,
                envelope.revision,
                &record,
            )? {
                report
                    .changed
                    .push((envelope.record_type.clone(), envelope.id.clone()));
            }
        }
    }
    Ok(())
}

/// Whether a record has a blob: attachments and clips with a file (decision 0018).
fn has_blob(record_type_name: &str, value: &Value) -> bool {
    match record_type_name {
        record_type::ATTACHMENT => true,
        record_type::CLIP => value.get("file").is_some_and(Value::is_object),
        _ => false,
    }
}

/// The file description of a record with a blob: the attachment itself, a clip's `file`.
fn file_of(store: &dyn SyncStorage, record_type_name: &str, id: &str) -> Result<Option<Value>> {
    let Some(local) = store.record(record_type_name, id)? else {
        return Ok(None);
    };
    let value = parse(&local.json)?;
    Ok(match record_type_name {
        record_type::CLIP => value.get("file").filter(|f| f.is_object()).cloned(),
        _ => Some(value),
    })
}

fn is_image(file: &Value) -> bool {
    file.get("mimeType")
        .and_then(Value::as_str)
        .is_some_and(|m| m.starts_with("image/"))
}

/// Living attachments and file clips known from the server whose bytes are not on this device
/// yet; with `images_only`, only images (a pass downloads those, other files on demand).
fn missing_blobs(store: &dyn SyncStorage, images_only: bool) -> Result<Vec<(String, String)>> {
    let mut missing = Vec::new();
    let candidates = store
        .living_attachments()?
        .into_iter()
        .map(|id| (record_type::ATTACHMENT, id))
        .chain(
            store
                .living_file_clips()?
                .into_iter()
                .map(|id| (record_type::CLIP, id)),
        );
    for (record_type_name, id) in candidates {
        let on_server = store
            .record_state(record_type_name, &id)?
            .is_some_and(|s| s.server_revision > 0);
        if !on_server || store.has_attachment_bytes(&id)? {
            continue;
        }
        if images_only && !file_of(store, record_type_name, &id)?.is_some_and(|f| is_image(&f)) {
            continue;
        }
        missing.push((record_type_name.to_owned(), id));
    }
    Ok(missing)
}

/// Downloads, decrypts and checks one blob and stores its bytes. `Ok(false)`: not on the server.
fn fetch_blob(
    store: &mut dyn SyncStorage,
    client: &HttpClient,
    key: &Keyring,
    record_type_name: &str,
    id: &str,
) -> Result<bool> {
    let Some(blob) = client.get_blob(id)? else {
        return Ok(false);
    };
    let bytes = envelope::open_blob(key, id, &blob).map_err(|e| {
        SyncError::Core(opennotes_core::Error::InvalidData(format!(
            "{record_type_name} {id} could not be decrypted: {e}"
        )))
    })?;
    let expected = file_of(store, record_type_name, id)?
        .and_then(|f| f.get("sha256").and_then(Value::as_str).map(str::to_owned))
        .unwrap_or_default();
    let actual: String = Sha256::digest(&bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    if !expected.is_empty() && expected != actual {
        return Err(SyncError::Core(opennotes_core::Error::InvalidData(
            format!("{record_type_name} {id} does not match its checksum"),
        )));
    }
    store.put_attachment_bytes(id, &bytes)?;
    Ok(true)
}

/// Downloads the missing images of a pass. Problems with one blob don't stop the others.
fn download_blobs(
    store: &mut dyn SyncStorage,
    client: &HttpClient,
    key: &Keyring,
    report: &mut SyncReport,
) -> Result<()> {
    for (record_type_name, id) in missing_blobs(store, true)? {
        match fetch_blob(store, client, key, &record_type_name, &id) {
            Ok(true) => {
                report.blobs_downloaded += 1;
                report.changed.push((record_type_name, id));
            }
            Ok(false) => {}
            Err(SyncError::Core(e)) => report.problems.push(e.to_string()),
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Downloads the bytes of one attachment or file clip on demand (preview → "Download",
/// decision 0018). Returns `Ok(false)` if the server does not have them (yet).
pub fn download_blob(
    store: &mut dyn SyncStorage,
    record_type_name: &str,
    id: &str,
) -> Result<bool> {
    if store.has_attachment_bytes(id)? {
        return Ok(true);
    }
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    let key = account.keyring().map_err(|_| SyncError::Unauthorized)?;
    fetch_blob(store, &client, &key, record_type_name, id)
}

/// Downloads every missing file (before a backup export, so it is complete). Returns how many
/// were downloaded; files that fail are left out.
pub fn download_all_blobs(store: &mut dyn SyncStorage) -> Result<usize> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    let key = account.keyring().map_err(|_| SyncError::Unauthorized)?;
    let mut downloaded = 0;
    for (record_type_name, id) in missing_blobs(store, false)? {
        match fetch_blob(store, &client, &key, &record_type_name, &id) {
            Ok(true) => downloaded += 1,
            Ok(false) | Err(SyncError::Core(_)) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(downloaded)
}
