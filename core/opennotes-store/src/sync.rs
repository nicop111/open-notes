//! Sync state of the store (spec/SYNC.md, "Client sync engine"): the account this device syncs
//! with, the server revision and last synced version ("base") of every record, and the
//! operations the sync engine (`opennotes-sync-client`) needs. A record is dirty while its local
//! `revision` is greater than its `synced_revision`.

use opennotes_core::codec;
use opennotes_core::records::{Attachment, Folder, Note, SmartFolder};
use opennotes_sync::merge;
use opennotes_sync::names::record_type;
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::{Result, Store, StoreError};

/// Tables added in schema version 2.
pub(crate) const SCHEMA_V2: &str = "
CREATE TABLE sync_account (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    server_url TEXT NOT NULL,
    username TEXT NOT NULL,
    account_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    token TEXT NOT NULL,
    account_key BLOB NOT NULL,
    last_seq INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE sync_records (
    type TEXT NOT NULL,
    id TEXT NOT NULL,
    server_revision INTEGER NOT NULL DEFAULT 0,
    base TEXT,
    blob_uploaded INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (type, id)
);
CREATE TABLE sync_unreadable (
    type TEXT NOT NULL,
    id TEXT NOT NULL,
    envelope TEXT NOT NULL,
    PRIMARY KEY (type, id)
);
";

/// The server account this device syncs with. Stored inside the encrypted database, so the
/// account key is protected by the device's data key (decision 0008).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncAccount {
    pub server_url: String,
    pub username: String,
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    pub account_key: Zeroizing<Vec<u8>>,
    pub last_seq: i64,
}

/// A dirty record to push.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutgoingRecord {
    pub record_type: &'static str,
    pub id: String,
    /// The local revision being sent; [`Store::mark_pushed`] marks the record synced up to it.
    pub local_revision: i64,
    /// The server revision the change is based on (0 = new on the server).
    pub server_revision: i64,
    pub deleted: bool,
    /// FORMAT.md JSON.
    pub json: String,
    /// An attachment whose blob must be uploaded before the record.
    pub needs_blob: bool,
}

struct SyncState {
    server_revision: i64,
    base: Option<String>,
    blob_uploaded: bool,
}

const TABLES: [(&str, &str); 4] = [
    (record_type::FOLDER, "folders"),
    (record_type::SMART_FOLDER, "smart_folders"),
    (record_type::ATTACHMENT, "attachments"),
    (record_type::NOTE, "notes"),
];

fn table(name: &str) -> Result<&'static str> {
    TABLES
        .iter()
        .find(|(t, _)| *t == name)
        .map(|(_, table)| *table)
        .ok_or_else(|| {
            StoreError::Core(opennotes_core::Error::Unsupported(format!(
                "record type '{name}'"
            )))
        })
}

fn static_type(name: &str) -> Result<&'static str> {
    TABLES
        .iter()
        .find(|(t, _)| *t == name)
        .map(|(t, _)| *t)
        .ok_or_else(|| {
            StoreError::Core(opennotes_core::Error::Unsupported(format!(
                "record type '{name}'"
            )))
        })
}

/// Decodes into the typed record and encodes again, so JSON from other devices is compared and
/// stored in this version's canonical shape. Checks that the record id is `id`.
fn normalize(record_type_name: &str, id: &str, value: &Value) -> Result<Value> {
    fn roundtrip<T: serde::de::DeserializeOwned + serde::Serialize>(
        value: &Value,
    ) -> Result<Value> {
        let record: T = serde_json::from_value(value.clone())
            .map_err(|e| StoreError::Core(opennotes_core::Error::InvalidData(e.to_string())))?;
        serde_json::to_value(record)
            .map_err(|e| StoreError::Core(opennotes_core::Error::InvalidData(e.to_string())))
    }
    let normalized = match record_type_name {
        record_type::FOLDER => roundtrip::<Folder>(value)?,
        record_type::NOTE => roundtrip::<Note>(value)?,
        record_type::ATTACHMENT => roundtrip::<Attachment>(value)?,
        record_type::SMART_FOLDER => roundtrip::<SmartFolder>(value)?,
        other => {
            return Err(StoreError::Core(opennotes_core::Error::Unsupported(
                format!("record type '{other}'"),
            )));
        }
    };
    if normalized.get("id").and_then(Value::as_str) != Some(id) {
        return Err(StoreError::Core(opennotes_core::Error::InvalidData(
            "record id does not match its envelope".into(),
        )));
    }
    Ok(normalized)
}

