//! Sync for Kotlin/Swift clients (spec/SYNC.md, decision 0009): the client implements
//! [`SyncStore`] on its own database; the engine of `opennotes-sync-client` (network, crypto,
//! merging, WebSocket) runs in Rust. All functions block – call them off the main thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use opennotes_core::records as r;
use opennotes_sync::names::record_type;
use opennotes_sync::storage as s;
use opennotes_sync_client as client;
use zeroize::Zeroizing;

use crate::clips::{Clip, Settings};
use crate::document::NoteDocument;
use crate::records::{Attachment, Folder, Note, SmartFolder};
use crate::{CoreError, core};

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum SyncError {
    #[error("cannot reach the server: {details}")]
    Network { details: String },
    #[error("this device was logged out")]
    Unauthorized,
    #[error("wrong username or passphrase")]
    WrongCredentials,
    /// Only the admin device may do this, or the admin device can't be removed or leave.
    #[error("{details}")]
    AdminDevice { details: String },
    /// This device was removed from the account; its sync data was deleted, notes stay.
    #[error("this device was removed from the sync account")]
    Removed,
    /// Pairing: the codes didn't match.
    #[error("the code did not match")]
    WrongCode,
    /// Pairing: cancelled by the other device, expired, or not found.
    #[error("the code was cancelled or has expired")]
    PairingGone,
    #[error("cancelled")]
    Cancelled,
    #[error("{details}")]
    Server {
        status: u16,
        code: String,
        details: String,
    },
    #[error("sync is not set up on this device")]
    NotConfigured,
    #[error("{details}")]
    Local { details: String },
    /// The group stopped using the server (decision 0021).
    #[error("the group stopped using the server")]
    GroupLeft,
}

impl From<client::SyncError> for SyncError {
    fn from(e: client::SyncError) -> Self {
        match e {
            client::SyncError::Network(details) | client::SyncError::Lan(details) => {
                SyncError::Network { details }
            }
            client::SyncError::Unauthorized => SyncError::Unauthorized,
            client::SyncError::WrongCredentials => SyncError::WrongCredentials,
            e @ client::SyncError::AdminDevice(_) => SyncError::AdminDevice {
                details: e.to_string(),
            },
            client::SyncError::Removed => SyncError::Removed,
            client::SyncError::WrongCode => SyncError::WrongCode,
            client::SyncError::PairingGone => SyncError::PairingGone,
            client::SyncError::Cancelled => SyncError::Cancelled,
            client::SyncError::Server {
                status,
                code,
                message,
            } => SyncError::Server {
                status,
                details: if message.is_empty() {
                    code.clone()
                } else {
                    message
                },
                code,
            },
            client::SyncError::NotConfigured => SyncError::NotConfigured,
            client::SyncError::GroupLeft(_) => SyncError::GroupLeft,
            client::SyncError::Core(e) => SyncError::Local {
                details: e.to_string(),
            },
        }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for SyncError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        SyncError::Local { details: e.reason }
    }
}

type SyncResult<T> = std::result::Result<T, SyncError>;

