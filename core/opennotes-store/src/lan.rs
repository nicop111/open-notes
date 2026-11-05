//! LAN sync state (spec/SYNC.md, "LAN sync and local groups", decision 0021).
//!
//! - **Local change counter:** every write that changes a record's `revision` stamps it with the
//!   next value of `lan_counter` in `record_seq` (SQL triggers, so every write path is covered).
//!   A host answers pulls from it.
//! - **Per-host state** of this device as a client: `lan_peers` (the host's counter up to which
//!   this device pulled) and `lan_peer_records` (host revision, merge base, local revision up to
//!   which the record is on the host, blob sent).

use opennotes_sync::storage::{ChangedRecord, DirtyRecord, PeerRecordState};
use rusqlite::{OptionalExtension, params};

use crate::sync::TABLES;
use crate::{Result, Store};

/// Schema version 5: the counter, the stamps (seeded for existing records) and the peer tables.
pub(crate) fn schema_v5() -> String {
    let mut sql = String::from(
        "
CREATE TABLE lan_counter (id INTEGER PRIMARY KEY CHECK (id = 1), value INTEGER NOT NULL);
CREATE TABLE record_seq (
    type TEXT NOT NULL,
    id TEXT NOT NULL,
    local_seq INTEGER NOT NULL,
    PRIMARY KEY (type, id)
);
CREATE INDEX record_seq_order ON record_seq(local_seq);
CREATE TABLE lan_peers (
    peer TEXT PRIMARY KEY NOT NULL,
    last_seq INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE lan_peer_records (
    peer TEXT NOT NULL,
    type TEXT NOT NULL,
    id TEXT NOT NULL,
    host_revision INTEGER NOT NULL DEFAULT 0,
    base TEXT,
    synced_local_revision INTEGER NOT NULL DEFAULT 0,
    blob_sent INTEGER NOT NULL DEFAULT 0,
    PRIMARY KEY (peer, type, id)
);
",
    );
    let existing: Vec<String> = TABLES
        .iter()
        .map(|(record_type, table)| format!("SELECT '{record_type}' AS type, id FROM {table}"))
        .collect();
    sql.push_str(&format!(
        "INSERT INTO record_seq (type, id, local_seq) \
         SELECT type, id, ROW_NUMBER() OVER () FROM ({});\n",
        existing.join(" UNION ALL ")
    ));
    sql.push_str(
        "INSERT INTO lan_counter (id, value) VALUES (1, (SELECT COUNT(*) FROM record_seq));\n",
    );
    for (record_type, table) in TABLES {
        let stamp = format!(
            // DELETE + INSERT: a conflict clause inside a trigger would be overridden by the
            // outer statement's (`INSERT OR REPLACE`, upserts).
            "UPDATE lan_counter SET value = value + 1; \
             DELETE FROM record_seq WHERE type = '{record_type}' AND id = NEW.id; \
             INSERT INTO record_seq (type, id, local_seq) \
             VALUES ('{record_type}', NEW.id, (SELECT value FROM lan_counter));"
        );
        sql.push_str(&format!(
            "CREATE TRIGGER {table}_seq_insert AFTER INSERT ON {table} BEGIN {stamp} END;\n\
             CREATE TRIGGER {table}_seq_update AFTER UPDATE OF revision ON {table} \
             WHEN NEW.revision IS NOT OLD.revision BEGIN {stamp} END;\n\
             CREATE TRIGGER {table}_seq_delete AFTER DELETE ON {table} BEGIN \
             DELETE FROM record_seq WHERE type = '{record_type}' AND id = OLD.id; \
             DELETE FROM lan_peer_records WHERE type = '{record_type}' AND id = OLD.id; END;\n"
        ));
    }
    sql
}

impl Store {
    pub(crate) fn lan_local_seq(&self) -> Result<i64> {
        Ok(self
            .conn
            .query_row("SELECT value FROM lan_counter", [], |r| r.get(0))?)
    }

    pub(crate) fn lan_changed_since(&self, after: i64, limit: u32) -> Result<Vec<ChangedRecord>> {
        let mut stmt = self.conn.prepare(
            "SELECT type, id, local_seq FROM record_seq WHERE local_seq > ?1 \
             ORDER BY local_seq LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![after, limit], |r| {
            Ok(ChangedRecord {
                record_type: r.get(0)?,
                id: r.get(1)?,
                local_seq: r.get(2)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub(crate) fn lan_peer_last_seq(&self, peer: &str) -> Result<i64> {
        Ok(self
            .conn
            .query_row(
                "SELECT last_seq FROM lan_peers WHERE peer = ?1",
                [peer],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }

    pub(crate) fn lan_set_peer_last_seq(&self, peer: &str, seq: i64) -> Result<()> {
        self.conn.execute(
            "INSERT INTO lan_peers (peer, last_seq) VALUES (?1, ?2) \
             ON CONFLICT (peer) DO UPDATE SET last_seq = excluded.last_seq",
            params![peer, seq],
        )?;
        Ok(())
    }

    pub(crate) fn lan_peer_record_state(
        &self,
        peer: &str,
        record_type: &str,
        id: &str,
    ) -> Result<Option<PeerRecordState>> {
        Ok(self
            .conn
            .query_row(
                "SELECT host_revision, base, synced_local_revision, blob_sent FROM lan_peer_records \
                 WHERE peer = ?1 AND type = ?2 AND id = ?3",
                params![peer, record_type, id],
                |r| {
                    Ok(PeerRecordState {
                        host_revision: r.get(0)?,
                        base: r.get(1)?,
                        synced_local_revision: r.get(2)?,
                        blob_sent: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    pub(crate) fn lan_set_peer_record_state(
        &self,
        peer: &str,
        record_type: &str,
        id: &str,
        state: &PeerRecordState,
    ) -> Result<()> {
        self.conn.execute(
            "INSERT OR REPLACE INTO lan_peer_records \
             (peer, type, id, host_revision, base, synced_local_revision, blob_sent) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                peer,
                record_type,
                id,
                state.host_revision,
                state.base,
                state.synced_local_revision,
                state.blob_sent
            ],
        )?;
        Ok(())
    }

    pub(crate) fn lan_peer_dirty_records(
        &self,
        peer: &str,
        limit: u32,
    ) -> Result<Vec<DirtyRecord>> {
        let mut out = Vec::new();
        for (record_type, table) in TABLES {
            let left = limit as usize - out.len();
            if left == 0 {
                break;
            }
            let mut stmt = self.conn.prepare(&format!(
                "SELECT t.id FROM {table} t LEFT JOIN lan_peer_records p \
                 ON p.peer = ?1 AND p.type = ?2 AND p.id = t.id \
                 WHERE t.revision > COALESCE(p.synced_local_revision, 0) \
                 ORDER BY t.rowid LIMIT ?3"
            ))?;
            let ids = stmt
                .query_map(params![peer, record_type, left as i64], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            out.extend(ids.into_iter().map(|id| DirtyRecord {
                record_type: record_type.into(),
                id,
            }));
        }
        Ok(out)
    }

    pub(crate) fn lan_reset_peer(&self, peer: &str) -> Result<()> {
        self.conn
            .execute("DELETE FROM lan_peer_records WHERE peer = ?1", [peer])?;
        self.conn
            .execute("DELETE FROM lan_peers WHERE peer = ?1", [peer])?;
        Ok(())
    }

    /// Forgets every host (when the device leaves its group).
    pub(crate) fn lan_forget_peers(&self) -> Result<()> {
        self.conn
            .execute_batch("DELETE FROM lan_peer_records; DELETE FROM lan_peers;")?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use opennotes_sync::storage::SyncStorage;

    use super::*;

    fn store() -> (Store, std::path::PathBuf) {
        let dir = std::env::temp_dir().join(format!("opennotes-lan-{}", opennotes_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let store =
            Store::open_in_memory(&opennotes_core::crypto::generate_data_key(), &dir).unwrap();
        (store, dir)
    }

    #[test]
    fn writes_are_stamped_in_order() {
        let (mut store, dir) = store();
        let start = store.local_seq().unwrap();
        let a = r#"{"id":"a","name":"A","createdAt":1,"updatedAt":1}"#;
        let b = r#"{"id":"b","name":"B","createdAt":1,"updatedAt":1}"#;
        assert!(store.write_record("folder", a, None, false).unwrap());
        assert!(store.write_record("folder", b, None, false).unwrap());
        store.rename_folder("a", "A2").unwrap();
        let changed = store.changed_since(start, 10).unwrap();
        let order: Vec<_> = changed.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(order, ["b", "a"], "a was written again after b");
        assert_eq!(store.local_seq().unwrap(), start + 3);
        // Marking synced changes no revision: no new stamp.
        store.mark_synced("folder", "a", 5).unwrap();
        assert_eq!(store.local_seq().unwrap(), start + 3);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn peer_state_and_dirty_records() {
        let (mut store, dir) = store();
        let a = r#"{"id":"a","name":"A","createdAt":1,"updatedAt":1}"#;
        store.write_record("folder", a, None, false).unwrap();
        let dirty = |store: &Store| -> Vec<String> {
            store
                .peer_dirty_records("P", 10)
                .unwrap()
                .into_iter()
                .filter(|d| d.record_type == "folder")
                .map(|d| d.id)
                .collect()
        };
        assert_eq!(dirty(&store), ["a"]);
        let state = PeerRecordState {
            host_revision: 4,
            base: Some(a.into()),
            synced_local_revision: 1,
            blob_sent: false,
        };
        store
            .set_peer_record_state("P", "folder", "a", &state)
            .unwrap();
        assert!(dirty(&store).is_empty());
        assert_eq!(
            store.peer_record_state("P", "folder", "a").unwrap(),
            Some(state)
        );
        assert_eq!(dirty_for_other_peer(&store), ["a"]);
        store.rename_folder("a", "A2").unwrap();
        assert_eq!(dirty(&store), ["a"]);
        store.set_peer_last_seq("P", 9).unwrap();
        assert_eq!(store.peer_last_seq("P").unwrap(), 9);
        store.reset_peer("P").unwrap();
        assert_eq!(store.peer_last_seq("P").unwrap(), 0);
        assert_eq!(store.peer_record_state("P", "folder", "a").unwrap(), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    fn dirty_for_other_peer(store: &Store) -> Vec<String> {
        store
            .peer_dirty_records("Q", 10)
            .unwrap()
            .into_iter()
            .filter(|d| d.record_type == "folder")
            .map(|d| d.id)
            .collect()
    }

    #[test]
    fn version_4_databases_get_stamps_for_existing_records() {
        let dir = std::env::temp_dir().join(format!("opennotes-lan-{}", opennotes_core::new_id()));
        std::fs::create_dir_all(&dir).unwrap();
        let key = opennotes_core::crypto::generate_data_key();
        {
            let conn = rusqlite::Connection::open(dir.join("notes.db")).unwrap();
            conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex::encode(&key[..])))
                .unwrap();
            conn.execute_batch(&format!(
                "BEGIN; {} {} {} {} PRAGMA user_version = 4; COMMIT;",
                crate::SCHEMA,
                crate::sync::SCHEMA_V2,
                crate::clips::SCHEMA_V3,
                crate::clips::SCHEMA_V4
            ))
            .unwrap();
            conn.execute_batch(
                "INSERT INTO folders (id, name, created_at, updated_at, revision) VALUES ('f', 'Work', 1, 1, 1);
                 INSERT INTO folders (id, name, created_at, updated_at, revision) VALUES ('g', 'Home', 1, 1, 1);",
            )
            .unwrap();
        }
        let store = Store::open(&dir, &key).unwrap();
        let changed = store.changed_since(0, 10).unwrap();
        let seqs: Vec<i64> = changed.iter().map(|c| c.local_seq).collect();
        assert_eq!(changed.len(), 2);
        assert_eq!(seqs, [1, 2]);
        assert_eq!(store.local_seq().unwrap(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }
}
