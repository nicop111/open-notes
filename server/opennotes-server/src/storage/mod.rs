//! Persistent state of the server behind one interface (spec/SYNC.md, "Growing from small to
//! large"): SQLite now, PostgreSQL later. Calls are blocking; the API runs them on the blocking
//! thread pool.

mod sqlite;

pub use sqlite::SqliteStorage;

use opennotes_sync::protocol::{Envelope, PullResponse, PushResult, StaleResponse};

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
    /// Argon2id PHC string of the auth key (derived from the recovery passphrase).
    pub auth_hash: String,
    /// The wrapped keyring as JSON.
    pub keyring: String,
    pub key_version: u32,
    pub admin_device_id: Option<String>,
    /// May create invites (the first account of the server).
    pub server_admin: bool,
    pub seq: i64,
    pub created_at: i64,
    /// The administrator's Ed25519 public key (decision 0021).
    pub admin_key: Option<String>,
    /// When the group stopped using the server (decision 0021); the account then only answers
    /// `410` with `left_group` until it is swept.
    pub left_at: Option<i64>,
    /// The group state envelope (JSON) left behind.
    pub left_group: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub account_id: String,
    pub name: String,
    /// X25519 public key (Base64).
    pub public_key: String,
    pub created_at: i64,
    pub last_seen_at: i64,
}

/// A device's key box as JSON, and the key version it holds.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StoredKeyBox {
    pub key_box: String,
    pub key_version: u32,
}

pub struct NewAccount<'a> {
    pub username: &'a str,
    pub auth_hash: &'a str,
    pub keyring: &'a str,
    pub key_version: u32,
    /// SHA-256 of the normalized invite code, if one is needed.
    pub invite_hash: Option<&'a [u8]>,
    pub device: NewDevice<'a>,
    pub now: i64,
    pub admin_key: Option<&'a str>,
}

pub struct NewDevice<'a> {
    pub name: &'a str,
    pub public_key: &'a str,
    pub key_box: Option<StoredKeyBox>,
    pub token_hash: &'a [u8],
}

/// Validated envelope to store (ciphertext decoded).
pub struct IncomingEnvelope {
    pub record_type: String,
    pub id: String,
    pub kind: String,
    pub revision: i64,
    pub key_version: u32,
    pub base_revision: i64,
    pub deleted: bool,
    /// Unix ms after which the record is deleted for good (clips).
    pub expires_at: Option<i64>,
    pub ciphertext: Vec<u8>,
}

/// Which side created a pairing (spec/SYNC.md, "Pairing").
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingSide {
    SignedIn,
    New,
}

impl PairingSide {
    pub fn as_str(self) -> &'static str {
        match self {
            PairingSide::SignedIn => "device",
            PairingSide::New => "new",
        }
    }

    pub fn parse(value: &str) -> PairingSide {
        if value == "new" {
            PairingSide::New
        } else {
            PairingSide::SignedIn
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pairing {
    pub id: String,
    pub account_id: String,
    /// Who created it.
    pub created_by: Option<PairingSide>,
    /// SHA-256 of the new device's ticket, once it created or joined.
    pub ticket_hash: Option<Vec<u8>>,
    pub expires_at: i64,
    pub pake_device: Option<String>,
    pub pake_new: Option<String>,
    pub request: Option<String>,
    pub response: Option<String>,
    pub session_device_id: Option<String>,
    pub session_token: Option<String>,
}

/// A pairing field written once by one side.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PairingField {
    PakeDevice,
    PakeNew,
    Request,
}

/// What [`Storage::sweep_expired`] deleted.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Swept {
    pub records: usize,
    /// `(account id, blob id)` of blobs whose files must be deleted.
    pub blobs: Vec<(String, String)>,
}

/// Bytes and counts of an account's records and blobs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct StorageResponseParts {
    pub bytes: opennotes_sync::protocol::StorageParts,
    pub count: opennotes_sync::protocol::StorageParts,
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

/// How long an account that left the server answers `410` (decision 0021).
pub const LEFT_ACCOUNT_DAYS: i64 = 90;

