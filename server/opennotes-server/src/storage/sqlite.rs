//! SQLite storage for the small setup (one server instance). One connection behind a mutex in
//! WAL mode; every write is one short transaction, which is plenty for a family or a few hundred
//! users.

use std::path::Path;
use std::sync::Mutex;

use opennotes_core::crypto::random_bytes;
use opennotes_sync::protocol::{PullResponse, PushResult, StaleResponse, error_code};
use rusqlite::{Connection, OptionalExtension, Row, Transaction, params};

use super::{
    Account, Device, IncomingEnvelope, NewAccount, NewDevice, Pairing, PairingField, PairingSide,
    Stats, Storage, StorageError, StorageResponseParts, StorageResult, StoredKeyBox, Swept,
    envelope_from_row,
};

/// Version 3 = protocol 2 (decision 0011). Older databases hold protocol 1 accounts, which
/// can't be used any more: opening one starts empty (see [`SqliteStorage::was_reset`]).
/// Version 4 adds `accounts.quota_bytes` (decision 0014); a version 3 database is upgraded in
/// place.
const SCHEMA_VERSION: i32 = 5;
/// The oldest schema that is upgraded instead of emptied.
const PROTOCOL_2_SCHEMA: i32 = 3;
const SCHEMA: &str = "
CREATE TABLE meta (
    key TEXT PRIMARY KEY NOT NULL,
    value BLOB NOT NULL
);
CREATE TABLE accounts (
    id TEXT PRIMARY KEY NOT NULL,
    username TEXT NOT NULL UNIQUE,
    auth_hash TEXT NOT NULL,
    keyring TEXT NOT NULL,
    key_version INTEGER NOT NULL,
    admin_device_id TEXT,
    server_admin INTEGER NOT NULL DEFAULT 0,
    seq INTEGER NOT NULL DEFAULT 0,
    created_at INTEGER NOT NULL,
    quota_bytes INTEGER,
    admin_key TEXT,
    left_at INTEGER,
    left_group TEXT
);
CREATE TABLE devices (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    token_hash BLOB NOT NULL UNIQUE,
    public_key TEXT NOT NULL,
    key_box TEXT,
    key_box_version INTEGER,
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
    key_version INTEGER NOT NULL,
    deleted INTEGER NOT NULL,
    server_seq INTEGER NOT NULL,
    ciphertext BLOB NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER,
    PRIMARY KEY (account_id, type, id)
);
CREATE INDEX records_seq ON records(account_id, server_seq);
CREATE INDEX records_expiry ON records(expires_at) WHERE expires_at IS NOT NULL;
CREATE INDEX records_key ON records(account_id, key_version);
CREATE TABLE blobs (
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    id TEXT NOT NULL,
    size INTEGER NOT NULL,
    key_version INTEGER NOT NULL,
    created_at INTEGER NOT NULL,
    PRIMARY KEY (account_id, id)
);
CREATE TABLE pairings (
    id TEXT PRIMARY KEY NOT NULL,
    account_id TEXT NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
    created_by TEXT NOT NULL,
    ticket_hash BLOB,
    expires_at INTEGER NOT NULL,
    pake_device TEXT,
    pake_new TEXT,
    request TEXT,
    response TEXT,
    session_device_id TEXT,
    session_token TEXT
);
CREATE INDEX pairings_account ON pairings(account_id);
";

/// Tables of schema versions 1 and 2, dropped when upgrading to 3.
const OLD_TABLES: &str = "
DROP TABLE IF EXISTS blobs; DROP TABLE IF EXISTS records; DROP TABLE IF EXISTS invites;
DROP TABLE IF EXISTS devices; DROP TABLE IF EXISTS accounts; DROP TABLE IF EXISTS meta;
";

/// A pull page stops after about this many ciphertext bytes (at least one envelope), so
/// responses stay small even with large notes.
const PULL_PAGE_BYTES: usize = 8 * 1024 * 1024;

fn row_envelope(r: &Row) -> rusqlite::Result<opennotes_sync::protocol::Envelope> {
    Ok(envelope_from_row(
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        &r.get::<_, Vec<u8>>(8)?,
    ))
}

/// Bytes behind padded standard Base64 (the stored ciphertext of an envelope).
fn base64_decoded_len(text: &str) -> usize {
    let padding = text.bytes().rev().take_while(|b| *b == b'=').count();
    (text.len() / 4 * 3).saturating_sub(padding)
}

