//! What the sync engine (`opennotes-sync-client`) needs from a client's local storage
//! (decision 0009). Implemented by `opennotes-store` (desktop) and, through `opennotes-ffi`, by
//! the Android app on Room. Records travel as FORMAT.md JSON.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::group::{AdminKey, GroupState};
use crate::keys::{DeviceKey, Keyring, decode_base64};
use crate::{Error, Result};
use serde_json::Value;

/// The server account this device syncs with. Implementations store it encrypted (inside the
/// encrypted database), so the keys are protected by the device's data key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SyncAccount {
    pub server_url: String,
    pub username: String,
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    /// The keyring and this device's private key ([`AccountSecrets`] as JSON); storage keeps
    /// the bytes as they are.
    pub secrets: Zeroizing<Vec<u8>>,
    pub last_seq: i64,
}

/// What [`SyncAccount::secrets`] holds.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AccountSecrets {
    keyring: Keyring,
    /// Base64 of the X25519 private key.
    device_key: String,
    /// Local groups (decision 0021): the group state, also kept by server groups that were
    /// local before or may leave the server.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<Value>,
    /// Base64 of the administrator's Ed25519 seed, on the device holding the role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admin_seed: Option<String>,
    /// The account's administrator public key as last read from the server (checks a leave
    /// epoch, spec/SYNC.md "Leaving the server").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    server_admin_key: Option<String>,
    /// Unix ms when the server refused this device while it had a group state; until a peer
    /// accepts it (at most 30 days) it waits as a local group (spec/SYNC.md, "Removed or left?").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    orphaned_at: Option<i64>,
    /// Fields of newer versions.
    #[serde(flatten)]
    extra: serde_json::Map<String, Value>,
}

impl SyncAccount {
    pub fn encode_secrets(keyring: &Keyring, device_key: &DeviceKey) -> Zeroizing<Vec<u8>> {
        let secrets = AccountSecrets {
            keyring: keyring.clone(),
            device_key: BASE64.encode(device_key.secret_bytes().as_ref()),
            group: None,
            admin_seed: None,
            server_admin_key: None,
            orphaned_at: None,
            extra: Default::default(),
        };
        Zeroizing::new(serde_json::to_vec(&secrets).expect("serializable"))
    }

    fn decode(&self) -> Result<AccountSecrets> {
        serde_json::from_slice(&self.secrets)
            .map_err(|e| Error::InvalidData(format!("sync account secrets: {e}")))
    }

    fn update(&mut self, change: impl FnOnce(&mut AccountSecrets)) -> Result<()> {
        let mut secrets = self.decode()?;
        change(&mut secrets);
        self.secrets = Zeroizing::new(serde_json::to_vec(&secrets).expect("serializable"));
        Ok(())
    }

    pub fn keyring(&self) -> Result<Keyring> {
        Ok(self.decode()?.keyring)
    }

    pub fn device_key(&self) -> Result<DeviceKey> {
        let bytes = Zeroizing::new(decode_base64(&self.decode()?.device_key, "deviceKey")?);
        DeviceKey::from_slice(&bytes)
    }

    /// Replaces the keyring, keeping the rest.
    pub fn set_keyring(&mut self, keyring: &Keyring) -> Result<()> {
        self.update(|s| s.keyring = keyring.clone())
    }

    /// A local group: no server (decision 0021).
    pub fn is_local(&self) -> bool {
        self.server_url.is_empty()
    }

    pub fn group(&self) -> Result<Option<GroupState>> {
        match self.decode()?.group {
            Some(value) => {
                Ok(Some(serde_json::from_value(value).map_err(|e| {
                    Error::InvalidData(format!("group state: {e}"))
                })?))
            }
            None => Ok(None),
        }
    }

    pub fn set_group(&mut self, group: Option<&GroupState>) -> Result<()> {
        let value = group.map(|g| serde_json::to_value(g).expect("serializable"));
        self.update(|s| s.group = value)
    }

