//! The store as sync storage (decision 0009): implements `opennotes_sync::storage::SyncStorage`
//! for the engine in `opennotes-sync-client`. Holds the account this device syncs with, the
//! server revision and last synced version ("base") of every record and envelopes this version
//! cannot read. A record is dirty while its local `revision` is greater than its
//! `synced_revision`.

use opennotes_core::records::{Attachment, Clip, Folder, Note, Settings, SmartFolder};
use opennotes_sync::names::record_type;
use opennotes_sync::storage::{
    ChangedRecord, DirtyRecord, LocalRecord, PeerRecordState, RecordState, SyncAccount, SyncStorage,
};
use rusqlite::{OptionalExtension, params};
use serde_json::Value;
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

/// Record tables in push order: small, quick records first.
pub(crate) const TABLES: [(&str, &str); 6] = [
    (record_type::FOLDER, "folders"),
    (record_type::SETTINGS, "settings"),
    (record_type::CLIP, "clips"),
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

/// Store errors as the engine sees them.
fn core(e: StoreError) -> opennotes_core::Error {
    match e {
        StoreError::Core(e) => e,
        other => opennotes_core::Error::Io(other.to_string()),
    }
}

fn db(e: rusqlite::Error) -> opennotes_core::Error {
    core(e.into())
}

fn invalid(e: serde_json::Error) -> StoreError {
    StoreError::Core(opennotes_core::Error::InvalidData(e.to_string()))
}

impl Store {
    /// The account this device syncs with, if any.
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
                        secrets: Zeroizing::new(r.get(5)?),
                        last_seq: r.get(6)?,
                    })
                },
            )
            .optional()?)
    }

    fn revisions(&self, record_type_name: &str, id: &str) -> Result<Option<(i64, i64)>> {
        let table = table(record_type_name)?;
        Ok(self
            .conn
            .query_row(
                &format!("SELECT revision, synced_revision FROM {table} WHERE id = ?1"),
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?)
    }

    fn record_json(&self, record_type_name: &str, id: &str) -> Result<String> {
        let json = match record_type_name {
            record_type::FOLDER => serde_json::to_string(&self.folder(id)?),
            record_type::NOTE => serde_json::to_string(&self.note(id)?),
            record_type::ATTACHMENT => serde_json::to_string(&self.attachment(id)?),
            record_type::CLIP => serde_json::to_string(&self.clip(id)?),
            record_type::SETTINGS => serde_json::to_string(&self.settings()?),
            _ => serde_json::to_string(&self.smart_folder(id)?),
        };
        json.map_err(invalid)
    }

    /// Writes a typed record with the given local revision; `clean` marks it synced.
    fn write_typed(
        &mut self,
        record_type_name: &str,
        value: &Value,
        revision: i64,
        clean: bool,
    ) -> Result<()> {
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
            record_type::CLIP => {
                let mut c: Clip = serde_json::from_value(value.clone()).map_err(invalid)?;
                c.revision = revision;
                self.put_clip(&c)?;
                c.id
            }
            record_type::SETTINGS => {
                let mut settings: Settings =
                    serde_json::from_value(value.clone()).map_err(invalid)?;
                settings.id = opennotes_core::records::SETTINGS_ID.into();
                settings.revision = revision;
                self.put_settings(&settings)?;
                settings.id
            }
            record_type::NOTE => {
                let note: Note = serde_json::from_value(value.clone()).map_err(invalid)?;
                self.import_note(&note)?;
                note.id
            }
            other => {
                return Err(StoreError::Core(opennotes_core::Error::Unsupported(
                    format!("record type '{other}'"),
                )));
            }
        };
        let table = table(record_type_name)?;
        let set = if clean {
            "revision = ?2, synced_revision = ?2"
        } else {
            "revision = ?2"
        };
        self.conn.execute(
            &format!("UPDATE {table} SET {set} WHERE id = ?1"),
            params![id, revision],
        )?;
        Ok(())
    }
}

impl SyncStorage for Store {
    fn account(&self) -> opennotes_core::Result<Option<SyncAccount>> {
        self.sync_account().map_err(core)
    }