pub trait Storage: Send + Sync + 'static {
    /// Random secret of this installation (for prelogin salts of unknown users).
    fn server_secret(&self) -> StorageResult<Vec<u8>>;

    fn account_count(&self) -> StorageResult<i64>;
    /// Creates the account (server admin if it is the first one) and its first device, which
    /// becomes the admin device, consuming the invite if given.
    fn create_account(&self, new: &NewAccount) -> StorageResult<(Account, Device)>;
    fn account_by_username(&self, username: &str) -> StorageResult<Option<Account>>;
    fn account(&self, account_id: &str) -> StorageResult<Option<Account>>;
    /// All accounts, by username (the `accounts` command).
    fn accounts(&self) -> StorageResult<Vec<Account>>;
    /// Deletes the account with its devices, records, blob entries and pairings (the
    /// `delete-account` command); its blob files are the caller's. `false` if it doesn't exist.
    fn delete_account(&self, account_id: &str) -> StorageResult<bool>;
    /// Sets the administrator's public key (decision 0021).
    fn set_admin_key(&self, account_id: &str, admin_key: &str) -> StorageResult<()>;
    /// The group stops using the server (decision 0021): deletes records, blobs, pairings and
    /// key boxes, keeps the account, its devices and `group` (an envelope as JSON) until
    /// [`Storage::sweep_expired`] removes the account after [`LEFT_ACCOUNT_DAYS`]. Returns the
    /// ids of the blobs whose files must be deleted.
    fn leave(&self, account_id: &str, group: &str, now: i64) -> StorageResult<Vec<String>>;

    /// Adds a device; it becomes the admin device if the account has none.
    fn create_device(
        &self,
        account_id: &str,
        device: &NewDevice,
        now: i64,
    ) -> StorageResult<Device>;
    /// The device and account of a token; updates `last_seen_at` (at most once a minute).
    fn authenticate(&self, token_hash: &[u8], now: i64)
    -> StorageResult<Option<(Account, Device)>>;
    fn devices(&self, account_id: &str) -> StorageResult<Vec<Device>>;
    /// Returns whether the device existed. Removing the admin device leaves the account without
    /// one.
    fn delete_device(&self, account_id: &str, device_id: &str) -> StorageResult<bool>;
    /// Returns whether the device belongs to the account.
    fn set_admin_device(&self, account_id: &str, device_id: &str) -> StorageResult<bool>;
    fn key_box(&self, device_id: &str) -> StorageResult<Option<StoredKeyBox>>;
    fn set_key_box(&self, device_id: &str, key_box: &StoredKeyBox) -> StorageResult<()>;
    /// New passphrase and key version: stores the keyring and auth hash, gives every device in
    /// `boxes` its new box and removes all other devices of the account.
    fn rotate(
        &self,
        account_id: &str,
        auth_hash: &str,
        keyring: &str,
        key_version: u32,
        boxes: &[(String, String)],
    ) -> StorageResult<()>;
    /// Same key version, new boxes. Returns `false` (and changes nothing) unless `boxes` has one
    /// for every device of the account.
    fn replace_key_boxes(
        &self,
        account_id: &str,
        key_version: u32,
        boxes: &[(String, String)],
    ) -> StorageResult<bool>;

    fn create_invite(
        &self,
        code_hash: &[u8],
        created_by: Option<&str>,
        now: i64,
        expires_at: i64,
    ) -> StorageResult<()>;

    /// Compare-and-swap writes in one transaction. Invalid envelopes arrive as `Err` with their
    /// rejection and are passed through; envelopes of an older key version are rejected with
    /// `stale_key`. With a `limit` (bytes), envelopes that would make the account's usage grow
    /// beyond it are rejected with `quota_exceeded`. Returns one result per envelope and the
    /// account's seq.
    fn push(
        &self,
        account_id: &str,
        envelopes: Vec<Result<IncomingEnvelope, PushResult>>,
        now: i64,
        limit: Option<u64>,
    ) -> StorageResult<(Vec<PushResult>, i64)>;
    /// Records written after `after`, without those expired at `now`.
    fn pull(
        &self,
        account_id: &str,
        after: i64,
        limit: u32,
        now: i64,
    ) -> StorageResult<PullResponse>;
    /// Envelopes and blob ids still encrypted with a key older than `key_version`.
    fn stale(&self, account_id: &str, key_version: u32, limit: u32)
    -> StorageResult<StaleResponse>;
    /// Deletes every record whose `expires_at` has passed and expired pairings (all accounts),
    /// and forgets the blobs with the ids of those records (file clips); the caller deletes their
    /// files.
    fn sweep_expired(&self, now: i64) -> StorageResult<Swept>;
    fn account_seq(&self, account_id: &str) -> StorageResult<i64>;

    /// Records a stored blob (replacing an earlier one with the same id).
    fn add_blob(
        &self,
        account_id: &str,
        id: &str,
        size: i64,
        key_version: u32,
        now: i64,
    ) -> StorageResult<()>;
    fn remove_blob(&self, account_id: &str, id: &str) -> StorageResult<()>;

    /// What the account stores (spec/SYNC.md, "Storage and quotas").
    fn usage(&self, account_id: &str) -> StorageResult<StorageResponseParts>;
    /// The account's own limit: `None` = the server default, `Some(None)` = no limit.
    fn quota(&self, account_id: &str) -> StorageResult<Option<Option<u64>>>;
    /// Sets the limit of the account with this username (`None` = the server default,
    /// `Some(None)` = no limit); false if there is no such account.
    fn set_quota(&self, username: &str, quota: Option<Option<u64>>) -> StorageResult<bool>;

    /// Opens a pairing (replacing any other of the account) and returns it.
    fn create_pairing(
        &self,
        account_id: &str,
        created_by: PairingSide,
        ticket_hash: Option<&[u8]>,
        now: i64,
        expires_at: i64,
    ) -> StorageResult<Pairing>;
    /// The account's open pairing created by `created_by`.
    fn open_pairing(
        &self,
        account_id: &str,
        created_by: PairingSide,
        now: i64,
    ) -> StorageResult<Option<Pairing>>;
    fn pairing(&self, id: &str, now: i64) -> StorageResult<Option<Pairing>>;
    /// Sets the ticket of the new side if none is set yet; returns whether it did.
    fn join_pairing(&self, id: &str, ticket_hash: &[u8]) -> StorageResult<bool>;
    /// Writes a field once; returns `false` if it was already set or the pairing is gone.
    fn set_pairing_field(&self, id: &str, field: PairingField, value: &str) -> StorageResult<bool>;
    /// Creates the new device and stores its session and the response, in one transaction.
    fn approve_pairing(
        &self,
        pairing: &Pairing,
        device: &NewDevice,
        session_token: &str,
        response: &str,
        now: i64,
    ) -> StorageResult<Device>;
    fn delete_pairing(&self, id: &str) -> StorageResult<()>;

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
    key_version: u32,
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
        key_version,
        base_revision: None,
        server_seq: Some(server_seq),
        deleted,
        expires_at,
        ciphertext: base64::engine::general_purpose::STANDARD.encode(ciphertext),
    }
}