    /// The administrator key, if this device holds it.
    pub fn admin_key(&self) -> Result<Option<AdminKey>> {
        match self.decode()?.admin_seed {
            Some(seed) => {
                let bytes = Zeroizing::new(decode_base64(&seed, "adminSeed")?);
                let seed: [u8; 32] = bytes
                    .as_slice()
                    .try_into()
                    .map_err(|_| Error::InvalidData("adminSeed must be 32 bytes".into()))?;
                Ok(Some(AdminKey::from_seed(&seed)))
            }
            None => Ok(None),
        }
    }

    pub fn set_admin_key(&mut self, key: Option<&AdminKey>) -> Result<()> {
        let seed = key.map(|k| BASE64.encode(k.seed().as_ref()));
        self.update(|s| s.admin_seed = seed)
    }

    pub fn server_admin_key(&self) -> Result<Option<String>> {
        Ok(self.decode()?.server_admin_key)
    }

    pub fn set_server_admin_key(&mut self, key: Option<&str>) -> Result<()> {
        let key = key.map(str::to_owned);
        self.update(|s| s.server_admin_key = key)
    }

    pub fn orphaned_at(&self) -> Result<Option<i64>> {
        Ok(self.decode()?.orphaned_at)
    }

    pub fn set_orphaned_at(&mut self, at: Option<i64>) -> Result<()> {
        self.update(|s| s.orphaned_at = at)
    }
}

/// A local record with its revisions.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalRecord {
    /// FORMAT.md JSON.
    pub json: String,
    pub revision: i64,
    pub synced_revision: i64,
}

impl LocalRecord {
    pub fn is_dirty(&self) -> bool {
        self.revision > self.synced_revision
    }
}

/// What the device knows about a record on the server.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecordState {
    /// Server revision the local version is based on (0 = not on the server).
    pub server_revision: i64,
    /// The record as last synced (FORMAT.md JSON), the base of merges.
    pub base: Option<String>,
    /// For attachments and file clips: the blob is on the server.
    pub blob_uploaded: bool,
}

/// A record that is dirty (local `revision > syncedRevision`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DirtyRecord {
    pub record_type: String,
    pub id: String,
}

/// What a client knows about a record on one of its LAN hosts (spec/SYNC.md, "The client side").
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PeerRecordState {
    /// The host's local revision the local version is based on (0 = not on the host).
    pub host_revision: i64,
    /// The record as last exchanged with the host (FORMAT.md JSON), the base of merges.
    pub base: Option<String>,
    /// Local revision up to which the record is on the host (dirty for the host while the
    /// local `revision` is greater).
    pub synced_local_revision: i64,
    /// For attachments and file clips: the blob is on the host.
    pub blob_sent: bool,
}

/// A record written after a given local change counter (host side of LAN sync).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedRecord {
    pub record_type: String,
    pub id: String,
    pub local_seq: i64,
}

fn lan_unsupported<T>() -> Result<T> {
    Err(Error::Unsupported(
        "LAN sync is not supported by this storage".into(),
    ))
}

/// Local storage as the sync engine sees it. Errors are reported as `opennotes_core::Error`
/// (use `Io` for storage failures).
pub trait SyncStorage {
    fn account(&self) -> Result<Option<SyncAccount>>;
    /// Stores the account as is (the engine resets the sync state first when it changes).
    fn save_account(&mut self, account: &SyncAccount) -> Result<()>;
    fn delete_account(&mut self) -> Result<()>;
    fn set_last_seq(&mut self, seq: i64) -> Result<()>;
    /// Forgets all sync state: every record becomes unsynced (`syncedRevision = 0`), record
    /// states and unreadable envelopes are deleted. The account stays.
    fn reset_sync_state(&mut self) -> Result<()>;