/// A record as the client stores it.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SyncRecord {
    Folder { folder: Folder },
    Note { note: Note },
    Attachment { attachment: Attachment },
    SmartFolder { folder: SmartFolder },
    Clip { clip: Clip },
    Settings { settings: Settings },
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LocalSyncRecord {
    pub record: SyncRecord,
    pub revision: i64,
    pub synced_revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncAccount {
    pub server_url: String,
    pub username: String,
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    /// Keyring and device key; opaque, store the bytes as they are (encrypted database).
    pub secrets: Vec<u8>,
    pub last_seq: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct RecordState {
    pub server_revision: i64,
    /// Opaque to the client: store and return it as is.
    pub base: Option<String>,
    pub blob_uploaded: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct DirtyRecord {
    pub record_type: String,
    pub id: String,
}

/// The client's storage, as specified by `opennotes_sync::storage::SyncStorage` (see there for
/// the exact rules, e.g. `write_record` only writes if the local revision is still
/// `expected_revision`). Record types: `folder`, `note`, `attachment`, `smartFolder`, `clip`,
/// `settings` (the settings record's id is always `settings`). Expired clips are purged by the
/// client on its own; the engine never pushes or applies them.
#[uniffi::export(with_foreign)]
pub trait SyncStore: Send + Sync {
    fn account(&self) -> Result<Option<SyncAccount>, CoreError>;
    fn save_account(&self, account: SyncAccount) -> Result<(), CoreError>;
    fn delete_account(&self) -> Result<(), CoreError>;
    fn set_last_seq(&self, seq: i64) -> Result<(), CoreError>;
    fn reset_sync_state(&self) -> Result<(), CoreError>;
    fn dirty_records(&self, limit: u32) -> Result<Vec<DirtyRecord>, CoreError>;
    fn dirty_count(&self) -> Result<u32, CoreError>;
    fn record(&self, record_type: String, id: String)
    -> Result<Option<LocalSyncRecord>, CoreError>;
    fn write_record(
        &self,
        record: SyncRecord,
        expected_revision: Option<i64>,
        clean: bool,
    ) -> Result<bool, CoreError>;
    fn mark_synced(&self, record_type: String, id: String, revision: i64) -> Result<(), CoreError>;
    fn record_state(
        &self,
        record_type: String,
        id: String,
    ) -> Result<Option<RecordState>, CoreError>;
    fn set_record_state(
        &self,
        record_type: String,
        id: String,
        state: RecordState,
    ) -> Result<(), CoreError>;
    fn attachment_bytes(&self, id: String) -> Result<Option<Vec<u8>>, CoreError>;
    fn has_attachment_bytes(&self, id: String) -> Result<bool, CoreError>;
    fn put_attachment_bytes(&self, id: String, bytes: Vec<u8>) -> Result<(), CoreError>;
    fn living_attachments(&self) -> Result<Vec<String>, CoreError>;
    /// Ids of living clips with a file (their bytes are stored like attachments', by clip id).
    fn living_file_clips(&self) -> Result<Vec<String>, CoreError>;
    fn keep_unreadable(
        &self,
        record_type: String,
        id: String,
        envelope_json: String,
    ) -> Result<(), CoreError>;
    fn unreadable(&self) -> Result<Vec<String>, CoreError>;
    fn remove_unreadable(&self, record_type: String, id: String) -> Result<(), CoreError>;

    // LAN sync (decision 0021, spec/SYNC.md "The host side" / "The client side"). Peers are
    // public keys (Base64).

    /// The local change counter: the highest `localSeq` stamped on a record write.
    fn local_seq(&self) -> Result<i64, CoreError>;
    /// Records with `localSeq > after`, ordered by it, at most `limit`.
    fn changed_since(&self, after: i64, limit: u32) -> Result<Vec<ChangedSince>, CoreError>;
    fn peer_last_seq(&self, peer: String) -> Result<i64, CoreError>;
    fn set_peer_last_seq(&self, peer: String, seq: i64) -> Result<(), CoreError>;
    fn peer_record_state(
        &self,
        peer: String,
        record_type: String,
        id: String,
    ) -> Result<Option<PeerRecordState>, CoreError>;
    fn set_peer_record_state(
        &self,
        peer: String,
        record_type: String,
        id: String,
        state: PeerRecordState,
    ) -> Result<(), CoreError>;
    /// Records whose `revision` is above the peer's `syncedLocalRevision` (missing = 0), in the
    /// order of `dirty_records`.
    fn peer_dirty_records(&self, peer: String, limit: u32) -> Result<Vec<DirtyRecord>, CoreError>;
    fn reset_peer(&self, peer: String) -> Result<(), CoreError>;
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChangedSince {
    pub record_type: String,
    pub id: String,
    pub local_seq: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, uniffi::Record)]
pub struct PeerRecordState {
    pub host_revision: i64,
    pub base: Option<String>,
    pub synced_local_revision: i64,
    pub blob_sent: bool,
}

fn to_json(record: SyncRecord) -> core::Result<(&'static str, String)> {
    let (kind, json) = match record {
        SyncRecord::Folder { folder } => (
            record_type::FOLDER,
            serde_json::to_string(&r::Folder::from(folder)),
        ),
        SyncRecord::Note { note } => {
            let note: r::Note = note.try_into().map_err(core::Error::from)?;
            (record_type::NOTE, serde_json::to_string(&note))
        }
        SyncRecord::Attachment { attachment } => (
            record_type::ATTACHMENT,
            serde_json::to_string(&r::Attachment::from(attachment)),
        ),
        SyncRecord::SmartFolder { folder } => (
            record_type::SMART_FOLDER,
            serde_json::to_string(&r::SmartFolder::from(folder)),
        ),
        SyncRecord::Clip { clip } => (
            record_type::CLIP,
            serde_json::to_string(&r::Clip::from(clip)),
        ),
        SyncRecord::Settings { settings } => (
            record_type::SETTINGS,
            serde_json::to_string(&r::Settings::from(settings)),
        ),
    };
    Ok((kind, json?))
}

fn from_json(record_type_name: &str, json: &str) -> core::Result<SyncRecord> {
    Ok(match record_type_name {
        record_type::FOLDER => SyncRecord::Folder {
            folder: serde_json::from_str::<r::Folder>(json)?.into(),
        },
        record_type::NOTE => SyncRecord::Note {
            note: serde_json::from_str::<r::Note>(json)?.into(),
        },
        record_type::ATTACHMENT => SyncRecord::Attachment {
            attachment: serde_json::from_str::<r::Attachment>(json)?.into(),
        },
        record_type::SMART_FOLDER => SyncRecord::SmartFolder {
            folder: serde_json::from_str::<r::SmartFolder>(json)?.into(),
        },
        record_type::CLIP => SyncRecord::Clip {
            clip: serde_json::from_str::<r::Clip>(json)?.into(),
        },
        record_type::SETTINGS => SyncRecord::Settings {
            settings: serde_json::from_str::<r::Settings>(json)?.into(),
        },
        other => return Err(core::Error::Unsupported(format!("record type '{other}'"))),
    })
}

/// The foreign store as the engine's storage.
#[derive(Clone)]
pub(crate) struct Adapter(pub(crate) Arc<dyn SyncStore>);

fn err(e: CoreError) -> core::Error {
    e.into()
}

impl s::SyncStorage for Adapter {
    fn account(&self) -> core::Result<Option<s::SyncAccount>> {
        Ok(self.0.account().map_err(err)?.map(|a| s::SyncAccount {
            server_url: a.server_url,
            username: a.username,
            account_id: a.account_id,
            device_id: a.device_id,
            token: a.token,
            secrets: Zeroizing::new(a.secrets),
            last_seq: a.last_seq,
        }))
    }

    fn save_account(&mut self, a: &s::SyncAccount) -> core::Result<()> {
        self.0
            .save_account(SyncAccount {
                server_url: a.server_url.clone(),
                username: a.username.clone(),
                account_id: a.account_id.clone(),
                device_id: a.device_id.clone(),
                token: a.token.clone(),
                secrets: a.secrets.to_vec(),
                last_seq: a.last_seq,
            })
            .map_err(err)
    }

    fn delete_account(&mut self) -> core::Result<()> {
        self.0.delete_account().map_err(err)
    }

    fn set_last_seq(&mut self, seq: i64) -> core::Result<()> {
        self.0.set_last_seq(seq).map_err(err)
    }

    fn reset_sync_state(&mut self) -> core::Result<()> {
        self.0.reset_sync_state().map_err(err)
    }

    fn dirty_records(&self, limit: u32) -> core::Result<Vec<s::DirtyRecord>> {
        Ok(self
            .0
            .dirty_records(limit)
            .map_err(err)?
            .into_iter()
            .map(|d| s::DirtyRecord {
                record_type: d.record_type,
                id: d.id,
            })
            .collect())
    }

    fn dirty_count(&self) -> core::Result<u32> {
        self.0.dirty_count().map_err(err)
    }

    fn record(&self, record_type_name: &str, id: &str) -> core::Result<Option<s::LocalRecord>> {
        let Some(local) = self
            .0
            .record(record_type_name.into(), id.into())
            .map_err(err)?
        else {
            return Ok(None);
        };
        let (_, json) = to_json(local.record)?;
        Ok(Some(s::LocalRecord {
            json,
            revision: local.revision,
            synced_revision: local.synced_revision,
        }))
    }

    fn write_record(
        &mut self,
        record_type_name: &str,
        json: &str,
        expected_revision: Option<i64>,
        clean: bool,
    ) -> core::Result<bool> {
        let record = from_json(record_type_name, json)?;
        self.0
            .write_record(record, expected_revision, clean)
            .map_err(err)
    }

    fn mark_synced(&mut self, record_type_name: &str, id: &str, revision: i64) -> core::Result<()> {
        self.0
            .mark_synced(record_type_name.into(), id.into(), revision)
            .map_err(err)
    }

    fn record_state(
        &self,
        record_type_name: &str,
        id: &str,
    ) -> core::Result<Option<s::RecordState>> {
        Ok(self
            .0
            .record_state(record_type_name.into(), id.into())
            .map_err(err)?
            .map(|st| s::RecordState {
                server_revision: st.server_revision,
                base: st.base,
                blob_uploaded: st.blob_uploaded,
            }))
    }

    fn set_record_state(
        &mut self,
        record_type_name: &str,
        id: &str,
        state: &s::RecordState,
    ) -> core::Result<()> {
        self.0
            .set_record_state(
                record_type_name.into(),
                id.into(),
                RecordState {
                    server_revision: state.server_revision,
                    base: state.base.clone(),
                    blob_uploaded: state.blob_uploaded,
                },
            )
            .map_err(err)
    }

    fn attachment_bytes(&self, id: &str) -> core::Result<Option<Vec<u8>>> {
        self.0.attachment_bytes(id.into()).map_err(err)
    }

    fn has_attachment_bytes(&self, id: &str) -> core::Result<bool> {
        self.0.has_attachment_bytes(id.into()).map_err(err)
    }

    fn put_attachment_bytes(&mut self, id: &str, bytes: &[u8]) -> core::Result<()> {
        self.0
            .put_attachment_bytes(id.into(), bytes.to_vec())
            .map_err(err)
    }

    fn living_attachments(&self) -> core::Result<Vec<String>> {
        self.0.living_attachments().map_err(err)
    }

    fn living_file_clips(&self) -> core::Result<Vec<String>> {
        self.0.living_file_clips().map_err(err)
    }

    fn keep_unreadable(
        &mut self,
        record_type_name: &str,
        id: &str,
        envelope_json: &str,
    ) -> core::Result<()> {
        self.0
            .keep_unreadable(record_type_name.into(), id.into(), envelope_json.into())
            .map_err(err)
    }

    fn unreadable(&self) -> core::Result<Vec<String>> {
        self.0.unreadable().map_err(err)
    }

    fn remove_unreadable(&mut self, record_type_name: &str, id: &str) -> core::Result<()> {
        self.0
            .remove_unreadable(record_type_name.into(), id.into())
            .map_err(err)
    }

    fn local_seq(&self) -> core::Result<i64> {
        self.0.local_seq().map_err(err)
    }

    fn changed_since(&self, after: i64, limit: u32) -> core::Result<Vec<s::ChangedRecord>> {
        Ok(self
            .0
            .changed_since(after, limit)
            .map_err(err)?
            .into_iter()
            .map(|c| s::ChangedRecord {
                record_type: c.record_type,
                id: c.id,
                local_seq: c.local_seq,
            })
            .collect())
    }

    fn peer_last_seq(&self, peer: &str) -> core::Result<i64> {
        self.0.peer_last_seq(peer.into()).map_err(err)
    }

    fn set_peer_last_seq(&mut self, peer: &str, seq: i64) -> core::Result<()> {
        self.0.set_peer_last_seq(peer.into(), seq).map_err(err)
    }

    fn peer_record_state(
        &self,
        peer: &str,
        record_type_name: &str,
        id: &str,
    ) -> core::Result<Option<s::PeerRecordState>> {
        Ok(self
            .0
            .peer_record_state(peer.into(), record_type_name.into(), id.into())
            .map_err(err)?
            .map(|p| s::PeerRecordState {
                host_revision: p.host_revision,
                base: p.base,
                synced_local_revision: p.synced_local_revision,
                blob_sent: p.blob_sent,
            }))
    }

    fn set_peer_record_state(
        &mut self,
        peer: &str,
        record_type_name: &str,
        id: &str,
        state: &s::PeerRecordState,
    ) -> core::Result<()> {
        self.0
            .set_peer_record_state(
                peer.into(),
                record_type_name.into(),
                id.into(),
                PeerRecordState {
                    host_revision: state.host_revision,
                    base: state.base.clone(),
                    synced_local_revision: state.synced_local_revision,
                    blob_sent: state.blob_sent,
                },
            )
            .map_err(err)
    }

    fn peer_dirty_records(&self, peer: &str, limit: u32) -> core::Result<Vec<s::DirtyRecord>> {
        Ok(self
            .0
            .peer_dirty_records(peer.into(), limit)
            .map_err(err)?
            .into_iter()
            .map(|d| s::DirtyRecord {
                record_type: d.record_type,
                id: d.id,
            })
            .collect())
    }

    fn reset_peer(&mut self, peer: &str) -> core::Result<()> {
        self.0.reset_peer(peer.into()).map_err(err)
    }
}

/// Who this device is logged in as.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncAccountInfo {
    /// Empty for a local group (decision 0021).
    pub server_url: String,
    pub username: String,
    pub device_id: String,
    /// A local group: no server, devices sync on the same network.
    pub local: bool,
}

impl From<s::SyncAccount> for SyncAccountInfo {
    fn from(a: s::SyncAccount) -> Self {
        SyncAccountInfo {
            local: a.server_url.is_empty(),
            server_url: a.server_url,
            username: a.username,
            device_id: a.device_id,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ChangedRecord {
    pub record_type: String,
    pub id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncReport {
    pub pulled: u32,
    pub pushed: u32,
    pub conflicts: u32,
    pub blobs_uploaded: u32,
    pub blobs_downloaded: u32,
    pub changed: Vec<ChangedRecord>,
    pub problems: Vec<String>,
    /// The cloud storage is full; some changes stayed on this device.
    pub storage_full: bool,
    /// The group stopped using the server: this device is in a local group now.
    pub left_server: bool,
    /// Changes from nearby devices wait before going to the server: sync again after this
    /// many milliseconds.
    pub retry_in_ms: Option<i64>,
}

impl From<client::SyncReport> for SyncReport {
    fn from(r: client::SyncReport) -> Self {
        SyncReport {
            pulled: r.pulled as u32,
            pushed: r.pushed as u32,
            conflicts: r.conflicts as u32,
            blobs_uploaded: r.blobs_uploaded as u32,
            blobs_downloaded: r.blobs_downloaded as u32,
            changed: r
                .changed
                .into_iter()
                .map(|(record_type, id)| ChangedRecord { record_type, id })
                .collect(),
            problems: r.problems,
            storage_full: r.storage_full,
            left_server: r.left_server,
            retry_in_ms: r.retry_in_ms,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncDevice {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    /// This device.
    pub current: bool,
    /// The account's admin device.
    pub admin: bool,
    /// X25519 public key (Base64): who may connect over the LAN (decision 0021).
    pub public_key: String,
}

/// `notes.example.org` → `https://notes.example.org`.
#[uniffi::export]
pub fn normalize_server_url(input: String) -> String {
    client::normalize_server_url(&input)
}

/// A new account: who this device is and the recovery passphrase to show once.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncRegistration {
    pub account: SyncAccountInfo,
    /// The 12 words.
    pub passphrase: Vec<String>,
}

fn words(passphrase: &opennotes_sync::keys::Passphrase) -> Vec<String> {
    passphrase.words().into_iter().map(str::to_owned).collect()
}

/// Creates an account with a new recovery passphrase and starts syncing this device with it (it
/// becomes the admin device).
#[uniffi::export]
pub fn sync_register(
    store: Arc<dyn SyncStore>,
    server_url: String,
    username: String,
    invite_code: Option<String>,
    device_name: String,
) -> SyncResult<SyncRegistration> {
    let mut adapter = Adapter(store);
    let (account, passphrase) = client::account::register(
        &mut adapter,
        &client::normalize_server_url(&server_url),
        &username,
        invite_code.as_deref(),
        &device_name,
    )?;
    Ok(SyncRegistration {
        account: account.into(),
        passphrase: words(&passphrase),
    })
}

/// Logs this device in with the recovery passphrase and starts syncing; with `claim_admin` it
/// also becomes the administrator device.
#[uniffi::export]
pub fn sync_login(
    store: Arc<dyn SyncStore>,
    server_url: String,
    username: String,
    passphrase: String,
    device_name: String,
    claim_admin: bool,
) -> SyncResult<SyncAccountInfo> {
    let passphrase = Zeroizing::new(passphrase);
    let mut adapter = Adapter(store);
    Ok(client::account::login(
        &mut adapter,
        &client::normalize_server_url(&server_url),
        &username,
        &passphrase,
        &device_name,
        claim_admin,
    )?
    .into())
}

/// `None` if `text` is a valid passphrase, otherwise why not (wrong count, unknown word, typo).
#[uniffi::export]
pub fn check_passphrase(text: String) -> Option<String> {
    let text = Zeroizing::new(text);
    opennotes_sync::keys::Passphrase::parse(&text)
        .err()
        .map(|e| match e {
            core::Error::InvalidData(message) => message,
            other => other.to_string(),
        })
}

/// Stops syncing (local notes stay).
#[uniffi::export]
pub fn sync_logout(store: Arc<dyn SyncStore>) -> SyncResult<()> {
    Ok(client::account::logout(&mut Adapter(store))?)
}

/// One pass: pull + merge, push, blobs (images only; other files via [`sync_download_file`]).
#[uniffi::export]
pub fn sync_once(store: Arc<dyn SyncStore>) -> SyncResult<SyncReport> {
    Ok(client::sync_once(&mut Adapter(store))?.into())
}

/// Downloads the bytes of one attachment (`record_type` = `attachment`) or file clip (`clip`)
/// on demand (decision 0018). `false`: the server does not have them (yet).
#[uniffi::export]
pub fn sync_download_file(
    store: Arc<dyn SyncStore>,
    record_type: String,
    id: String,
) -> SyncResult<bool> {
    Ok(client::download_blob(
        &mut Adapter(store),
        &record_type,
        &id,
    )?)
}

/// Downloads every file that is not on this device yet (before a backup export). Returns how
/// many.
#[uniffi::export]
pub fn sync_download_all_files(store: Arc<dyn SyncStore>) -> SyncResult<u32> {
    Ok(client::download_all_blobs(&mut Adapter(store))? as u32)
}

/// What the account stores on the server (spec/SYNC.md, "Storage and quotas"): bytes of
/// records (text) and blobs (images and files), and the limit (`None` = no limit).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SyncStorageUsage {
    pub text_bytes: u64,
    pub file_bytes: u64,
    pub records: u64,
    /// How many of `records` are notes (not tombstones); `None` from older servers.
    pub notes: Option<u64>,
    pub files: u64,
    pub limit: Option<u64>,
}

#[uniffi::export]
pub fn sync_storage_usage(store: Arc<dyn SyncStore>) -> SyncResult<SyncStorageUsage> {
    let usage = client::account::storage_usage(&Adapter(store))?;
    Ok(SyncStorageUsage {
        text_bytes: usage.used.records,
        file_bytes: usage.used.blobs,
        records: usage.count.records,
        notes: usage.count.notes,
        files: usage.count.blobs,
        limit: usage.limit,
    })
}

#[uniffi::export]
pub fn sync_devices(store: Arc<dyn SyncStore>) -> SyncResult<Vec<SyncDevice>> {
    Ok(client::account::devices(&Adapter(store))?
        .into_iter()
        .map(|d| SyncDevice {
            id: d.id,
            name: d.name,
            created_at: d.created_at,
            last_seen_at: d.last_seen_at,
            current: d.current,
            admin: d.admin,
            public_key: d.public_key,
        })
        .collect())
}

/// Logs another device out of the account.
#[uniffi::export]
pub fn sync_remove_device(store: Arc<dyn SyncStore>, device_id: String) -> SyncResult<()> {
    Ok(client::account::remove_device(&Adapter(store), &device_id)?)
}

/// Hands the admin role to another device (admin device only).
#[uniffi::export]
pub fn sync_set_admin_device(store: Arc<dyn SyncStore>, device_id: String) -> SyncResult<()> {
    Ok(client::account::set_admin_device(
        &Adapter(store),
        &device_id,
    )?)
}

/// Makes this device the admin device with the recovery passphrase.
#[uniffi::export]
pub fn sync_take_over_admin(store: Arc<dyn SyncStore>, passphrase: String) -> SyncResult<()> {
    let passphrase = Zeroizing::new(passphrase);
    Ok(client::account::take_over_admin(
        &Adapter(store),
        &passphrase,
    )?)
}

/// "Regenerate secret" (admin device only): a new passphrase and account key; the devices in
/// `remove` are logged out. Returns the new passphrase to show once.
#[uniffi::export]
pub fn sync_regenerate(store: Arc<dyn SyncStore>, remove: Vec<String>) -> SyncResult<Vec<String>> {
    let passphrase = client::account::regenerate(&mut Adapter(store), &remove)?;
    Ok(words(&passphrase))
}

/// What a device shows while it waits for the other one to scan or type its code.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairingCode {
    /// `XXXX-XXXX`.
    pub code: String,
    pub qr_payload: String,
    /// Unix ms; show a countdown.
    pub expires_at: i64,
}

impl From<&client::pairing::Shown> for PairingCode {
    fn from(s: &client::pairing::Shown) -> Self {
        PairingCode {
            code: s.code.clone(),
            qr_payload: s.qr_payload.clone(),
            expires_at: s.expires_at,
        }
    }
}

/// A scanned pairing QR code.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairingInvite {
    pub server_url: String,
    pub username: String,
    pub code: String,
}

/// `None` if `payload` is not an Open Notes pairing QR code.
#[uniffi::export]
pub fn parse_pairing_qr(payload: String) -> Option<PairingInvite> {
    opennotes_sync::pairing::PairingInvite::parse(&payload).map(|i| PairingInvite {
        server_url: i.server_url,
        username: i.username,
        code: i.code,
    })
}

/// `None` unless `input` is 8 valid code characters (case and separators don't matter).
#[uniffi::export]
pub fn normalize_pairing_code(input: String) -> Option<String> {
    opennotes_sync::pairing::normalize_code(&input)
}

/// A QR code's modules, row by row (`true` = dark).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct QrMatrix {
    pub width: u32,
    pub modules: Vec<bool>,
}

#[uniffi::export]
pub fn qr_matrix(text: String) -> crate::Result<QrMatrix> {
    let (width, modules) = opennotes_sync::pairing::qr_matrix(&text)?;
    Ok(QrMatrix {
        width: width as u32,
        modules,
    })
}

/// The new device a signed-in device is asked to approve.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PendingDevice {
    pub name: String,
}

/// The signed-in side of a pairing. Blocking calls: run them off the main thread; `cancel` may
/// be called from any thread.
#[derive(uniffi::Object)]
pub struct PairingHost {
    host: std::sync::Mutex<Option<client::pairing::Host>>,
    shown: Option<PairingCode>,
    cancel: client::pairing::Cancel,
}

#[uniffi::export]
impl PairingHost {
    /// Opens a pairing; show [`PairingHost::code`].
    #[uniffi::constructor]
    pub fn offer(store: Arc<dyn SyncStore>) -> SyncResult<Arc<Self>> {
        Ok(Self::new(client::pairing::Host::offer(&Adapter(store))?))
    }

    /// Joins the pairing a new device opened, with the code it shows.
    #[uniffi::constructor]
    pub fn accept(store: Arc<dyn SyncStore>, code: String) -> SyncResult<Arc<Self>> {
        Ok(Self::new(client::pairing::Host::accept(
            &Adapter(store),
            &code,
        )?))
    }

    pub fn code(&self) -> Option<PairingCode> {
        self.shown.clone()
    }

    /// Blocks until the new device sent its request ([`SyncError::WrongCode`] if the codes
    /// differ).
    pub fn wait_for_device(&self) -> SyncResult<PendingDevice> {
        let mut guard = self.host.lock().unwrap_or_else(|p| p.into_inner());
        let host = guard.as_mut().ok_or(SyncError::PairingGone)?;
        let pending = host.wait_for_device(&self.cancel)?;
        Ok(PendingDevice { name: pending.name })
    }

    /// Lets the device in.
    pub fn approve(&self, store: Arc<dyn SyncStore>) -> SyncResult<()> {
        let host = self
            .host
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .ok_or(SyncError::PairingGone)?;
        Ok(host.approve(&Adapter(store))?)
    }

    /// Ends the pairing (also when the user said no); stops a waiting call.
    pub fn cancel(&self) {
        self.cancel.cancel();
        if let Ok(mut guard) = self.host.try_lock()
            && let Some(host) = guard.take()
        {
            host.cancel();
        }
    }
}

impl PairingHost {
    fn new(host: client::pairing::Host) -> Arc<Self> {
        Arc::new(PairingHost {
            shown: host.shown().map(PairingCode::from),
            host: std::sync::Mutex::new(Some(host)),
            cancel: client::pairing::Cancel::default(),
        })
    }
}

/// The new device's side of a pairing.
#[derive(uniffi::Object)]
pub struct PairingGuest {
    guest: std::sync::Mutex<Option<client::pairing::Guest>>,
    shown: Option<PairingCode>,
    cancel: client::pairing::Cancel,
}

#[uniffi::export]
impl PairingGuest {
    /// Opens a pairing for the account; show [`PairingGuest::code`] so a signed-in device can
    /// type or scan it.
    #[uniffi::constructor]
    pub fn offer(server_url: String, username: String) -> SyncResult<Arc<Self>> {
        Ok(Self::new(client::pairing::Guest::offer(
            &client::normalize_server_url(&server_url),
            &username,
        )?))
    }

    /// Joins the pairing a signed-in device opened, with the code it shows.
    #[uniffi::constructor]
    pub fn join(server_url: String, username: String, code: String) -> SyncResult<Arc<Self>> {
        Ok(Self::new(client::pairing::Guest::join(
            &client::normalize_server_url(&server_url),
            &username,
            &code,
        )?))
    }

    pub fn code(&self) -> Option<PairingCode> {
        self.shown.clone()
    }

    /// Blocks until the signed-in device approved, then starts syncing.
    pub fn complete(
        &self,
        store: Arc<dyn SyncStore>,
        device_name: String,
    ) -> SyncResult<SyncAccountInfo> {
        let guest = self
            .guest
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .ok_or(SyncError::PairingGone)?;
        Ok(guest
            .complete(&mut Adapter(store), &device_name, &self.cancel)?
            .into())
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        if let Ok(mut guard) = self.guest.try_lock()
            && let Some(guest) = guard.take()
        {
            guest.cancel();
        }
    }
}

impl PairingGuest {
    fn new(guest: client::pairing::Guest) -> Arc<Self> {
        Arc::new(PairingGuest {
            shown: guest.shown().map(PairingCode::from),
            guest: std::sync::Mutex::new(Some(guest)),
            cancel: client::pairing::Cancel::default(),
        })
    }
}

/// Merges an editor's document with a version sync stored meanwhile (by block id); `loaded` is
/// what the editor started from.
#[uniffi::export]
pub fn merge_documents(
    loaded: NoteDocument,
    edited: NoteDocument,
    stored: NoteDocument,
) -> crate::Result<NoteDocument> {
    let (loaded, edited, stored): (core::NoteDocument, core::NoteDocument, core::NoteDocument) =
        (loaded.try_into()?, edited.try_into()?, stored.try_into()?);
    Ok(opennotes_sync::merge::merge_documents(Some(&loaded), &edited, &stored).into())
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum SyncListenerEvent {
    /// Connected (again): pull, notifications may have been missed.
    Connected,
    /// Another device wrote; pull.
    Seq {
        seq: i64,
    },
    /// Devices, the administrator role or the key changed; reload the device list.
    AccountChanged,
    Disconnected {
        reason: String,
    },
    /// The token was refused; the listener stopped.
    Unauthorized,
}

#[uniffi::export(with_foreign)]
pub trait SyncListenerCallback: Send + Sync {
    fn on_event(&self, event: SyncListenerEvent);
}

/// The notification WebSocket on a background thread, reconnecting until stopped.
#[derive(uniffi::Object)]
pub struct SyncListener {
    stop: Arc<AtomicBool>,
}

#[uniffi::export]
impl SyncListener {
    #[uniffi::constructor]
    pub fn start(
        server_url: String,
        token: String,
        callback: Arc<dyn SyncListenerCallback>,
    ) -> Arc<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        std::thread::spawn(move || {
            client::events::listen(&server_url, &token, &flag, |event| {
                callback.on_event(match event {
                    client::events::Event::Connected => SyncListenerEvent::Connected,
                    client::events::Event::Seq(seq) => SyncListenerEvent::Seq { seq },
                    client::events::Event::Account => SyncListenerEvent::AccountChanged,
                    client::events::Event::Disconnected(reason) => {
                        SyncListenerEvent::Disconnected { reason }
                    }
                    client::events::Event::Unauthorized => SyncListenerEvent::Unauthorized,
                })
            });
        });
        Arc::new(SyncListener { stop })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Drop for SyncListener {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    //! The FFI adapter with an in-memory store (what Kotlin does on Room) against a real server.
    use super::*;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct State {
        account: Option<SyncAccount>,
        records: HashMap<(String, String), LocalSyncRecord>,
        states: HashMap<(String, String), RecordState>,
        bytes: HashMap<String, Vec<u8>>,
        unreadable: HashMap<(String, String), String>,
    }

    #[derive(Default)]
    struct MemoryStore(Mutex<State>);

    fn key_of(record: &SyncRecord) -> (String, String) {
        match record {
            SyncRecord::Folder { folder } => ("folder".into(), folder.id.clone()),
            SyncRecord::Note { note } => ("note".into(), note.id.clone()),
            SyncRecord::Attachment { attachment } => ("attachment".into(), attachment.id.clone()),
            SyncRecord::SmartFolder { folder } => ("smartFolder".into(), folder.id.clone()),
            SyncRecord::Clip { clip } => ("clip".into(), clip.id.clone()),
            SyncRecord::Settings { .. } => ("settings".into(), "settings".into()),
        }
    }

    impl MemoryStore {
        /// A local edit: revision + 1.
        fn edit(&self, record: SyncRecord) {
            let mut s = self.0.lock().unwrap();
            let key = key_of(&record);
            let (revision, synced) = s
                .records
                .get(&key)
                .map_or((1, 0), |r| (r.revision + 1, r.synced_revision));
            s.records.insert(
                key,
                LocalSyncRecord {
                    record,
                    revision,
                    synced_revision: synced,
                },
            );
        }
    }

    impl SyncStore for MemoryStore {
        fn account(&self) -> Result<Option<SyncAccount>, CoreError> {
            Ok(self.0.lock().unwrap().account.clone())
        }
        fn save_account(&self, account: SyncAccount) -> Result<(), CoreError> {
            self.0.lock().unwrap().account = Some(account);
            Ok(())
        }
        fn delete_account(&self) -> Result<(), CoreError> {
            self.0.lock().unwrap().account = None;
            Ok(())
        }
        fn set_last_seq(&self, seq: i64) -> Result<(), CoreError> {
            if let Some(a) = self.0.lock().unwrap().account.as_mut() {
                a.last_seq = seq;
            }
            Ok(())
        }
        fn reset_sync_state(&self) -> Result<(), CoreError> {
            let mut s = self.0.lock().unwrap();
            s.states.clear();
            s.unreadable.clear();
            for r in s.records.values_mut() {
                r.synced_revision = 0;
            }
            Ok(())
        }
        fn dirty_records(&self, limit: u32) -> Result<Vec<DirtyRecord>, CoreError> {
            let s = self.0.lock().unwrap();
            let mut dirty: Vec<_> = s
                .records
                .iter()
                .filter(|(_, r)| r.revision > r.synced_revision)
                .map(|((t, id), _)| DirtyRecord {
                    record_type: t.clone(),
                    id: id.clone(),
                })
                .collect();
            let order = |t: &str| {
                ["folder", "smartFolder", "attachment", "note"]
                    .iter()
                    .position(|x| *x == t)
            };
            dirty.sort_by_key(|d| order(&d.record_type));
            dirty.truncate(limit as usize);
            Ok(dirty)
        }
        fn dirty_count(&self) -> Result<u32, CoreError> {
            Ok(self.dirty_records(u32::MAX)?.len() as u32)
        }
        fn record(
            &self,
            record_type: String,
            id: String,
        ) -> Result<Option<LocalSyncRecord>, CoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .records
                .get(&(record_type, id))
                .cloned())
        }
        fn write_record(
            &self,
            record: SyncRecord,
            expected: Option<i64>,
            clean: bool,
        ) -> Result<bool, CoreError> {
            let mut s = self.0.lock().unwrap();
            let key = key_of(&record);
            let current = s.records.get(&key);
            if current.map(|r| r.revision) != expected {
                return Ok(false);
            }
            let revision = expected.map_or(1, |r| r + 1);
            let synced = if clean {
                revision
            } else {
                current.map_or(0, |r| r.synced_revision)
            };
            if let SyncRecord::Attachment { attachment } = &record
                && attachment.deleted_at.is_some()
            {
                s.bytes.remove(&attachment.id);
            }
            s.records.insert(
                key,
                LocalSyncRecord {
                    record,
                    revision,
                    synced_revision: synced,
                },
            );
            Ok(true)
        }
        fn mark_synced(
            &self,
            record_type: String,
            id: String,
            revision: i64,
        ) -> Result<(), CoreError> {
            if let Some(r) = self.0.lock().unwrap().records.get_mut(&(record_type, id)) {
                r.synced_revision = r.synced_revision.max(revision);
            }
            Ok(())
        }
        fn record_state(
            &self,
            record_type: String,
            id: String,
        ) -> Result<Option<RecordState>, CoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .states
                .get(&(record_type, id))
                .cloned())
        }
        fn set_record_state(
            &self,
            record_type: String,
            id: String,
            state: RecordState,
        ) -> Result<(), CoreError> {
            self.0
                .lock()
                .unwrap()
                .states
                .insert((record_type, id), state);
            Ok(())
        }
        fn attachment_bytes(&self, id: String) -> Result<Option<Vec<u8>>, CoreError> {
            Ok(self.0.lock().unwrap().bytes.get(&id).cloned())
        }
        fn has_attachment_bytes(&self, id: String) -> Result<bool, CoreError> {
            Ok(self.0.lock().unwrap().bytes.contains_key(&id))
        }
        fn put_attachment_bytes(&self, id: String, bytes: Vec<u8>) -> Result<(), CoreError> {
            self.0.lock().unwrap().bytes.insert(id, bytes);
            Ok(())
        }
        fn living_attachments(&self) -> Result<Vec<String>, CoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .records
                .values()
                .filter_map(|r| match &r.record {
                    SyncRecord::Attachment { attachment } if attachment.deleted_at.is_none() => {
                        Some(attachment.id.clone())
                    }
                    _ => None,
                })
                .collect())
        }
        fn living_file_clips(&self) -> Result<Vec<String>, CoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .records
                .values()
                .filter_map(|r| match &r.record {
                    SyncRecord::Clip { clip }
                        if clip.deleted_at.is_none() && clip.file.is_some() =>
                    {
                        Some(clip.id.clone())
                    }
                    _ => None,
                })
                .collect())
        }
        fn keep_unreadable(
            &self,
            record_type: String,
            id: String,
            envelope_json: String,
        ) -> Result<(), CoreError> {
            self.0
                .lock()
                .unwrap()
                .unreadable
                .insert((record_type, id), envelope_json);
            Ok(())
        }
        fn unreadable(&self) -> Result<Vec<String>, CoreError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .unreadable
                .values()
                .cloned()
                .collect())
        }
        fn remove_unreadable(&self, record_type: String, id: String) -> Result<(), CoreError> {
            self.0.lock().unwrap().unreadable.remove(&(record_type, id));
            Ok(())
        }

        // These tests cover the server path; LAN sync is tested in opennotes-sync-client.
        fn local_seq(&self) -> Result<i64, CoreError> {
            Ok(0)
        }
        fn changed_since(&self, _: i64, _: u32) -> Result<Vec<ChangedSince>, CoreError> {
            Ok(Vec::new())
        }
        fn peer_last_seq(&self, _: String) -> Result<i64, CoreError> {
            Ok(0)
        }
        fn set_peer_last_seq(&self, _: String, _: i64) -> Result<(), CoreError> {
            Ok(())
        }
        fn peer_record_state(
            &self,
            _: String,
            _: String,
            _: String,
        ) -> Result<Option<PeerRecordState>, CoreError> {
            Ok(None)
        }
        fn set_peer_record_state(
            &self,
            _: String,
            _: String,
            _: String,
            _: PeerRecordState,
        ) -> Result<(), CoreError> {
            Ok(())
        }
        fn peer_dirty_records(&self, _: String, _: u32) -> Result<Vec<DirtyRecord>, CoreError> {
            Ok(Vec::new())
        }
        fn reset_peer(&self, _: String) -> Result<(), CoreError> {
            Ok(())
        }
    }

    fn note(id: &str, text: &str) -> SyncRecord {
        let document: r::Note = serde_json::from_value(serde_json::json!({
            "id": id, "createdAt": 1, "updatedAt": 1,
            "document": core::NoteDocument::from_plain_text(text),
        }))
        .unwrap();
        SyncRecord::Note {
            note: document.into(),
        }
    }

    fn texts(store: &MemoryStore, id: &str) -> Vec<String> {
        let record = store
            .record("note".into(), id.into())
            .unwrap()
            .unwrap()
            .record;
        let SyncRecord::Note { note } = record else {
            panic!()
        };
        let doc: core::NoteDocument = note.document.try_into().unwrap();
        doc.blocks
            .iter()
            .filter_map(|b| b.as_text().map(|t| t.content.text.clone()))
            .collect()
    }

    #[test]
    fn foreign_stores_sync_through_the_engine() {
        let dir = std::env::temp_dir().join(format!("opennotes-ffi-sync-{}", core::new_id()));
        let server =
            opennotes_server::testing::TestServer::start(opennotes_server::testing::config(&dir));
        let a = Arc::new(MemoryStore::default());
        let b = Arc::new(MemoryStore::default());
        // Cheap Argon2id for the test: register through the engine with test parameters.
        let (_, passphrase) = client::account::register_with_params(
            &mut Adapter(a.clone()),
            &server.url,
            "ann",
            None,
            "a",
            &opennotes_server::testing::FAST_KDF,
        )
        .unwrap();
        assert_eq!(check_passphrase(passphrase.text().to_string()), None);
        assert!(check_passphrase("one two".into()).is_some());
        a.edit(note("n1", "Shopping\nmilk\neggs"));
        a.edit(SyncRecord::Attachment {
            attachment: Attachment {
                id: "a1".into(),
                note_id: "n1".into(),
                mime_type: "image/png".into(),
                file_name: "x.png".into(),
                byte_size: 3,
                sha256: "039058c6f2c0cb492c533b0a4d14ef77cc0f78abccced5287d84a1a2011cfb81".into(),
                width: None,
                height: None,
                created_at: 1,
                deleted_at: None,
                encrypted: false,
            },
        });
        a.0.lock().unwrap().bytes.insert("a1".into(), vec![1, 2, 3]);
        let report = sync_once(a.clone()).unwrap();
        assert_eq!((report.pushed, report.blobs_uploaded), (2, 1));

        let info = sync_login(
            b.clone(),
            server.url.clone(),
            "ann".into(),
            passphrase.text().to_string(),
            "b".into(),
            false,
        )
        .unwrap();
        assert_eq!(info.username, "ann");
        let report = sync_once(b.clone()).unwrap();
        assert_eq!(report.blobs_downloaded, 1, "{report:?}");
        assert_eq!(texts(&b, "n1"), ["Shopping", "milk", "eggs"]);
        assert_eq!(b.dirty_count().unwrap(), 0);

        // Concurrent edits of different blocks merge.
        let edit = |store: &MemoryStore, index: usize, text: &str| {
            let SyncRecord::Note { mut note } = store
                .record("note".into(), "n1".into())
                .unwrap()
                .unwrap()
                .record
            else {
                panic!()
            };
            let mut doc: core::NoteDocument = note.document.try_into().unwrap();
            if let core::Block::Text(t) = &mut doc.blocks[index] {
                t.content = core::RichText::plain(text);
            }
            note.document = doc.into();
            store.edit(SyncRecord::Note { note });
        };
        edit(&a, 1, "oat milk");
        edit(&b, 2, "6 eggs");
        sync_once(a.clone()).unwrap();
        sync_once(b.clone()).unwrap();
        sync_once(a.clone()).unwrap();
        assert_eq!(texts(&a, "n1"), ["Shopping", "oat milk", "6 eggs"]);
        assert_eq!(texts(&b, "n1"), texts(&a, "n1"));

        let devices = sync_devices(a.clone()).unwrap();
        assert_eq!(devices.len(), 2);
        let other = devices.iter().find(|d| !d.current).unwrap();
        sync_remove_device(a.clone(), other.id.clone()).unwrap();
        assert!(matches!(sync_once(b.clone()), Err(SyncError::Removed)));
        assert!(b.account().unwrap().is_none());
        // The admin device leaves last.
        sync_logout(a.clone()).unwrap();
        assert!(a.account().unwrap().is_none());
        drop(server);
        let _ = std::fs::remove_dir_all(dir);
    }
}
