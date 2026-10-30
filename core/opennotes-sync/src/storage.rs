//! What the sync engine (`opennotes-sync-client`) needs from a client's local storage
//! (decision 0009). Implemented by `opennotes-store` (desktop) and, through `opennotes-ffi`, by
//! the Android app on Room. Records travel as FORMAT.md JSON.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::keys::{DeviceKey, Keyring, decode_base64};
use crate::{Error, Result};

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
}

impl SyncAccount {
    pub fn encode_secrets(keyring: &Keyring, device_key: &DeviceKey) -> Zeroizing<Vec<u8>> {
        let secrets = AccountSecrets {
            keyring: keyring.clone(),
            device_key: BASE64.encode(device_key.secret_bytes().as_ref()),
        };
        Zeroizing::new(serde_json::to_vec(&secrets).expect("serializable"))
    }

    fn decode(&self) -> Result<AccountSecrets> {
        serde_json::from_slice(&self.secrets)
            .map_err(|e| Error::InvalidData(format!("sync account secrets: {e}")))
    }

    pub fn keyring(&self) -> Result<Keyring> {
        Ok(self.decode()?.keyring)
    }

    pub fn device_key(&self) -> Result<DeviceKey> {
        let bytes = Zeroizing::new(decode_base64(&self.decode()?.device_key, "deviceKey")?);
        DeviceKey::from_slice(&bytes)
    }

    /// Replaces the keyring, keeping the device key.
    pub fn set_keyring(&mut self, keyring: &Keyring) -> Result<()> {
        let device = self.device_key()?;
        self.secrets = Self::encode_secrets(keyring, &device);
        Ok(())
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
}