    /// Dirty records: small ones first (folders, settings, clips), then smart folders,
    /// attachments, notes. The engine skips clips that have expired.
    fn dirty_records(&self, limit: u32) -> Result<Vec<DirtyRecord>>;
    fn dirty_count(&self) -> Result<u32>;
    fn record(&self, record_type: &str, id: &str) -> Result<Option<LocalRecord>>;
    /// Writes `json` as the record if its local revision is still `expected_revision` (`None`:
    /// the record must not exist) and returns `false` otherwise (it changed meanwhile). The new
    /// local revision is `expected_revision + 1` (or 1); `clean` also sets `syncedRevision` to it,
    /// otherwise `syncedRevision` stays (0 for a new record). Writing an attachment or clip
    /// tombstone removes its bytes.
    fn write_record(
        &mut self,
        record_type: &str,
        json: &str,
        expected_revision: Option<i64>,
        clean: bool,
    ) -> Result<bool>;
    /// `syncedRevision = max(syncedRevision, revision)`; ignored if the record does not exist.
    fn mark_synced(&mut self, record_type: &str, id: &str, revision: i64) -> Result<()>;
    fn record_state(&self, record_type: &str, id: &str) -> Result<Option<RecordState>>;
    fn set_record_state(&mut self, record_type: &str, id: &str, state: &RecordState) -> Result<()>;

    /// Plain bytes of an attachment or a file clip (by the clip's id), `None` if they are not on
    /// this device.
    fn attachment_bytes(&self, id: &str) -> Result<Option<Vec<u8>>>;
    fn has_attachment_bytes(&self, id: &str) -> Result<bool>;
    /// Stores downloaded plain bytes (the engine has checked the SHA-256).
    fn put_attachment_bytes(&mut self, id: &str, bytes: &[u8]) -> Result<()>;
    /// Ids of living (not deleted) attachment records.
    fn living_attachments(&self) -> Result<Vec<String>>;
    /// Ids of living clips with a file (decision 0018).
    fn living_file_clips(&self) -> Result<Vec<String>>;

    /// Keeps an envelope this version cannot read (unknown type, kind or encoding).
    fn keep_unreadable(&mut self, record_type: &str, id: &str, envelope_json: &str) -> Result<()>;
    fn unreadable(&self) -> Result<Vec<String>>;
    fn remove_unreadable(&mut self, record_type: &str, id: &str) -> Result<()>;

    // LAN sync (spec/SYNC.md, "LAN sync and local groups"). Peers are identified by their public
    // key (Base64). The defaults report "unsupported", so storages without LAN sync still work.

    /// This device's local change counter: the highest `localSeq` stamped on a record write.
    fn local_seq(&self) -> Result<i64> {
        lan_unsupported()
    }
    /// Records with `localSeq > after`, ordered by `localSeq`, at most `limit`.
    fn changed_since(&self, _after: i64, _limit: u32) -> Result<Vec<ChangedRecord>> {
        lan_unsupported()
    }
    /// The host's counter up to which this device has pulled (0 if it never synced with it).
    fn peer_last_seq(&self, _peer: &str) -> Result<i64> {
        lan_unsupported()
    }
    fn set_peer_last_seq(&mut self, _peer: &str, _seq: i64) -> Result<()> {
        lan_unsupported()
    }
    fn peer_record_state(
        &self,
        _peer: &str,
        _record_type: &str,
        _id: &str,
    ) -> Result<Option<PeerRecordState>> {
        lan_unsupported()
    }
    fn set_peer_record_state(
        &mut self,
        _peer: &str,
        _record_type: &str,
        _id: &str,
        _state: &PeerRecordState,
    ) -> Result<()> {
        lan_unsupported()
    }
    /// Records dirty for the host (local `revision > syncedLocalRevision`, missing state = 0),
    /// in the order of [`SyncStorage::dirty_records`].
    fn peer_dirty_records(&self, _peer: &str, _limit: u32) -> Result<Vec<DirtyRecord>> {
        lan_unsupported()
    }
    /// Forgets everything about a host (it went back in time, or was removed).
    fn reset_peer(&mut self, _peer: &str) -> Result<()> {
        lan_unsupported()
    }
}
