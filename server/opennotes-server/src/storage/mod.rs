//! Persistent state of the server behind one interface (spec/SYNC.md, "Growing from small to
//! large"): SQLite now, PostgreSQL later. Calls are blocking; the API runs them on the blocking
//! thread pool.

mod sqlite;

pub use sqlite::SqliteStorage;

use opennotes_sync::protocol::{Envelope, PullResponse, PushResult};

pub type StorageResult<T> = Result<T, StorageError>;

#[derive(Debug)]
pub enum StorageError {
    UsernameTaken,
    InvalidInvite,
    Database(String),
}

impl std::fmt::Display for StorageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StorageError::UsernameTaken => write!(f, "username taken"),
            StorageError::InvalidInvite => write!(f, "invalid invite"),
            StorageError::Database(e) => write!(f, "database: {e}"),
        }
    }
}

impl std::error::Error for StorageError {}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub username: String,
    /// Argon2id PHC string of the auth key.
    pub auth_hash: String,
    /// The wrapped account key as JSON.
    pub wrapped_key: String,
    pub admin: bool,
    pub seq: i64,
    pub created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub account_id: String,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: i64,
}

pub struct NewAccount<'a> {
    pub username: &'a str,
    pub auth_hash: &'a str,
    pub wrapped_key: &'a str,
    /// SHA-256 of the normalized invite code, if one is needed.
    pub invite_hash: Option<&'a [u8]>,
    pub device_name: &'a str,
    pub token_hash: &'a [u8],
    pub now: i64,
}

/// Validated envelope to store (ciphertext decoded).
pub struct IncomingEnvelope {
    pub record_type: String,
    pub id: String,
    pub kind: String,
    pub revision: i64,
    pub base_revision: i64,
    pub deleted: bool,
    /// Unix ms after which the record is deleted for good (clips).
    pub expires_at: Option<i64>,
    pub ciphertext: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub accounts: i64,
    pub devices: i64,
    pub records: i64,
    pub record_bytes: i64,
    pub blobs: i64,
    pub blob_bytes: i64,
}

pub trait Storage: Send + Sync + 'static {
    /// Random secret of this installation (for prelogin salts of unknown users).
    fn server_secret(&self) -> StorageResult<Vec<u8>>;

    fn account_count(&self) -> StorageResult<i64>;
    /// Creates the account (admin if it is the first one) and its first device, consuming the
    /// invite if given. Returns the account and device.
    fn create_account(&self, new: &NewAccount) -> StorageResult<(Account, Device)>;
    fn account_by_username(&self, username: &str) -> StorageResult<Option<Account>>;
    fn set_credentials(
        &self,
        account_id: &str,
        auth_hash: &str,
        wrapped_key: &str,
    ) -> StorageResult<()>;

    fn create_device(
        &self,
        account_id: &str,
        name: &str,
        token_hash: &[u8],
        now: i64,
    ) -> StorageResult<Device>;
    /// The device and account of a token; updates `last_seen_at` (at most once a minute).
    fn authenticate(&self, token_hash: &[u8], now: i64)
    -> StorageResult<Option<(Account, Device)>>;
    fn devices(&self, account_id: &str) -> StorageResult<Vec<Device>>;
    /// Returns whether the device existed.
    fn delete_device(&self, account_id: &str, device_id: &str) -> StorageResult<bool>;

    fn create_invite(
        &self,
        code_hash: &[u8],
        created_by: Option<&str>,
        now: i64,
        expires_at: i64,
    ) -> StorageResult<()>;

    /// Compare-and-swap writes in one transaction. Invalid envelopes arrive as `Err` with their
    /// rejection and are passed through. Returns one result per envelope and the account's seq.
    fn push(
        &self,
        account_id: &str,
        envelopes: Vec<Result<IncomingEnvelope, PushResult>>,
        now: i64,
    ) -> StorageResult<(Vec<PushResult>, i64)>;
    /// Records written after `after`, without those expired at `now`.
    fn pull(
        &self,
        account_id: &str,
        after: i64,
        limit: u32,
        now: i64,
    ) -> StorageResult<PullResponse>;
    /// Deletes every record whose `expires_at` has passed (all accounts); returns how many.
    fn sweep_expired(&self, now: i64) -> StorageResult<usize>;
    fn account_seq(&self, account_id: &str) -> StorageResult<i64>;

    fn add_blob(&self, account_id: &str, id: &str, size: i64, now: i64) -> StorageResult<()>;
    fn remove_blob(&self, account_id: &str, id: &str) -> StorageResult<()>;

    fn stats(&self) -> StorageResult<Stats>;
    /// Writes a consistent copy of the database to `target`.
    fn backup(&self, target: &std::path::Path) -> StorageResult<()>;
}

/// Converts a stored row into the wire format.
#[allow(clippy::too_many_arguments)]
pub fn envelope_from_row(
    record_type: String,
    id: String,
    kind: String,
    revision: i64,
    server_seq: i64,
    deleted: bool,
    expires_at: Option<i64>,
    ciphertext: &[u8],
) -> Envelope {
    use base64::Engine;
    Envelope {
        record_type,
        id,
        kind,
        revision,
        base_revision: None,
        server_seq: Some(server_seq),
        deleted,
        expires_at,
        ciphertext: base64::engine::general_purpose::STANDARD.encode(ciphertext),
    }
}
