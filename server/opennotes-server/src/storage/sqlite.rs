//! SQLite storage for the small setup (one server instance). One connection behind a mutex in
//! WAL mode; every write is one short transaction, which is plenty for a family or a few hundred
//! users.

use std::path::Path;
use std::sync::Mutex;

use opennotes_sync::protocol::{PullResponse, PushResult};
use rusqlite::{Connection, OptionalExtension, Row, params};

use super::{
    Account, Device, IncomingEnvelope, NewAccount, Stats, Storage, StorageError, StorageResult,
    envelope_from_row,
};

const SCHEMA_VERSION: i32 = 2;
const SCHEMA: &str = "
CREATE TABLE meta (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE,
    auth_hash TEXT NOT NULL,
    wrapped_key TEXT NOT NULL,
    admin INTEGER NOT NULL DEFAULT 0,
    seq INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL
);
CREATE TABLE devices (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash BLOB NOT NULL UNIQUE,
    created_at INTEGER NOT NULL,
    last_seen_at INTEGER NOT NULL
);
CREATE INDEX devices_account ON devices(account_id);
CREATE TABLE invites (
    code_hash BLOB PRIMARY KEY NOT NULL,
    created_by TEXT,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    used_by TEXT,
    used_at INTEGER
);
CREATE TABLE records (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    type TEXT NOT NULL,
    id TEXT NOT NULL,
    kind TEXT NOT NULL,
    revision INTEGER NOT NULL,
    deleted INTEGER NOT NULL,
    server_seq INTEGER NOT NULL,
    ciphertext BLOB NOT NULL,
    updated_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, type, id)
);
CREATE INDEX records_seq ON records(account_id, server_seq);
CREATE TABLE blobs (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    size INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, id)
);
";

/// Schema version 2: expiring records (clips, spec/SYNC.md "Expiring records").
const SCHEMA_V2: &str = "
ALTER TABLE records ADD COLUMN expires_at INTEGER;
CREATE INDEX records_expiry ON records(expires_at) WHERE expires_at IS NOT NULL;
";

/// A pull page stops after about this many ciphertext bytes (at least one envelope), so
/// responses stay small even with large notes.
const PULL_PAGE_BYTES: usize = 8 * 1024 * 1024;

/// `last_seen_at` is written at most this often per device.
const LAST_SEEN_RESOLUTION_MS: i64 = 60_000;

pub struct SqliteStorage {
    conn: Mutex<Connection>,
}

fn db(e: rusqlite::Error) -> StorageError {
    StorageError::Database(e.to_string())
}

fn account(row: &Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        username: row.get(1)?,
        auth_hash: row.get(2)?,
        wrapped_key: row.get(3)?,
        admin: row.get(4)?,
        seq: row.get(5)?,
        created_at: row.get(6)?,
    })
}

const ACCOUNT_COLUMNS: &str = "id, username, auth_hash, wrapped_key, admin, seq, created_at";

fn device(row: &Row) -> rusqlite::Result<Device> {
    Ok(Device {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: row.get(2)?,
        created_at: row.get(3)?,
        last_seen_at: row.get(4)?,
    })
}

const DEVICE_COLUMNS: &str = "id, account_id, name, created_at, last_seen_at";

impl SqliteStorage {
    /// Opens (or creates) the database and runs migrations.
    pub fn open(path: &Path) -> StorageResult<SqliteStorage> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| StorageError::Database(e.to_string()))?;
        }
        Self::init(Connection::open(path).map_err(db)?)
    }

    pub fn open_in_memory() -> StorageResult<SqliteStorage> {
        Self::init(Connection::open_in_memory().map_err(db)?)
    }

    fn init(conn: Connection) -> StorageResult<SqliteStorage> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON; \
             PRAGMA busy_timeout = 5000;",
        )
        .map_err(db)?;
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(db)?;
        if version == 0 {
            let secret = opennotes_core::crypto::random_bytes(32);
            conn.execute_batch(&format!(
                "BEGIN; {SCHEMA} {SCHEMA_V2} PRAGMA user_version = {SCHEMA_VERSION};"
            ))
            .map_err(db)?;
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('server_secret', ?1)",
                [secret],
            )
            .map_err(db)?;
            conn.execute_batch("COMMIT;").map_err(db)?;
        } else if version == 1 {
            conn.execute_batch(&format!(
                "BEGIN; {SCHEMA_V2} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))
            .map_err(db)?;
        } else if version > SCHEMA_VERSION {
            return Err(StorageError::Database(
                "the database was created by a newer opennotes-server".into(),
            ));
        }
        Ok(SqliteStorage {
            conn: Mutex::new(conn),
        })
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> StorageResult<T> {
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut conn).map_err(db)
    }
}