    fn save_account(&mut self, account: &SyncAccount) -> opennotes_core::Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO sync_account (id, server_url, username, account_id, device_id, token, account_key, last_seq) \
                 VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                params![
                    account.server_url,
                    account.username,
                    account.account_id,
                    account.device_id,
                    account.token,
                    account.secrets.as_slice(),
                    account.last_seq
                ],
            )
            .map(|_| ())
            .map_err(db)
    }

    fn delete_account(&mut self) -> opennotes_core::Result<()> {
        self.conn
            .execute("DELETE FROM sync_account", [])
            .map_err(db)?;
        self.lan_forget_peers().map_err(core)
    }

    fn set_last_seq(&mut self, seq: i64) -> opennotes_core::Result<()> {
        self.conn
            .execute("UPDATE sync_account SET last_seq = ?1", [seq])
            .map(|_| ())
            .map_err(db)
    }

    fn reset_sync_state(&mut self) -> opennotes_core::Result<()> {
        self.conn
            .execute_batch(
                "BEGIN IMMEDIATE; DELETE FROM sync_records; DELETE FROM sync_unreadable; \
                 UPDATE folders SET synced_revision = 0; UPDATE notes SET synced_revision = 0; \
                 UPDATE attachments SET synced_revision = 0; UPDATE smart_folders SET synced_revision = 0; \
                 UPDATE clips SET synced_revision = 0; UPDATE settings SET synced_revision = 0; COMMIT;",
            )
            .map_err(db)
    }

    fn dirty_records(&self, limit: u32) -> opennotes_core::Result<Vec<DirtyRecord>> {
        let mut out = Vec::new();
        for (record_type_name, table) in TABLES {
            let left = limit as usize - out.len();
            if left == 0 {
                break;
            }
            let mut stmt = self
                .conn
                .prepare(&format!(
                    "SELECT id FROM {table} WHERE revision > synced_revision ORDER BY rowid LIMIT ?1"
                ))
                .map_err(db)?;
            let ids = stmt
                .query_map([left as i64], |r| r.get::<_, String>(0))
                .and_then(|rows| rows.collect::<rusqlite::Result<Vec<_>>>())
                .map_err(db)?;
            out.extend(ids.into_iter().map(|id| DirtyRecord {
                record_type: record_type_name.into(),
                id,
            }));
        }
        Ok(out)
    }

    fn dirty_count(&self) -> opennotes_core::Result<u32> {
        let mut total = 0;
        for (_, table) in TABLES {
            let n: u32 = self
                .conn
                .query_row(
                    &format!("SELECT COUNT(*) FROM {table} WHERE revision > synced_revision"),
                    [],
                    |r| r.get(0),
                )
                .map_err(db)?;
            total += n;
        }
        Ok(total)
    }

    fn record(
        &self,
        record_type_name: &str,
        id: &str,
    ) -> opennotes_core::Result<Option<LocalRecord>> {
        let Some((revision, synced_revision)) =
            self.revisions(record_type_name, id).map_err(core)?
        else {
            return Ok(None);
        };
        Ok(Some(LocalRecord {
            json: self.record_json(record_type_name, id).map_err(core)?,
            revision,
            synced_revision,
        }))
    }

    fn write_record(
        &mut self,
        record_type_name: &str,
        json: &str,
        expected_revision: Option<i64>,
        clean: bool,
    ) -> opennotes_core::Result<bool> {
        let value: Value = serde_json::from_str(json)?;
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .ok_or_else(|| opennotes_core::Error::InvalidData("record without id".into()))?
            .to_owned();
        self.transaction(|s| {
            let current = s.revisions(record_type_name, &id)?.map(|(r, _)| r);
            if current != expected_revision {
                return Ok(false);
            }
            let revision = expected_revision.map_or(1, |r| r + 1);
            s.write_typed(record_type_name, &value, revision, clean)?;
            Ok(true)
        })
        .map_err(core)
    }

    fn mark_synced(
        &mut self,
        record_type_name: &str,
        id: &str,
        revision: i64,
    ) -> opennotes_core::Result<()> {
        let table = table(record_type_name).map_err(core)?;
        self.conn
            .execute(
                &format!(
                    "UPDATE {table} SET synced_revision = MAX(synced_revision, ?2) WHERE id = ?1"
                ),
                params![id, revision],
            )
            .map(|_| ())
            .map_err(db)
    }

    fn record_state(
        &self,
        record_type_name: &str,
        id: &str,
    ) -> opennotes_core::Result<Option<RecordState>> {
        self.conn
            .query_row(
                "SELECT server_revision, base, blob_uploaded FROM sync_records WHERE type = ?1 AND id = ?2",
                params![record_type_name, id],
                |r| {
                    Ok(RecordState {
                        server_revision: r.get(0)?,
                        base: r.get(1)?,
                        blob_uploaded: r.get(2)?,
                    })
                },
            )
            .optional()
            .map_err(db)
    }

    fn set_record_state(
        &mut self,
        record_type_name: &str,
        id: &str,
        state: &RecordState,
    ) -> opennotes_core::Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO sync_records (type, id, server_revision, base, blob_uploaded) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                params![
                    record_type_name,
                    id,
                    state.server_revision,
                    state.base,
                    state.blob_uploaded
                ],
            )
            .map(|_| ())
            .map_err(db)
    }

    fn attachment_bytes(&self, id: &str) -> opennotes_core::Result<Option<Vec<u8>>> {
        Store::attachment_bytes(self, id).map_err(core)
    }

    fn has_attachment_bytes(&self, id: &str) -> opennotes_core::Result<bool> {
        Store::has_attachment_bytes(self, id).map_err(core)
    }

    fn put_attachment_bytes(&mut self, id: &str, bytes: &[u8]) -> opennotes_core::Result<()> {
        self.write_attachment_bytes(id, bytes).map_err(core)
    }

    fn living_attachments(&self) -> opennotes_core::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM attachments WHERE deleted_at IS NULL")
            .map_err(db)?;
        stmt.query_map([], |r| r.get(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
            .map_err(db)
    }

    fn living_file_clips(&self) -> opennotes_core::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT id FROM clips WHERE deleted_at IS NULL AND file IS NOT NULL")
            .map_err(db)?;
        stmt.query_map([], |r| r.get(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
            .map_err(db)
    }

    fn keep_unreadable(
        &mut self,
        record_type_name: &str,
        id: &str,
        envelope_json: &str,
    ) -> opennotes_core::Result<()> {
        self.conn
            .execute(
                "INSERT OR REPLACE INTO sync_unreadable (type, id, envelope) VALUES (?1, ?2, ?3)",
                params![record_type_name, id, envelope_json],
            )
            .map(|_| ())
            .map_err(db)
    }

    fn unreadable(&self) -> opennotes_core::Result<Vec<String>> {
        let mut stmt = self
            .conn
            .prepare("SELECT envelope FROM sync_unreadable")
            .map_err(db)?;
        stmt.query_map([], |r| r.get(0))
            .and_then(|rows| rows.collect::<rusqlite::Result<Vec<String>>>())
            .map_err(db)
    }

    fn remove_unreadable(
        &mut self,
        record_type_name: &str,
        id: &str,
    ) -> opennotes_core::Result<()> {
        self.conn
            .execute(
                "DELETE FROM sync_unreadable WHERE type = ?1 AND id = ?2",
                params![record_type_name, id],
            )
            .map(|_| ())
            .map_err(db)
    }

    fn local_seq(&self) -> opennotes_core::Result<i64> {
        self.lan_local_seq().map_err(core)
    }

    fn changed_since(&self, after: i64, limit: u32) -> opennotes_core::Result<Vec<ChangedRecord>> {
        self.lan_changed_since(after, limit).map_err(core)
    }

    fn peer_last_seq(&self, peer: &str) -> opennotes_core::Result<i64> {
        self.lan_peer_last_seq(peer).map_err(core)
    }

    fn set_peer_last_seq(&mut self, peer: &str, seq: i64) -> opennotes_core::Result<()> {
        self.lan_set_peer_last_seq(peer, seq).map_err(core)
    }

    fn peer_record_state(
        &self,
        peer: &str,
        record_type_name: &str,
        id: &str,
    ) -> opennotes_core::Result<Option<PeerRecordState>> {
        self.lan_peer_record_state(peer, record_type_name, id)
            .map_err(core)
    }

    fn set_peer_record_state(
        &mut self,
        peer: &str,
        record_type_name: &str,
        id: &str,
        state: &PeerRecordState,
    ) -> opennotes_core::Result<()> {
        self.lan_set_peer_record_state(peer, record_type_name, id, state)
            .map_err(core)
    }

    fn peer_dirty_records(
        &self,
        peer: &str,
        limit: u32,
    ) -> opennotes_core::Result<Vec<DirtyRecord>> {
        self.lan_peer_dirty_records(peer, limit).map_err(core)
    }

    fn reset_peer(&mut self, peer: &str) -> opennotes_core::Result<()> {
        self.lan_reset_peer(peer).map_err(core)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir() -> std::path::PathBuf {
        let dir =
            std::env::temp_dir().join(format!("opennotes-store-{}", opennotes_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn version_1_databases_get_the_sync_tables() {
        let dir = temp_dir();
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
        let store = Store::open(&dir, &key).unwrap();
        assert_eq!(store.folder("f").unwrap().name, "Work");
        assert!(store.sync_account().unwrap().is_none());
        assert_eq!(store.dirty_count().unwrap(), 1);
        assert_eq!(store.dirty_records(10).unwrap()[0].id, "f");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writes_are_conditional_on_the_local_revision() {
        let dir = temp_dir();
        let mut store =
            Store::open_in_memory(&opennotes_core::crypto::generate_data_key(), &dir).unwrap();
        let folder = r#"{"id":"f","name":"A","createdAt":1,"updatedAt":1}"#;
        assert!(store.write_record("folder", folder, None, true).unwrap());
        assert!(!store.write_record("folder", folder, None, true).unwrap());
        let local = store.record("folder", "f").unwrap().unwrap();
        assert_eq!((local.revision, local.synced_revision), (1, 1));
        store.rename_folder("f", "B").unwrap();
        // The engine read revision 1 before the rename: its write must not win.
        assert!(
            !store
                .write_record("folder", folder, Some(1), false)
                .unwrap()
        );
        assert!(
            store
                .write_record("folder", folder, Some(2), false)
                .unwrap()
        );
        let local = store.record("folder", "f").unwrap().unwrap();
        assert_eq!((local.revision, local.synced_revision), (3, 1));
        store.mark_synced("folder", "f", 3).unwrap();
        assert_eq!(store.dirty_count().unwrap(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