/// Bytes and counts of an account's records (envelope ciphertexts) and blobs.
fn usage(c: &Connection, account_id: &str) -> rusqlite::Result<StorageResponseParts> {
    let (records, record_bytes): (i64, i64) = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(LENGTH(ciphertext)), 0) FROM records WHERE account_id = ?1",
        [account_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let (blobs, blob_bytes): (i64, i64) = c.query_row(
        "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM blobs WHERE account_id = ?1",
        [account_id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let notes: i64 = c.query_row(
        "SELECT COUNT(*) FROM records WHERE account_id = ?1 AND type = 'note' AND deleted = 0",
        [account_id],
        |r| r.get(0),
    )?;
    let parts = |records: i64, blobs: i64| opennotes_sync::protocol::StorageParts {
        records: records as u64,
        blobs: blobs as u64,
        notes: None,
    };
    Ok(StorageResponseParts {
        bytes: parts(record_bytes, blob_bytes),
        count: opennotes_sync::protocol::StorageParts {
            notes: Some(notes as u64),
            ..parts(records, blobs)
        },
    })
}

/// `last_seen_at` is written at most this often per device.
const LAST_SEEN_RESOLUTION_MS: i64 = 60_000;

pub struct SqliteStorage {
    conn: Mutex<Connection>,
    was_reset: bool,
}

fn db(e: rusqlite::Error) -> StorageError {
    StorageError::Database(e.to_string())
}

fn account(row: &Row) -> rusqlite::Result<Account> {
    Ok(Account {
        id: row.get(0)?,
        username: row.get(1)?,
        auth_hash: row.get(2)?,
        keyring: row.get(3)?,
        key_version: row.get(4)?,
        admin_device_id: row.get(5)?,
        server_admin: row.get(6)?,
        seq: row.get(7)?,
        created_at: row.get(8)?,
        admin_key: row.get(9)?,
        left_at: row.get(10)?,
        left_group: row.get(11)?,
    })
}

const ACCOUNT_COLUMNS: &str = "id, username, auth_hash, keyring, key_version, admin_device_id, \
     server_admin, seq, created_at, admin_key, left_at, left_group";

fn device(row: &Row) -> rusqlite::Result<Device> {
    Ok(Device {
        id: row.get(0)?,
        account_id: row.get(1)?,
        name: row.get(2)?,
        public_key: row.get(3)?,
        created_at: row.get(4)?,
        last_seen_at: row.get(5)?,
    })
}

const DEVICE_COLUMNS: &str = "id, account_id, name, public_key, created_at, last_seen_at";

fn pairing(row: &Row) -> rusqlite::Result<Pairing> {
    Ok(Pairing {
        id: row.get(0)?,
        account_id: row.get(1)?,
        created_by: Some(PairingSide::parse(&row.get::<_, String>(2)?)),
        ticket_hash: row.get(3)?,
        expires_at: row.get(4)?,
        pake_device: row.get(5)?,
        pake_new: row.get(6)?,
        request: row.get(7)?,
        response: row.get(8)?,
        session_device_id: row.get(9)?,
        session_token: row.get(10)?,
    })
}

const PAIRING_COLUMNS: &str = "id, account_id, created_by, ticket_hash, expires_at, pake_device, \
     pake_new, request, response, session_device_id, session_token";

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
        if version > SCHEMA_VERSION {
            return Err(StorageError::Database(
                "the database was created by a newer opennotes-server".into(),
            ));
        }
        let was_reset = version > 0 && version < PROTOCOL_2_SCHEMA;
        // Version 5 (decision 0021): the administrator key and leaving the server.
        const V5: &str = "ALTER TABLE accounts ADD COLUMN admin_key TEXT; \
                          ALTER TABLE accounts ADD COLUMN left_at INTEGER; \
                          ALTER TABLE accounts ADD COLUMN left_group TEXT;";
        if version == PROTOCOL_2_SCHEMA || version == 4 {
            let quota = if version == PROTOCOL_2_SCHEMA {
                "ALTER TABLE accounts ADD COLUMN quota_bytes INTEGER;"
            } else {
                ""
            };
            conn.execute_batch(&format!(
                "BEGIN; {quota} {V5} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))
            .map_err(db)?;
        } else if version < SCHEMA_VERSION {
            conn.execute_batch(&format!(
                "BEGIN; {OLD_TABLES} {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION};"
            ))
            .map_err(db)?;
            conn.execute(
                "INSERT INTO meta (key, value) VALUES ('server_secret', ?1)",
                [random_bytes(32)],
            )
            .map_err(db)?;
            conn.execute_batch("COMMIT;").map_err(db)?;
        }
        Ok(SqliteStorage {
            conn: Mutex::new(conn),
            was_reset,
        })
    }

    /// The database held protocol 1 data and was emptied on opening; the caller deletes the
    /// blobs too.
    pub fn was_reset(&self) -> bool {
        self.was_reset
    }

    fn with<T>(&self, f: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> StorageResult<T> {
        let mut conn = self.conn.lock().unwrap_or_else(|p| p.into_inner());
        f(&mut conn).map_err(db)
    }
}

fn insert_device(
    conn: &Connection,
    account_id: &str,
    new: &NewDevice,
    now: i64,
) -> rusqlite::Result<Device> {
    let device = Device {
        id: uuid::Uuid::new_v4().to_string(),
        account_id: account_id.to_owned(),
        name: new.name.to_owned(),
        public_key: new.public_key.to_owned(),
        created_at: now,
        last_seen_at: now,
    };
    conn.execute(
        "INSERT INTO devices (id, account_id, name, token_hash, public_key, key_box, key_box_version, created_at, last_seen_at) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8)",
        params![
            device.id,
            account_id,
            new.name,
            new.token_hash,
            new.public_key,
            new.key_box.as_ref().map(|b| &b.key_box),
            new.key_box.as_ref().map(|b| b.key_version),
            now
        ],
    )?;
    // The first device after the last one left becomes the admin device.
    conn.execute(
        "UPDATE accounts SET admin_device_id = ?2 WHERE id = ?1 AND admin_device_id IS NULL",
        params![account_id, device.id],
    )?;
    Ok(device)
}

fn set_boxes(
    tx: &Transaction,
    account_id: &str,
    version: u32,
    boxes: &[(String, String)],
) -> rusqlite::Result<()> {
    for (device_id, key_box) in boxes {
        tx.execute(
            "UPDATE devices SET key_box = ?3, key_box_version = ?4 WHERE account_id = ?1 AND id = ?2",
            params![account_id, device_id, key_box, version],
        )?;
    }
    Ok(())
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
        let mut account = Account {
            id: uuid::Uuid::new_v4().to_string(),
            username: new.username.to_owned(),
            auth_hash: new.auth_hash.to_owned(),
            keyring: new.keyring.to_owned(),
            key_version: new.key_version,
            admin_device_id: None,
            server_admin: tx
                .query_row("SELECT COUNT(*) = 0 FROM accounts", [], |r| r.get(0))
                .map_err(db)?,
            seq: 0,
            created_at: new.now,
            admin_key: new.admin_key.map(str::to_owned),
            left_at: None,
            left_group: None,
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
                "INSERT INTO accounts ({ACCOUNT_COLUMNS}) \
                 VALUES (?1, ?2, ?3, ?4, ?5, NULL, ?6, ?7, ?8, ?9, NULL, NULL)"
            ),
            params![
                account.id,
                account.username,
                account.auth_hash,
                account.keyring,
                account.key_version,
                account.server_admin,
                account.seq,
                account.created_at,
                account.admin_key
            ],
        )
        .map_err(db)?;
        let device = insert_device(&tx, &account.id, &new.device, new.now).map_err(db)?;
        account.admin_device_id = Some(device.id.clone());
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

    fn accounts(&self) -> StorageResult<Vec<Account>> {
        self.with(|c| {
            let mut stmt = c.prepare(&format!(
                "SELECT {ACCOUNT_COLUMNS} FROM accounts ORDER BY username"
            ))?;
            stmt.query_map([], account)?.collect()
        })
    }

    fn delete_account(&self, account_id: &str) -> StorageResult<bool> {
        // Devices, records, blobs and pairings go with it (ON DELETE CASCADE).
        self.with(|c| Ok(c.execute("DELETE FROM accounts WHERE id = ?1", [account_id])? > 0))
    }

    fn account(&self, account_id: &str) -> StorageResult<Option<Account>> {
        self.with(|c| {
            c.query_row(
                &format!("SELECT {ACCOUNT_COLUMNS} FROM accounts WHERE id = ?1"),
                [account_id],
                account,
            )
            .optional()
        })
    }

    fn set_admin_key(&self, account_id: &str, admin_key: &str) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "UPDATE accounts SET admin_key = ?2 WHERE id = ?1",
                params![account_id, admin_key],
            )
            .map(|_| ())
        })
    }

    fn leave(&self, account_id: &str, group: &str, now: i64) -> StorageResult<Vec<String>> {
        self.with(|c| {
            let tx = c.transaction()?;
            let blobs = {
                let mut stmt = tx.prepare("SELECT id FROM blobs WHERE account_id = ?1")?;
                stmt.query_map([account_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<Vec<String>>>()?
            };
            tx.execute("DELETE FROM blobs WHERE account_id = ?1", [account_id])?;
            tx.execute("DELETE FROM records WHERE account_id = ?1", [account_id])?;
            tx.execute("DELETE FROM pairings WHERE account_id = ?1", [account_id])?;
            tx.execute(
                "UPDATE devices SET key_box = NULL, key_box_version = NULL WHERE account_id = ?1",
                [account_id],
            )?;
            tx.execute(
                "UPDATE accounts SET left_at = ?2, left_group = ?3 WHERE id = ?1",
                params![account_id, now, group],
            )?;
            tx.commit()?;
            Ok(blobs)
        })
    }

    fn create_device(&self, account_id: &str, new: &NewDevice, now: i64) -> StorageResult<Device> {
        self.with(|c| {
            let tx = c.transaction()?;
            let device = insert_device(&tx, account_id, new, now)?;
            tx.commit()?;
            Ok(device)
        })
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
            let tx = c.transaction()?;
            let deleted = tx.execute(
                "DELETE FROM devices WHERE account_id = ?1 AND id = ?2",
                params![account_id, device_id],
            )? > 0;
            tx.execute(
                "UPDATE accounts SET admin_device_id = NULL WHERE id = ?1 AND admin_device_id = ?2",
                params![account_id, device_id],
            )?;
            tx.commit()?;
            Ok(deleted)
        })
    }

    fn set_admin_device(&self, account_id: &str, device_id: &str) -> StorageResult<bool> {
        self.with(|c| {
            c.execute(
                "UPDATE accounts SET admin_device_id = ?2 WHERE id = ?1 \
                 AND EXISTS(SELECT 1 FROM devices WHERE account_id = ?1 AND id = ?2)",
                params![account_id, device_id],
            )
            .map(|n| n > 0)
        })
    }

    fn key_box(&self, device_id: &str) -> StorageResult<Option<StoredKeyBox>> {
        self.with(|c| {
            c.query_row(
                "SELECT key_box, key_box_version FROM devices WHERE id = ?1 AND key_box IS NOT NULL",
                [device_id],
                |r| {
                    Ok(StoredKeyBox {
                        key_box: r.get(0)?,
                        key_version: r.get(1)?,
                    })
                },
            )
            .optional()
        })
    }

    fn set_key_box(&self, device_id: &str, key_box: &StoredKeyBox) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "UPDATE devices SET key_box = ?2, key_box_version = ?3 WHERE id = ?1",
                params![device_id, key_box.key_box, key_box.key_version],
            )
            .map(|_| ())
        })
    }

    fn rotate(
        &self,
        account_id: &str,
        auth_hash: &str,
        keyring: &str,
        key_version: u32,
        boxes: &[(String, String)],
    ) -> StorageResult<()> {
        self.with(|c| {
            let tx = c.transaction()?;
            tx.execute(
                "UPDATE accounts SET auth_hash = ?2, keyring = ?3, key_version = ?4 WHERE id = ?1",
                params![account_id, auth_hash, keyring, key_version],
            )?;
            let keep: Vec<&str> = boxes.iter().map(|(id, _)| id.as_str()).collect();
            let ids: Vec<String> = {
                let mut stmt = tx.prepare("SELECT id FROM devices WHERE account_id = ?1")?;
                stmt.query_map([account_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            for id in ids.iter().filter(|id| !keep.contains(&id.as_str())) {
                tx.execute("DELETE FROM devices WHERE id = ?1", [id])?;
            }
            set_boxes(&tx, account_id, key_version, boxes)?;
            tx.commit()
        })
    }

    fn replace_key_boxes(
        &self,
        account_id: &str,
        key_version: u32,
        boxes: &[(String, String)],
    ) -> StorageResult<bool> {
        self.with(|c| {
            let tx = c.transaction()?;
            let ids: Vec<String> = {
                let mut stmt = tx.prepare("SELECT id FROM devices WHERE account_id = ?1")?;
                stmt.query_map([account_id], |r| r.get(0))?
                    .collect::<rusqlite::Result<_>>()?
            };
            let current: u32 = tx.query_row(
                "SELECT key_version FROM accounts WHERE id = ?1",
                [account_id],
                |r| r.get(0),
            )?;
            if current != key_version || !ids.iter().all(|id| boxes.iter().any(|(b, _)| b == id)) {
                return Ok(false);
            }
            set_boxes(&tx, account_id, key_version, boxes)?;
            tx.commit()?;
            Ok(true)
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
        limit: Option<u64>,
    ) -> StorageResult<(Vec<PushResult>, i64)> {
        self.with(|c| {
            let tx = c.transaction()?;
            let mut used = match limit {
                Some(_) => usage(&tx, account_id)?.bytes.total() as i64,
                None => 0,
            };
            let (mut seq, key_version): (i64, u32) = tx.query_row(
                "SELECT seq, key_version FROM accounts WHERE id = ?1",
                [account_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut results = Vec::with_capacity(envelopes.len());
            for envelope in envelopes {
                let e = match envelope {
                    Ok(e) => e,
                    Err(rejected) => {
                        results.push(rejected);
                        continue;
                    }
                };
                if e.key_version != key_version {
                    results.push(PushResult::Rejected {
                        error: error_code::STALE_KEY.into(),
                        message: format!("the account uses key version {key_version}"),
                    });
                    continue;
                }
                let current = tx
                    .query_row(
                        // Expired records count as missing (spec/SYNC.md, "Expiring records");
                        // the sweep deletes them and their blobs.
                        "SELECT kind, revision, key_version, server_seq, deleted, expires_at, ciphertext FROM records \
                         WHERE account_id = ?1 AND type = ?2 AND id = ?3 AND (expires_at IS NULL OR expires_at > ?4)",
                        params![account_id, e.record_type, e.id, now],
                        |r| {
                            Ok(envelope_from_row(
                                e.record_type.clone(),
                                e.id.clone(),
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                &r.get::<_, Vec<u8>>(6)?,
                            ))
                        },
                    )
                    .optional()?;
                let current_revision = current.as_ref().map_or(0, |c| c.revision);
                if e.base_revision != current_revision {
                    results.push(PushResult::Conflict { current });
                    continue;
                }
                // Only growth counts against the limit: shrinking writes (tombstones) pass.
                let old_size = current
                    .as_ref()
                    .map_or(0, |c| base64_decoded_len(&c.ciphertext) as i64);
                let growth = e.ciphertext.len() as i64 - old_size;
                if let Some(limit) = limit
                    && growth > 0
                    && used + growth > limit as i64
                {
                    results.push(PushResult::Rejected {
                        error: error_code::QUOTA_EXCEEDED.into(),
                        message: format!("the account may store {limit} bytes"),
                    });
                    continue;
                }
                used += growth;
                seq += 1;
                tx.execute(
                    "INSERT INTO records (account_id, type, id, kind, revision, key_version, deleted, server_seq, ciphertext, updated_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) ON CONFLICT (account_id, type, id) DO UPDATE SET \
                     kind = excluded.kind, revision = excluded.revision, key_version = excluded.key_version, \
                     deleted = excluded.deleted, server_seq = excluded.server_seq, ciphertext = excluded.ciphertext, \
                     updated_at = excluded.updated_at, expires_at = excluded.expires_at",
                    params![account_id, e.record_type, e.id, e.kind, e.revision, e.key_version, e.deleted, seq, e.ciphertext, now, e.expires_at],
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
                "SELECT type, id, kind, revision, key_version, server_seq, deleted, expires_at, ciphertext FROM records \
                 WHERE account_id = ?1 AND server_seq > ?2 AND (expires_at IS NULL OR expires_at > ?4) \
                 ORDER BY server_seq LIMIT ?3",
            )?;
            let mut envelopes = stmt
                .query_map(params![account_id, after, i64::from(limit) + 1, now], row_envelope)?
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
            let (account_seq, key_version): (i64, u32) = c.query_row(
                "SELECT seq, key_version FROM accounts WHERE id = ?1",
                [account_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let seq = if more {
                envelopes.last().and_then(|e| e.server_seq).unwrap_or(after)
            } else {
                account_seq
            };
            Ok(PullResponse {
                envelopes,
                seq,
                more,
                key_version,
            })
        })
    }

    fn stale(
        &self,
        account_id: &str,
        key_version: u32,
        limit: u32,
    ) -> StorageResult<StaleResponse> {
        self.with(|c| {
            let mut stmt = c.prepare(
                "SELECT type, id, kind, revision, key_version, server_seq, deleted, expires_at, ciphertext FROM records \
                 WHERE account_id = ?1 AND key_version < ?2 ORDER BY server_seq LIMIT ?3",
            )?;
            let mut envelopes = stmt
                .query_map(params![account_id, key_version, i64::from(limit) + 1], row_envelope)?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            let mut stmt = c.prepare(
                "SELECT id FROM blobs WHERE account_id = ?1 AND key_version < ?2 ORDER BY id LIMIT ?3",
            )?;
            let mut blobs = stmt
                .query_map(params![account_id, key_version, i64::from(limit) + 1], |r| r.get(0))?
                .collect::<rusqlite::Result<Vec<String>>>()?;
            let more = envelopes.len() > limit as usize || blobs.len() > limit as usize;
            envelopes.truncate(limit as usize);
            blobs.truncate(limit as usize);
            Ok(StaleResponse {
                envelopes,
                blobs,
                more,
            })
        })
    }

    fn sweep_expired(&self, now: i64) -> StorageResult<Swept> {
        self.with(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM pairings WHERE expires_at <= ?1", [now])?;
            // Blobs of expired records (file clips, decision 0018) go with them.
            let blobs = {
                let mut stmt = tx.prepare(
                    "SELECT b.account_id, b.id FROM blobs b JOIN records r \
                     ON r.account_id = b.account_id AND r.id = b.id \
                     WHERE r.expires_at IS NOT NULL AND r.expires_at <= ?1",
                )?;
                stmt.query_map([now], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<rusqlite::Result<Vec<(String, String)>>>()?
            };
            for (account_id, id) in &blobs {
                tx.execute(
                    "DELETE FROM blobs WHERE account_id = ?1 AND id = ?2",
                    params![account_id, id],
                )?;
            }
            let records = tx.execute(
                "DELETE FROM records WHERE expires_at IS NOT NULL AND expires_at <= ?1",
                [now],
            )?;
            // Accounts whose group left the server long enough ago (decision 0021).
            tx.execute(
                "DELETE FROM accounts WHERE left_at IS NOT NULL AND left_at <= ?1",
                [now - super::LEFT_ACCOUNT_DAYS * 24 * 60 * 60 * 1000],
            )?;
            tx.commit()?;
            Ok(Swept { records, blobs })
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

    fn add_blob(
        &self,
        account_id: &str,
        id: &str,
        size: i64,
        key_version: u32,
        now: i64,
    ) -> StorageResult<()> {
        self.with(|c| {
            c.execute(
                "INSERT INTO blobs (account_id, id, size, key_version, created_at) VALUES (?1, ?2, ?3, ?4, ?5) \
                 ON CONFLICT (account_id, id) DO UPDATE SET size = excluded.size, key_version = excluded.key_version",
                params![account_id, id, size, key_version, now],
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

    fn create_pairing(
        &self,
        account_id: &str,
        created_by: PairingSide,
        ticket_hash: Option<&[u8]>,
        _now: i64,
        expires_at: i64,
    ) -> StorageResult<Pairing> {
        self.with(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM pairings WHERE account_id = ?1", [account_id])?;
            let pairing = Pairing {
                id: uuid::Uuid::new_v4().to_string(),
                account_id: account_id.to_owned(),
                created_by: Some(created_by),
                ticket_hash: ticket_hash.map(<[u8]>::to_vec),
                expires_at,
                ..Pairing::default()
            };
            tx.execute(
                "INSERT INTO pairings (id, account_id, created_by, ticket_hash, expires_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![pairing.id, account_id, created_by.as_str(), pairing.ticket_hash, expires_at],
            )?;
            tx.commit()?;
            Ok(pairing)
        })
    }

    fn open_pairing(
        &self,
        account_id: &str,
        created_by: PairingSide,
        now: i64,
    ) -> StorageResult<Option<Pairing>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT {PAIRING_COLUMNS} FROM pairings WHERE account_id = ?1 AND created_by = ?2 AND expires_at > ?3"
                ),
                params![account_id, created_by.as_str(), now],
                pairing,
            )
            .optional()
        })
    }

    fn pairing(&self, id: &str, now: i64) -> StorageResult<Option<Pairing>> {
        self.with(|c| {
            c.query_row(
                &format!(
                    "SELECT {PAIRING_COLUMNS} FROM pairings WHERE id = ?1 AND expires_at > ?2"
                ),
                params![id, now],
                pairing,
            )
            .optional()
        })
    }

    fn join_pairing(&self, id: &str, ticket_hash: &[u8]) -> StorageResult<bool> {
        self.with(|c| {
            c.execute(
                "UPDATE pairings SET ticket_hash = ?2 WHERE id = ?1 AND ticket_hash IS NULL",
                params![id, ticket_hash],
            )
            .map(|n| n > 0)
        })
    }

    fn set_pairing_field(&self, id: &str, field: PairingField, value: &str) -> StorageResult<bool> {
        let column = match field {
            PairingField::PakeDevice => "pake_device",
            PairingField::PakeNew => "pake_new",
            PairingField::Request => "request",
        };
        self.with(|c| {
            c.execute(
                &format!("UPDATE pairings SET {column} = ?2 WHERE id = ?1 AND {column} IS NULL"),
                params![id, value],
            )
            .map(|n| n > 0)
        })
    }

    fn approve_pairing(
        &self,
        pairing: &Pairing,
        new: &NewDevice,
        session_token: &str,
        response: &str,
        now: i64,
    ) -> StorageResult<Device> {
        self.with(|c| {
            let tx = c.transaction()?;
            let device = insert_device(&tx, &pairing.account_id, new, now)?;
            tx.execute(
                "UPDATE pairings SET response = ?2, session_device_id = ?3, session_token = ?4 WHERE id = ?1",
                params![pairing.id, response, device.id, session_token],
            )?;
            tx.commit()?;
            Ok(device)
        })
    }

    fn delete_pairing(&self, id: &str) -> StorageResult<()> {
        self.with(|c| {
            c.execute("DELETE FROM pairings WHERE id = ?1", [id])
                .map(|_| ())
        })
    }

    fn usage(&self, account_id: &str) -> StorageResult<StorageResponseParts> {
        self.with(|c| usage(c, account_id))
    }

    fn quota(&self, account_id: &str) -> StorageResult<Option<Option<u64>>> {
        self.with(|c| {
            let raw: Option<i64> = c.query_row(
                "SELECT quota_bytes FROM accounts WHERE id = ?1",
                [account_id],
                |r| r.get(0),
            )?;
            Ok(raw.map(|q| u64::try_from(q).ok()))
        })
    }

    fn set_quota(&self, username: &str, quota: Option<Option<u64>>) -> StorageResult<bool> {
        // NULL = the server default, -1 = no limit.
        let raw: Option<i64> = quota.map(|q| q.map_or(-1, |bytes| bytes as i64));
        self.with(|c| {
            c.execute(
                "UPDATE accounts SET quota_bytes = ?2 WHERE username = ?1",
                params![username, raw],
            )
            .map(|n| n > 0)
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

    fn device<'a>(name: &'a str, token: &'a [u8]) -> NewDevice<'a> {
        NewDevice {
            name,
            public_key: "pk",
            key_box: Some(StoredKeyBox {
                key_box: "{}".into(),
                key_version: 1,
            }),
            token_hash: token,
        }
    }

    fn new_account<'a>(username: &'a str, token: &'a [u8]) -> NewAccount<'a> {
        NewAccount {
            username,
            auth_hash: "hash",
            keyring: "ring",
            key_version: 1,
            invite_hash: None,
            device: device("laptop", token),
            now: 1,
            admin_key: None,
        }
    }

    #[allow(clippy::result_large_err)]
    fn envelope(id: &str, base: i64) -> Result<IncomingEnvelope, PushResult> {
        Ok(IncomingEnvelope {
            record_type: "note".into(),
            id: id.into(),
            kind: "snapshot".into(),
            revision: base + 1,
            key_version: 1,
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
        assert!(a.server_admin);
        assert_eq!(a.admin_device_id.as_deref(), Some(d.id.as_str()));
        assert_eq!(d.account_id, a.id);
        let (b, _) = s.create_account(&new_account("bob", b"t2")).unwrap();
        assert!(!b.server_admin);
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
            .push(&a.id, vec![envelope("n1", 0), envelope("n2", 0)], 1, None)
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
                None,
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
    fn deleting_an_account_removes_everything_of_it() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, d) = s.create_account(&new_account("ann", b"t1")).unwrap();
        let (b, _) = s.create_account(&new_account("bob", b"t2")).unwrap();
        s.push(&a.id, vec![envelope("n", 0)], 1, None).unwrap();
        s.add_blob(&a.id, "img", 10, 1, 1).unwrap();
        assert_eq!(
            s.accounts()
                .unwrap()
                .iter()
                .map(|x| x.username.as_str())
                .collect::<Vec<_>>(),
            ["ann", "bob"]
        );

        assert!(s.delete_account(&a.id).unwrap());
        assert!(!s.delete_account(&a.id).unwrap());
        assert!(s.account(&a.id).unwrap().is_none());
        assert!(s.devices(&a.id).unwrap().is_empty());
        assert!(
            s.authenticate(b"t1", 2).unwrap().is_none(),
            "{} logged out",
            d.name
        );
        assert_eq!(s.usage(&a.id).unwrap().bytes.total(), 0);
        assert_eq!(s.accounts().unwrap().len(), 1);
        assert!(s.account(&b.id).unwrap().is_some(), "other accounts stay");
        // The username is free again.
        s.create_account(&new_account("ann", b"t3")).unwrap();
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
            None,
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
        let (results, _) = s.push(&a.id, vec![clip("c1", 1, 300)], 150, None).unwrap();
        assert_eq!(results[0], PushResult::Conflict { current: None });
        s.add_blob(&a.id, "c2", 10, 1, 1).unwrap();
        s.add_blob(&a.id, "n", 10, 1, 1).unwrap();
        let swept = s.sweep_expired(250).unwrap();
        assert_eq!(swept.records, 2);
        assert_eq!(swept.blobs, [(a.id.clone(), "c2".to_string())]);
        assert_eq!(s.usage(&a.id).unwrap().count.blobs, 1);
        assert_eq!(ids(0), ["n"]);
    }

    #[test]
    fn admin_device_and_rotation() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, admin) = s.create_account(&new_account("ann", b"t1")).unwrap();
        let phone = s.create_device(&a.id, &device("phone", b"t2"), 2).unwrap();
        let tablet = s.create_device(&a.id, &device("tablet", b"t3"), 3).unwrap();
        assert_eq!(
            s.account(&a.id).unwrap().unwrap().admin_device_id,
            Some(admin.id.clone())
        );
        assert!(s.set_admin_device(&a.id, &phone.id).unwrap());
        assert!(!s.set_admin_device(&a.id, "other").unwrap());
        s.push(&a.id, vec![envelope("n1", 0)], 4, None).unwrap();
        // Rotation keeps the devices with a box and removes the others.
        s.rotate(
            &a.id,
            "new",
            "ring2",
            2,
            &[
                (phone.id.clone(), "box-p".into()),
                (admin.id.clone(), "box-a".into()),
            ],
        )
        .unwrap();
        let names: Vec<_> = s
            .devices(&a.id)
            .unwrap()
            .into_iter()
            .map(|d| d.name)
            .collect();
        assert_eq!(names, ["laptop", "phone"]);
        assert!(s.authenticate(b"t3", 5).unwrap().is_none());
        let _ = tablet;
        assert_eq!(s.key_box(&phone.id).unwrap().unwrap().key_version, 2);
        let account = s.account(&a.id).unwrap().unwrap();
        assert_eq!(
            (account.key_version, account.keyring.as_str()),
            (2, "ring2")
        );
        // Old envelopes are stale, and pushes with the old key are refused.
        let stale = s.stale(&a.id, 2, 100).unwrap();
        assert_eq!(stale.envelopes.len(), 1);
        let (results, _) = s.push(&a.id, vec![envelope("n2", 0)], 6, None).unwrap();
        assert!(matches!(&results[0], PushResult::Rejected { error, .. } if error == "stale_key"));
        s.add_blob(&a.id, "b1", 10, 1, 6).unwrap();
        assert_eq!(s.stale(&a.id, 2, 100).unwrap().blobs, ["b1"]);
        s.add_blob(&a.id, "b1", 10, 2, 7).unwrap();
        assert!(s.stale(&a.id, 2, 100).unwrap().blobs.is_empty());
        // Replacing the boxes needs one for every device.
        assert!(
            !s.replace_key_boxes(&a.id, 2, &[(phone.id.clone(), "b".into())])
                .unwrap()
        );
        assert!(
            s.replace_key_boxes(
                &a.id,
                2,
                &[
                    (phone.id.clone(), "b".into()),
                    (admin.id.clone(), "b".into())
                ]
            )
            .unwrap()
        );
        // Removing the admin device leaves none; the next device becomes admin.
        assert!(s.delete_device(&a.id, &phone.id).unwrap());
        assert_eq!(s.account(&a.id).unwrap().unwrap().admin_device_id, None);
        let next = s.create_device(&a.id, &device("new", b"t4"), 8).unwrap();
        assert_eq!(
            s.account(&a.id).unwrap().unwrap().admin_device_id,
            Some(next.id)
        );
    }

    #[test]
    fn quotas_and_the_upgrade_from_schema_3() {
        let dir = std::env::temp_dir().join(format!("opennotes-quota-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("db.sqlite");
        {
            // A protocol 2 database from before quotas.
            let s = SqliteStorage::open(&path).unwrap();
            s.create_account(&new_account("ann", b"t1")).unwrap();
            s.with(|c| {
                c.execute_batch(
                    "ALTER TABLE accounts DROP COLUMN quota_bytes; \
                     ALTER TABLE accounts DROP COLUMN admin_key; \
                     ALTER TABLE accounts DROP COLUMN left_at; \
                     ALTER TABLE accounts DROP COLUMN left_group; PRAGMA user_version = 3;",
                )
            })
            .unwrap();
        }
        let s = SqliteStorage::open(&path).unwrap();
        assert!(!s.was_reset(), "schema 3 is upgraded, not emptied");
        let a = s.account_by_username("ann").unwrap().unwrap();
        assert_eq!(s.quota(&a.id).unwrap(), None);
        assert!(s.set_quota("ann", Some(Some(1000))).unwrap());
        assert_eq!(s.quota(&a.id).unwrap(), Some(Some(1000)));
        assert!(s.set_quota("ann", Some(None)).unwrap());
        assert_eq!(s.quota(&a.id).unwrap(), Some(None));
        assert!(s.set_quota("ann", None).unwrap());
        assert_eq!(s.quota(&a.id).unwrap(), None);
        assert!(!s.set_quota("nobody", None).unwrap());

        // Growth beyond the limit is refused, the same size passes.
        let (results, _) = s
            .push(&a.id, vec![envelope("n1", 0)], 1, Some(10_000))
            .unwrap();
        assert!(matches!(results[0], PushResult::Ok { .. }));
        let used = s.usage(&a.id).unwrap();
        assert_eq!(used.count.records, 1);
        let full = Some(used.bytes.total());
        let (results, _) = s.push(&a.id, vec![envelope("n2", 0)], 2, full).unwrap();
        assert!(
            matches!(&results[0], PushResult::Rejected { error, .. } if error == "quota_exceeded")
        );
        let (results, _) = s.push(&a.id, vec![envelope("n1", 1)], 3, full).unwrap();
        assert!(matches!(results[0], PushResult::Ok { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pairings() {
        let s = SqliteStorage::open_in_memory().unwrap();
        let (a, _) = s.create_account(&new_account("ann", b"t1")).unwrap();
        let first = s
            .create_pairing(&a.id, PairingSide::SignedIn, None, 1, 100)
            .unwrap();
        let p = s
            .create_pairing(&a.id, PairingSide::SignedIn, None, 1, 100)
            .unwrap();
        assert!(s.pairing(&first.id, 2).unwrap().is_none(), "replaced");
        assert!(
            s.open_pairing(&a.id, PairingSide::New, 2)
                .unwrap()
                .is_none()
        );
        assert_eq!(
            s.open_pairing(&a.id, PairingSide::SignedIn, 2)
                .unwrap()
                .unwrap()
                .id,
            p.id
        );
        assert!(s.join_pairing(&p.id, b"ticket").unwrap());
        assert!(!s.join_pairing(&p.id, b"other").unwrap());
        assert!(
            s.set_pairing_field(&p.id, PairingField::PakeDevice, "m1")
                .unwrap()
        );
        assert!(
            !s.set_pairing_field(&p.id, PairingField::PakeDevice, "m2")
                .unwrap()
        );
        let stored = s.pairing(&p.id, 2).unwrap().unwrap();
        assert_eq!(stored.pake_device.as_deref(), Some("m1"));
        let device = s
            .approve_pairing(&stored, &device("phone", b"t2"), "token", "resp", 3)
            .unwrap();
        let approved = s.pairing(&p.id, 3).unwrap().unwrap();
        assert_eq!(approved.session_device_id, Some(device.id));
        assert_eq!(approved.response.as_deref(), Some("resp"));
        assert!(s.pairing(&p.id, 100).unwrap().is_none(), "expired");
        s.sweep_expired(100).unwrap();
        s.delete_pairing(&p.id).unwrap();
    }

    #[test]
    fn protocol_1_databases_start_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("db");
        {
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch("CREATE TABLE accounts (id TEXT); PRAGMA user_version = 2;")
                .unwrap();
        }
        let s = SqliteStorage::open(&path).unwrap();
        assert!(s.was_reset());
        assert_eq!(s.account_count().unwrap(), 0);
        drop(s);
        assert!(!SqliteStorage::open(&path).unwrap().was_reset());
    }
}