fn insert_device(
    conn: &Connection,
    account_id: &str,
    name: &str,
    token_hash: &[u8],
    now: i64,
) -> rusqlite::Result<Device> {
    let device = Device {
        id: uuid::Uuid::new_v4().to_string(),
        account_id: account_id.to_owned(),
        name: name.to_owned(),
        created_at: now,
        last_seen_at: now,
    };
    conn.execute(
        "INSERT INTO devices (id, account_id, name, token_hash, created_at, last_seen_at) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
        params![device.id, account_id, name, token_hash, now],
    )?;
    Ok(device)
}

impl Storage for SqliteStorage {
    fn server_secret(&self) -> StorageResult<Vec<u8>> {
        self.with(|c| {
            c.query_row(
                "SELECT value FROM meta WHERE key = 'server_secret'",
                [],
                |r| r.get(0),
            )
        })
    }

    fn account_count(&self) -> StorageResult<i64> {
        self.with(|c| c.query_row("SELECT COUNT(*) FROM accounts", [], |r| r.get(0)))
    }

    fn create_account(&self, new: &NewAccount) -> StorageResult<(Account, Device)> {
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        let tx = conn.transaction().map_err(db)?;
        let taken: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM accounts WHERE username = ?1)",
                [new.username],
                |r| r.get(0),
            )
            .map_err(db)?;
        if taken {
            return Err(StorageError::UsernameTaken);
        }
        let account = Account {
            id: uuid::Uuid::new_v4().to_string(),
            username: new.username.to_owned(),
            auth_hash: new.auth_hash.to_owned(),
            wrapped_key: new.wrapped_key.to_owned(),
            admin: tx
                .query_row("SELECT COUNT(*) = 0 FROM accounts", [], |r| r.get(0))
                .map_err(db)?,
            seq: 0,
            created_at: new.now,
        };
        if let Some(invite) = new.invite_hash {
            let used = tx
                .execute(
                    "UPDATE invites SET used_by = ?2, used_at = ?3 \
                     WHERE code_hash = ?1 AND used_by IS NULL AND expires_at > ?3",
                    params![invite, account.id, new.now],
                )
                .map_err(db)?;
            if used == 0 {
                return Err(StorageError::InvalidInvite);
            }
        }
        tx.execute(
            &format!(
                "INSERT INTO accounts ({ACCOUNT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)"
            ),
            params![
                account.id,
                account.username,
                account.auth_hash,
                account.wrapped_key,
                account.admin,
                account.seq,
                account.created_at
            ],
        )
        .map_err(db)?;
        let device = insert_device(&tx, &account.id, new.device_name, new.token_hash, new.now)
            .map_err(db)?;
        tx.commit().map_err(db)?;
        Ok((account, device))
    }

    fn account_by_username(&self, username: &str) -> StorageResult<Option<Account>> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE username = ?1"),
                [username],
                account,
            )
            .optional()
        })
    }

    fn set_credentials(
        &self,
        account_id: &str,
        auth_hash: &str,
        wrapped_key: &str,
    ) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "UPDATE accounts SET auth_hash = ?2, wrapped_key = ?3 WHERE id = ?1",
                params![account_id, auth_hash, wrapped_key],
            )
            .map(|_| ())
        })
    }

    fn create_device(
        &self,
        account_id: &str,
        name: &str,
        token_hash: &[u8],
        now: i64,
    ) -> StorageResult<Device> {
        self.with(|c| insert_device(c, account_id, name, token_hash, now))
    }

    fn authenticate(
        &self,
        token_hash: &[u8],
        now: i64,
    ) -> StorageResult<Option<(Account, Device)>> {
        self.with(|c| {
            let device = c
                .query_row(
                    &format!("SELECT {DEVICE_COLUMNS} FROM devices WHERE token_hash = ?1"),
                    [token_hash],
                    device,
                )
                .optional()?;
            let Some(mut device) = device else {
                return Ok(None);
            };
            if now - device.last_seen_at >= LAST_SEEN_RESOLUTION_MS {
                c.execute(
                    "UPDATE devices SET last_seen_at = ?2 WHERE id = ?1",
                    params![device.id, now],
                )?;
                device.last_seen_at = now;
            }
            let account = c.query_row(
                &format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE id = ?1"),
                [&device.account_id],
                account,
            )?;
            Ok(Some((account, device)))
        })
    }

    fn devices(&self, account_id: &str) -> StorageResult<Vec<Device>> {
        self.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {DEVICE_COLUMNS} FROM devices WHERE account_id = ?1 ORDER BY created_at"
            ))?;
            let rows = stmt.query_map([account_id], device)?;
            rows.collect()
        })
    }

    fn delete_device(&self, account_id: &str, device_id: &str) -> StorageResult<bool> {
        self.with(|c| {
            c.execute(
                "DELETE FROM devices WHERE account_id = ?1 AND id = ?2",
                params![account_id, device_id],
            )
            .map(|n| n > 0)
        })
    }

    fn create_invite(
        &self,
        code_hash: &[u8],
        created_by: Option<&str>,
        now: i64,
        expires_at: i64,
    ) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO invites (code_hash, created_by, created_at, expires_at) VALUES (?1, ?2, ?3, ?4)",
                params![code_hash, created_by, now, expires_at],
            )
            .map(|_| ())
        })
    }

    fn push(
        &self,
        account_id: &str,
        envelopes: Vec<Result<IncomingEnvelope, PushResult>>,
        now: i64,
    ) -> StorageResult<(Vec<PushResult>, i64)> {
        self.with(|c| {
            let tx = c.transaction()?;
            let mut seq: i64 =
                tx.query_row("SELECT seq FROM accounts WHERE id = ?1", [account_id], |r| r.get(0))?;
            let mut results = Vec::with_capacity(envelopes.len());
            // Expired records count as missing (spec/SYNC.md, "Expiring records").
            tx.execute(
                "DELETE FROM records WHERE account_id = ?1 AND expires_at <= ?2",
                params![account_id, now],
            )?;
            for envelope in envelopes {
                let e = match envelope {
                    Ok(e) => e,
                    Err(rejected) => {
                        results.push(rejected);
                        continue;
                    }
                };
                let current = tx
                    .query_row(
                        "SELECT kind, revision, server_seq, deleted, expires_at, ciphertext FROM records \
                         WHERE account_id = ?1 AND type = ?2 AND id = ?3",
                        params![account_id, e.record_type, e.id],
                        |r| {
                            Ok(envelope_from_row(
                                e.record_type.clone(),
                                e.id.clone(),
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                &r.get::<_, Vec<u8>>(5)?,
                            ))
                        },
                    )
                    .optional()?;
                let current_revision = current.as_ref().map_or(0, |c| c.revision);
                if e.base_revision != current_revision {
                    results.push(PushResult::Conflict { current });
                    continue;
                }
                seq += 1;
                tx.execute(
                    "INSERT INTO records (account_id, type, id, kind, revision, deleted, server_seq, ciphertext, updated_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10) ON CONFLICT (account_id, type, id) DO UPDATE SET \
                     kind = excluded.kind, revision = excluded.revision, deleted = excluded.deleted, \
                     server_seq = excluded.server_seq, ciphertext = excluded.ciphertext, updated_at = excluded.updated_at, \
                     expires_at = excluded.expires_at",
                    params![account_id, e.record_type, e.id, e.kind, e.revision, e.deleted, seq, e.ciphertext, now, e.expires_at],
                )?;
                results.push(PushResult::Ok {
                    revision: e.revision,
                    server_seq: seq,
                });
            }
            tx.execute("UPDATE accounts SET seq = ?2 WHERE id = ?1", params![account_id, seq])?;
            tx.commit()?;
            Ok((results, seq))
        })
    }

    fn pull(
        &self,
        account_id: &str,
        after: i64,
        limit: u32,
        now: i64,
    ) -> StorageResult<PullResponse> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT type, id, kind, revision, server_seq, deleted, expires_at, ciphertext FROM records \
                 WHERE account_id = ?1 AND server_seq > ?2 AND (expires_at IS NULL OR expires_at > ?4) \
                 ORDER BY server_seq LIMIT ?3",
            )?;
            let mut envelopes = stmt
                .query_map(params![account_id, after, i64::from(limit) + 1, now], |r| {
                    Ok(envelope_from_row(
                        r.get(0)?,
                        r.get(1)?,
                        r.get(2)?,
                        r.get(3)?,
                        r.get(4)?,
                        r.get(5)?,
                        r.get(6)?,
                        &r.get::<_, Vec<u8>>(7)?,
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut more = envelopes.len() > limit as usize;
            envelopes.truncate(limit as usize);
            let mut bytes = 0;
            if let Some(cut) = envelopes.iter().position(|e| {
                bytes += e.ciphertext.len();
                bytes > PULL_PAGE_BYTES
            }) {
                // Keep at least one envelope per page.
                let keep = cut.max(1);
                if keep < envelopes.len() {
                    envelopes.truncate(keep);
                    more = true;
                }
            }
            let seq = if more {
                envelopes.last().and_then(|e| e.server_seq).unwrap_or(after)
            } else {
                c.query_row(
                    "SELECT seq FROM accounts WHERE id = ?1",
                    [account_id],
                    |r| r.get(0),
                )?
            };
            Ok(PullResponse {
                envelopes,
                seq,
                more,
            })
        })
    }

    fn sweep_expired(&self, now: i64) -> StorageResult<usize> {
        self.with(|c| {
            c.execute(
                "DELETE FROM records WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                [now],
            )
        })
    }

    fn account_seq(&self, account_id: &str) -> StorageResult<i64> {
        self.with(|c| {
            c.query_row(
                "SELECT seq FROM accounts WHERE id = ?1",
                [account_id],
                |r| r.get(0),
            )
        })
    }

    fn add_blob(&self, account_id: &str, id: &str, size: i64, now: i64) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "INSERT OR IGNORE INTO blobs (account_id, id, size, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![account_id, id, size, now],
            )
            .map(|_| ())
        })
    }

    fn remove_blob(&self, account_id: &str, id: &str) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "DELETE FROM blobs WHERE account_id = ?1 AND id = ?2",
                params![account_id, id],
            )
            .map(|_| ())
        })
    }

    fn stats(&self) -> StorageResult<Stats> {
        self.with(|c| {
            let count = |sql: &str| c.query_row(sql, [], |r| r.get::<_, i64>(0));
            Ok(Stats {
                accounts: count("SELECT COUNT(*) FROM accounts")?,
                devices: count("SELECT COUNT(*) FROM devices")?,
                records: count("SELECT COUNT(*) FROM records")?,
                record_bytes: count("SELECT COALESCE(SUM(LENGTH(ciphertext)), 0) FROM records")?,
                blobs: count("SELECT COUNT(*) FROM blobs")?,
                blob_bytes: count("SELECT COALESCE(SUM(size), 0) FROM blobs")?,
            })
        })
    }

    fn backup(&self, target: &Path) -> StorageResult<()> {
        let target = target
            .to_str()
            .ok_or_else(|| StorageError::Database("backup path is not UTF-8".into()))?
            .to_owned();
        self.with(|c| c.execute("VACUUM INTO ?1", [target]).map(|_| ()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new_account<'a>(username: &'a str, token: &'a [u8]) -> NewAccount<'a> {
        NewAccount {
            username,
            auth_hash: "hash",
            wrapped_key: "{}",
            invite_hash: None,
            device_name: "laptop",
            token_hash: token,
            now: 1,
        }
    }

    #[allow(clippy::result_large_err)]
    fn envelope(id: &str, base: i64) -> Result<IncomingEnvelope, PushResult> {
        Ok(IncomingEnvelope {
            record_type: "note".into(),
            id: id.into(),
            kind: "snapshot".into(),
            revision: base + 1,
            base_revision: base,
            deleted: false,
            expires_at: None,
            ciphertext: vec![base as u8; 4],
        })
    }

    #[test]
    fn first_account_is_admin_and_usernames_are_unique() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, d) = s.create_account(&new_account("ann", b"t1")).unwrap();
        assert!(a.admin);
        assert_eq!(d.account_id, a.id);
        let (b, _) = s.create_account(&new_account("bob", b"t2")).unwrap();
        assert!(!b.admin);
        assert!(matches!(
            s.create_account(&new_account("ann", b"t3")),
            Err(StorageError::UsernameTaken)
        ));
        let (who, device) = s.authenticate(b"t2", 2).unwrap().unwrap();
        assert_eq!(
            (who.username.as_str(), device.name.as_str()),
            ("bob", "laptop")
        );
        assert!(s.authenticate(b"nope", 2).unwrap().is_none());
    }

    #[test]
    fn invites_are_single_use_and_expire() {
        let s = SqliteStorage::open_in_memory().unwrap();
        s.create_invite(b"code", None, 0, 100).unwrap();
        s.create_invite(b"old", None, 0, 1).unwrap();
        let with = |name, token, code| NewAccount {
            invite_hash: Some(code),
            now: 5,
            ..new_account(name, token)
        };
        s.create_account(&with("ann", b"t1", b"code")).unwrap();
        assert!(matches!(
            s.create_account(&with("bob", b"t2", b"code")),
            Err(StorageError::InvalidInvite)
        ));
        assert!(matches!(
            s.create_account(&with("bob", b"t2", b"old")),
            Err(StorageError::InvalidInvite)
        ));
        assert_eq!(s.account_count().unwrap(), 1);
    }

    #[test]
    fn compare_and_swap_and_pull() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, _) = s.create_account(&new_account("ann", b"t1")).unwrap();
        let (results, seq) = s
            .push(&a.id, vec![envelope("n1", 0), envelope("n2", 0)], 1)
            .unwrap();
        assert_eq!(seq, 2);
        assert_eq!(
            results[1],
            PushResult::Ok {
                revision: 1,
                server_seq: 2
            }
        );
        // A stale base conflicts and returns the current version; a missing record conflicts
        // without one.
        let (results, seq) = s
            .push(
                &a.id,
                vec![envelope("n1", 0), envelope("n1", 1), envelope("zz", 3)],
                2,
            )
            .unwrap();
        assert_eq!(seq, 3);
        let PushResult::Conflict {
            current: Some(current),
        } = &results[0]
        else {
            panic!("{:?}", results[0])
        };
        assert_eq!(current.revision, 1);
        assert!(matches!(
            results[1],
            PushResult::Ok {
                revision: 2,
                server_seq: 3
            }
        ));
        assert_eq!(results[2], PushResult::Conflict { current: None });

        let all = s.pull(&a.id, 0, 500, 0).unwrap();
        assert_eq!(all.seq, 3);
        let ids: Vec<_> = all.envelopes.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["n2", "n1"]);
        let page = s.pull(&a.id, 0, 1, 0).unwrap();
        assert!(page.more);
        assert_eq!(page.seq, 2);
        assert_eq!(s.pull(&a.id, 3, 500, 0).unwrap().envelopes.len(), 0);
    }

    #[test]
    fn expired_records_vanish() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, _) = s.create_account(&new_account("ann", b"t1")).unwrap();
        #[allow(clippy::result_large_err)]
        let clip = |id: &str, base: i64, expires_at| -> Result<IncomingEnvelope, PushResult> {
            Ok(IncomingEnvelope {
                record_type: "clip".into(),
                expires_at: Some(expires_at),
                ..envelope(id, base).unwrap()
            })
        };
        s.push(
            &a.id,
            vec![clip("c1", 0, 100), clip("c2", 0, 200), envelope("n", 0)],
            1,
        )
        .unwrap();
        let ids = |now| -> Vec<String> {
            s.pull(&a.id, 0, 500, now)
                .unwrap()
                .envelopes
                .into_iter()
                .map(|e| e.id)
                .collect()
        };
        assert_eq!(ids(50), ["c1", "c2", "n"]);
        assert_eq!(
            s.pull(&a.id, 0, 500, 50).unwrap().envelopes[0].expires_at,
            Some(100)
        );
        assert_eq!(ids(150), ["c2", "n"]);
        // A push based on an expired record finds nothing there.
        let (results, _) = s.push(&a.id, vec![clip("c1", 1, 300)], 150).unwrap();
        assert_eq!(results[0], PushResult::Conflict { current: None });
        assert_eq!(s.sweep_expired(250).unwrap(), 1);
        assert_eq!(ids(0), ["n"]);
    }
}