fn without_revision(value: &Value) -> Value {
    let mut value = value.clone();
    if let Value::Object(map) = &mut value {
        map.remove("revision");
    }
    value
}

fn parse(json: &str) -> Result<Value> {
    serde_json::from_str(json)
        .map_err(|e| StoreError::Core(opennotes_core::Error::InvalidData(e.to_string())))
}

impl Store {
    // region Account

    pub fn sync_account(&self) -> Result<Option<SyncAccount>> {
        Ok(self
            .conn
            .query_row(
                "SELECT server_url, username, account_id, device_id, token, account_key, last_seq FROM sync_account",
                [],
                |r| {
                    Ok(SyncAccount {
                        server_url: r.get(0)?,
                        username: r.get(1)?,
                        account_id: r.get(2)?,
                        device_id: r.get(3)?,
                        token: r.get(4)?,
                        account_key: Zeroizing::new(r.get(5)?),
                        last_seq: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    /// Starts syncing with an account. If it is a different account than before, the sync state
    /// of all records is reset so everything is pushed (and merged) again.
    pub fn set_sync_account(&mut self, account: &SyncAccount) -> Result<()> {
        let previous = self.sync_account()?;
        self.transaction(|s| {
            if previous.is_some_and(|p| {
                p.account_id != account.account_id || p.server_url != account.server_url
            }) {
                s.reset_sync_state()?;
            }
            s.conn.execute(
                "INSERT OR REPLACE INTO sync_account (id, server_url, username, account_id, device_id, token, account_key, last_seq) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    account.server_url,
                    account.username,
                    account.account_id,
                    account.device_id,
                    account.token,
                    account.account_key.as_slice(),
                    account.last_seq
                ],
            )?;
            Ok(())
        })
    }

    pub fn set_last_seq(&mut self, seq: i64) -> Result<()> {
        self.conn
            .execute("UPDATE sync_account SET last_seq = ?1", [seq])?;
        Ok(())
    }

    /// Stops syncing: forgets the account and all sync state. Local data stays.
    pub fn leave_sync(&mut self) -> Result<()> {
        self.transaction(|s| {
            s.conn.execute("DELETE FROM sync_account", [])?;
            s.reset_sync_state()
        })
    }

    /// Forgets what the server is known to have (all records dirty, seq 0) but keeps the
    /// account: used when the server went back in time (restored from a backup). The next pass
    /// merges everything without a base, so no change is lost.
    pub fn restart_sync(&mut self) -> Result<()> {
        self.transaction(|s| {
            s.reset_sync_state()?;
            s.conn.execute("UPDATE sync_account SET last_seq = 0", [])?;
            Ok(())
        })
    }

    fn reset_sync_state(&self) -> Result<()> {
        self.conn.execute_batch(
            "DELETE FROM sync_records; DELETE FROM sync_unreadable; \
             UPDATE folders SET synced_revision = 0; UPDATE notes SET synced_revision = 0; \
             UPDATE attachments SET synced_revision = 0; UPDATE smart_folders SET synced_revision = 0;",
        )?;
        Ok(())
    }

    // endregion

    // region Records

    fn sync_state(&self, record_type_name: &str, id: &str) -> Result<Option<SyncState>> {
        Ok(self
            .conn
            .query_row(
                "SELECT server_revision, base, blob_uploaded FROM sync_records WHERE type = ?1 AND id = ?2",
                params![record_type_name, id],
                |r| {
                    Ok(SyncState {
                        server_revision: r.get(0)?,
                        base: r.get(1)?,
                        blob_uploaded: r.get(2)?,
                    })
                },
            )
            .optional()?)
    }

    fn set_sync_state(
        &self,
        record_type_name: &str,
        id: &str,
        server_revision: i64,
        base: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_records (type, id, server_revision, base) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (type, id) DO UPDATE SET server_revision = excluded.server_revision, base = excluded.base",
            params![record_type_name, id, server_revision, base],
        )?;
        Ok(())
    }

    /// The local record as FORMAT.md JSON with its revision and synced revision.
    fn local_record(&self, record_type_name: &str, id: &str) -> Result<Option<(Value, i64, i64)>> {
        let table = table(record_type_name)?;
        let revisions: Option<(i64, i64)> = self
            .conn
            .query_row(
                &format!("SELECT revision, synced_revision FROM {table} WHERE id = ?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((revision, synced)) = revisions else {
            return Ok(None);
        };
        let to_value = |v: serde_json::Result<Value>| {
            v.map_err(|e| StoreError::Core(opennotes_core::Error::InvalidData(e.to_string())))
        };
        let value = match record_type_name {
            record_type::FOLDER => to_value(serde_json::to_value(self.folder(id)?))?,
            record_type::NOTE => to_value(serde_json::to_value(self.note(id)?))?,
            record_type::ATTACHMENT => to_value(serde_json::to_value(self.attachment(id)?))?,
            _ => to_value(serde_json::to_value(self.smart_folder(id)?))?,
        };
        Ok(Some((value, revision, synced)))
    }

    /// Writes a record from the server or a merge with the given local revision. `clean` marks
    /// it synced; otherwise the synced revision stays (the record remains dirty).
    fn write_record(
        &mut self,
        record_type_name: &str,
        value: &Value,
        revision: i64,
        clean: bool,
    ) -> Result<()> {
        let invalid = |e: serde_json::Error| {
            StoreError::Core(opennotes_core::Error::InvalidData(e.to_string()))
        };
        let id = match record_type_name {
            record_type::FOLDER => {
                let mut f: Folder = serde_json::from_value(value.clone()).map_err(invalid)?;
                f.revision = revision;
                self.put_folder(&f)?;
                f.id
            }
            record_type::SMART_FOLDER => {
                let mut f: SmartFolder = serde_json::from_value(value.clone()).map_err(invalid)?;
                f.revision = revision;
                self.put_smart_folder(&f)?;
                f.id
            }
            record_type::ATTACHMENT => {
                let a: Attachment = serde_json::from_value(value.clone()).map_err(invalid)?;
                self.conn.execute(
                    &format!(
                        "INSERT INTO attachments ({}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                         ON CONFLICT(id) DO UPDATE SET note_id = excluded.note_id, mime_type = excluded.mime_type, \
                         file_name = excluded.file_name, byte_size = excluded.byte_size, sha256 = excluded.sha256, \
                         width = excluded.width, height = excluded.height, created_at = excluded.created_at, \
                         deleted_at = excluded.deleted_at, encrypted = excluded.encrypted",
                        crate::ATTACHMENT_COLUMNS
                    ),
                    params![
                        a.id, a.note_id, a.mime_type, a.file_name, a.byte_size, a.sha256, a.width,
                        a.height, a.created_at, a.deleted_at, a.encrypted
                    ],
                )?;
                if a.deleted_at.is_some() {
                    let _ = std::fs::remove_file(self.attachment_path(&a.id)?);
                }
                a.id
            }
            _ => {
                let note: Note = serde_json::from_value(value.clone()).map_err(invalid)?;
                self.import_note(&note)?;
                note.id
            }
        };
        let table = table(record_type_name)?;
        if clean {
            self.conn.execute(
                &format!("UPDATE {table} SET revision = ?2, synced_revision = ?2 WHERE id = ?1"),
                params![id, revision],
            )?;
        } else {
            self.conn.execute(
                &format!("UPDATE {table} SET revision = ?2 WHERE id = ?1"),
                params![id, revision],
            )?;
        }
        Ok(())
    }

    /// Applies a record pulled from the server (or the current version from a push conflict).
    /// Not dirty locally → written as is; dirty → merged with the last synced version as base
    /// and kept dirty unless the merge equals the remote version. Versions this device already
    /// has are ignored. Returns whether anything changed.
    pub fn apply_remote(
        &mut self,
        record_type_name: &str,
        id: &str,
        server_revision: i64,
        json: &str,
    ) -> Result<bool> {
        let record_type_name = static_type(record_type_name)?;
        let remote = normalize(record_type_name, id, &parse(json)?)?;
        self.transaction(|s| {
            let state = s.sync_state(record_type_name, id)?;
            if state
                .as_ref()
                .is_some_and(|st| server_revision <= st.server_revision)
            {
                return Ok(false);
            }
            match s.local_record(record_type_name, id)? {
                Some((local, revision, synced)) if revision > synced => {
                    let base = state
                        .and_then(|st| st.base)
                        .map(|b| parse(&b))
                        .transpose()?;
                    let merged =
                        merge::merge_records(record_type_name, base.as_ref(), &local, &remote);
                    let merged = normalize(record_type_name, id, &merged)?;
                    let clean = without_revision(&merged) == without_revision(&remote);
                    s.write_record(record_type_name, &merged, revision + 1, clean)?;
                }
                local => {
                    let revision = local.map_or(1, |(_, r, _)| r + 1);
                    s.write_record(record_type_name, &remote, revision, true)?;
                }
            }
            s.set_sync_state(record_type_name, id, server_revision, &remote.to_string())?;
            Ok(true)
        })
    }

    /// Dirty records to push, folders first. Tombstones of records the server never had are
    /// settled locally instead of being sent.
    pub fn outgoing(&mut self, limit: usize) -> Result<Vec<OutgoingRecord>> {
        let mut out = Vec::new();
        for (record_type_name, table) in TABLES {
            if out.len() >= limit {
                break;
            }
            let mut stmt = self.conn.prepare(&format!(
                "SELECT id, revision, deleted_at IS NOT NULL FROM {table} WHERE revision > synced_revision ORDER BY rowid"
            ))?;
            let dirty: Vec<(String, i64, bool)> = stmt
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                .collect::<rusqlite::Result<_>>()?;
            drop(stmt);
            for (id, revision, deleted) in dirty {
                if out.len() >= limit {
                    break;
                }
                let state = self.sync_state(record_type_name, &id)?;
                let server_revision = state.as_ref().map_or(0, |s| s.server_revision);
                if deleted && server_revision == 0 {
                    self.conn.execute(
                        &format!("UPDATE {table} SET synced_revision = revision WHERE id = ?1"),
                        [&id],
                    )?;
                    continue;
                }
                let Some((value, _, _)) = self.local_record(record_type_name, &id)? else {
                    continue;
                };
                let needs_blob = record_type_name == record_type::ATTACHMENT
                    && !deleted
                    && !state.as_ref().is_some_and(|s| s.blob_uploaded)
                    && self.attachment_path(&id)?.exists();
                out.push(OutgoingRecord {
                    record_type: record_type_name,
                    id,
                    local_revision: revision,
                    server_revision,
                    deleted,
                    json: codec::encode(&value)?,
                    needs_blob,
                });
            }
        }
        Ok(out)
    }

    /// The server accepted `record` as `server_revision`.
    pub fn mark_pushed(&mut self, record: &OutgoingRecord, server_revision: i64) -> Result<()> {
        let table = table(record.record_type)?;
        let base = normalize(record.record_type, &record.id, &parse(&record.json)?)?;
        self.transaction(|s| {
            let updated = s.conn.execute(
                &format!(
                    "UPDATE {table} SET synced_revision = MAX(synced_revision, ?2) WHERE id = ?1"
                ),
                params![record.id, record.local_revision],
            )?;
            if updated == 0 && record.record_type == record_type::NOTE && !record.deleted {
                // Deleted for good while the push was on its way: send a tombstone next time.
                let mut note: Note = serde_json::from_value(base.clone()).map_err(|e| {
                    StoreError::Core(opennotes_core::Error::InvalidData(e.to_string()))
                })?;
                let now = s.now();
                note.document = Default::default();
                note.locked = None;
                note.deleted_at = Some(now);
                note.updated_at = now;
                s.import_note(&note)?;
                s.conn.execute(
                    "UPDATE notes SET revision = ?2 + 1, synced_revision = ?2 WHERE id = ?1",
                    params![record.id, record.local_revision],
                )?;
            }
            s.set_sync_state(
                record.record_type,
                &record.id,
                server_revision,
                &base.to_string(),
            )
        })
    }

    /// The server does not have this record although we thought so: push it as new next time.
    pub fn forget_server_revision(&mut self, record_type_name: &str, id: &str) -> Result<()> {
        self.conn.execute(
            "UPDATE sync_records SET server_revision = 0, base = NULL, blob_uploaded = 0 WHERE type = ?1 AND id = ?2",
            params![record_type_name, id],
        )?;
        Ok(())
    }

    pub fn mark_blob_uploaded(&mut self, attachment_id: &str) -> Result<()> {
        self.conn.execute(
            "INSERT INTO sync_records (type, id, blob_uploaded) VALUES (?1, ?2, 1) \
             ON CONFLICT (type, id) DO UPDATE SET blob_uploaded = 1",
            params![record_type::ATTACHMENT, attachment_id],
        )?;
        Ok(())
    }

    /// Living attachments known from the server whose bytes are not on this device yet.
    pub fn missing_blobs(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare(
            "SELECT a.id FROM attachments a JOIN sync_records r ON r.type = 'attachment' AND r.id = a.id \
             WHERE a.deleted_at IS NULL AND r.server_revision > 0",
        )?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        Ok(ids
            .into_iter()
            .filter(|id| self.attachment_path(id).is_ok_and(|p| !p.exists()))
            .collect())
    }

    /// Stores downloaded (already decrypted) attachment bytes after checking their SHA-256.
    pub fn store_downloaded_blob(&mut self, attachment_id: &str, bytes: &[u8]) -> Result<()> {
        let record = self.attachment(attachment_id)?;
        if !record.sha256.is_empty() && hex::encode(Sha256::digest(bytes)) != record.sha256 {
            return Err(StoreError::Core(opennotes_core::Error::InvalidData(
                format!("attachment {attachment_id} does not match its checksum"),
            )));
        }
        self.write_attachment_bytes(attachment_id, bytes)?;
        self.mark_blob_uploaded(attachment_id)
    }

    // endregion

    // region Envelopes this version cannot read

    /// Keeps an envelope of an unknown type, kind or encoding to apply after an update.
    pub fn keep_unreadable(
        &mut self,
        record_type_name: &str,
        id: &str,
        envelope_json: &str,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO sync_unreadable (type, id, envelope) VALUES (?1, ?2, ?3)",
            params![record_type_name, id, envelope_json],
        )?;
        Ok(())
    }

    pub fn unreadable_envelopes(&self) -> Result<Vec<String>> {
        let mut stmt = self.conn.prepare("SELECT envelope FROM sync_unreadable")?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn remove_unreadable(&mut self, record_type_name: &str, id: &str) -> Result<()> {
        self.conn.execute(
            "DELETE FROM sync_unreadable WHERE type = ?1 AND id = ?2",
            params![record_type_name, id],
        )?;
        Ok(())
    }

    /// Number of records waiting to be pushed.
    pub fn dirty_count(&self) -> Result<u32> {
        let mut total = 0;
        for (_, table) in TABLES {
            let n: u32 = self.conn.query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE revision > synced_revision"),
                [],
                |r| r.get(0),
            )?;
            total += n;
        }
        Ok(total)
    }

    // endregion
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_1_databases_get_the_sync_tables() {
        let dir = tempfile_dir();
        let key = opennotes_core::crypto::generate_data_key();
        {
            let conn = rusqlite::Connection::open(dir.join("notes.db")).unwrap();
            conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex::encode(&key[..])))
                .unwrap();
            conn.execute_batch(&format!(
                "BEGIN; {} PRAGMA user_version = 1; COMMIT;",
                crate::SCHEMA
            ))
            .unwrap();
            conn.execute(
                "INSERT INTO folders (id, name, created_at, updated_at, revision) VALUES ('f', 'Work', 1, 1, 1)",
                [],
            )
            .unwrap();
        }
        let mut store = Store::open(&dir, &key).unwrap();
        assert_eq!(store.folder("f").unwrap().name, "Work");
        assert!(store.sync_account().unwrap().is_none());
        assert_eq!(store.dirty_count().unwrap(), 1);
        assert_eq!(store.outgoing(10).unwrap()[0].id, "f");
        let _ = std::fs::remove_dir_all(dir);
    }

    fn tempfile_dir() -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("opennotes-store-{}", opennotes_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
}
