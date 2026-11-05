//! Request and response bodies of the sync API (spec/SYNC.md, "HTTP API"). JSON field names are
//! camelCase; unknown fields are ignored when reading, `None` fields are omitted when writing.

use serde::{Deserialize, Serialize};

use std::collections::BTreeMap;

use crate::keys::{KeyBox, WrappedKeyring};

/// What the server stores per record (spec/SYNC.md, "Encrypted envelope").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    #[serde(rename = "type")]
    pub record_type: String,
    pub id: String,
    pub kind: String,
    pub revision: i64,
    /// The account key that encrypted the ciphertext (spec/SYNC.md, "Key rotation").
    pub key_version: u32,
    /// Only in push requests.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_revision: Option<i64>,
    /// Only in responses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_seq: Option<i64>,
    #[serde(default)]
    pub deleted: bool,
    /// Unix ms after which the server deletes the record (clips); not authenticated, clients
    /// use the record's own `expiresAt`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    /// Base64 `nonce || AES-256-GCM(accountKey, payload, aad) || tag`.
    pub ciphertext: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InfoResponse {
    pub protocol: u32,
    pub server: String,
    pub registration: String,
}

pub mod registration {
    pub const OPEN: &str = "open";
    pub const INVITE: &str = "invite";
    pub const CLOSED: &str = "closed";
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreloginRequest {
    pub username: String,
}

/// The key derivation parameters of an account (its wrapped keyring without the keyring).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreloginResponse {
    pub kdf: String,
    #[serde(rename = "memoryKiB")]
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
    /// Base64.
    pub salt: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisterRequest {
    pub username: String,
    /// Base64, 32 bytes.
    pub auth_key: String,
    pub keyring: WrappedKeyring,
    pub key_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
    pub device_name: String,
    /// The device's X25519 public key (Base64).
    pub public_key: String,
    pub key_box: KeyBox,
    /// The administrator's Ed25519 public key derived from the passphrase (decision 0021).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_key: Option<String>,
}

/// Passphrase login of a new device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    /// Base64, 32 bytes.
    pub auth_key: String,
    pub device_name: String,
    pub public_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResponse {
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    /// This device is the account's admin device.
    #[serde(default)]
    pub admin_device: bool,
    /// The account may create invites on this server.
    #[serde(default)]
    pub server_admin: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_seen_at: i64,
    #[serde(default)]
    pub current: bool,
    /// The admin device of the account.
    #[serde(default)]
    pub admin: bool,
    #[serde(default)]
    pub public_key: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountResponse {
    pub account_id: String,
    pub username: String,
    #[serde(default)]
    pub server_admin: bool,
    pub key_version: u32,
    #[serde(default)]
    pub admin_device_id: Option<String>,
    pub seq: i64,
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
    /// The administrator's Ed25519 public key (decision 0021), if set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_key: Option<String>,
}

/// `GET /v1/account/keyring`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyringResponse {
    pub key_version: u32,
    pub keyring: WrappedKeyring,
}

/// `GET`/`PUT /v1/devices/current/key-box`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyBoxBody {
    pub key_version: u32,
    pub key_box: KeyBox,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetAdminRequest {
    pub device_id: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TakeoverRequest {
    pub auth_key: String,
    /// The administrator's Ed25519 public key (decision 0021).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_key: Option<String>,
}

/// `POST /v1/account/rotate`: new passphrase and new key; devices without a box are removed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RotateRequest {
    pub auth_key: String,
    pub keyring: WrappedKeyring,
    pub key_version: u32,
    pub key_boxes: BTreeMap<String, KeyBox>,
    /// The new passphrase's administrator key (decision 0021).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub admin_key: Option<String>,
}

/// `POST /v1/devices` (administrator device, decision 0021): a device of a local group that
/// connects a server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDeviceRequest {
    pub public_key: String,
    pub device_name: String,
    pub key_box: KeyBox,
    pub key_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDeviceResponse {
    pub device_id: String,
    pub token: String,
}

/// `POST /v1/account/leave` (administrator device, decision 0021): the group stops using the
/// server; `group` is the signed group state sealed as an envelope (type `group`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LeaveRequest {
    pub group: Envelope,
}

/// `PUT /v1/account/key-boxes`: same key version, new boxes for every device (drops old keys
/// after re-encryption).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceKeyBoxesRequest {
    pub key_version: u32,
    pub key_boxes: BTreeMap<String, KeyBox>,
}

/// `GET /v1/account/stale`: what still uses an older key.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StaleResponse {
    pub envelopes: Vec<Envelope>,
    pub blobs: Vec<String>,
    #[serde(default)]
    pub more: bool,
}

/// `GET /v1/account/storage`: what the account stores on the server (spec/SYNC.md, "Storage
/// and quotas").
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageResponse {
    pub used: StorageParts,
    #[serde(default)]
    pub count: StorageParts,
    /// Bytes the account may store; `None` = no limit.
    #[serde(default)]
    pub limit: Option<u64>,
}

/// Bytes (or numbers) of records (envelopes: text) and blobs (attachments: images and files).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageParts {
    #[serde(default)]
    pub records: u64,
    #[serde(default)]
    pub blobs: u64,
    /// Only in `count`: how many of the records are notes that exist (not tombstones; notes in
    /// Recently Deleted count). `None` from servers before this field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes: Option<u64>,
}

impl StorageParts {
    pub fn total(&self) -> u64 {
        self.records + self.blobs
    }
}

/// Most stale envelopes or blob ids in one answer.
pub const MAX_STALE: usize = 100;

/// A pairing was created or found.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingCreated {
    pub pairing_id: String,
    pub expires_at: i64,
    /// Only for the new device: its credential for this pairing (`X-Pairing-Ticket`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
}

/// Header carrying a new device's pairing ticket.
pub const PAIRING_TICKET_HEADER: &str = "X-Pairing-Ticket";
/// How long a pairing stays open.
pub const PAIRING_LIFETIME_MS: i64 = 5 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingUsername {
    pub username: String,
}

/// `GET /v1/pairings/{id}`: what both sides have posted so far.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingState {
    pub pairing_id: String,
    pub expires_at: i64,
    /// SPAKE2 message of the signed-in device (Base64).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// SPAKE2 message of the new device (Base64).
    #[serde(default, skip_serializing_if = "Option::is_none", rename = "new")]
    pub new_device: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<String>,
    /// Only for the new device, after approval.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<PairingSession>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingSession {
    pub account_id: String,
    pub device_id: String,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PakeBody {
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequestBody {
    pub request: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApproveRequest {
    pub public_key: String,
    pub device_name: String,
    pub key_box: KeyBox,
    pub response: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteRequest {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_in_days: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InviteResponse {
    pub code: String,
    pub expires_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushRequest {
    pub envelopes: Vec<Envelope>,
}

/// Most envelopes in one push request.
pub const MAX_PUSH_ENVELOPES: usize = 100;
/// Largest push request body.
pub const MAX_PUSH_BYTES: usize = 16 * 1024 * 1024;
/// Largest ciphertext of one envelope.
pub const MAX_ENVELOPE_BYTES: usize = 8 * 1024 * 1024;
/// Default and largest `limit` of a pull.
pub const MAX_PULL_LIMIT: u32 = 500;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase")]
pub enum PushResult {
    #[serde(rename_all = "camelCase")]
    Ok {
        revision: i64,
        server_seq: i64,
    },
    /// `current` is `None` if the record does not exist on the server (push it as new).
    Conflict {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        current: Option<Envelope>,
    },
    Rejected {
        error: String,
        message: String,
    },
    /// A status this version does not know; treat like a temporary failure.
    #[serde(other)]
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PushResponse {
    pub results: Vec<PushResult>,
    pub seq: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PullResponse {
    pub envelopes: Vec<Envelope>,
    pub seq: i64,
    #[serde(default)]
    pub more: bool,
    /// The account's current key version.
    pub key_version: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorResponse {
    pub error: String,
    #[serde(default)]
    pub message: String,
    /// `group_left`: the group state the administrator left behind (decision 0021).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<Envelope>,
}

/// Error codes of [`ErrorResponse`].
pub mod error_code {
    pub const BAD_REQUEST: &str = "bad_request";
    pub const UNAUTHORIZED: &str = "unauthorized";
    pub const FORBIDDEN: &str = "forbidden";
    pub const NOT_FOUND: &str = "not_found";
    pub const USERNAME_TAKEN: &str = "username_taken";
    pub const REGISTRATION_CLOSED: &str = "registration_closed";
    pub const INVALID_INVITE: &str = "invalid_invite";
    pub const TOO_LARGE: &str = "too_large";
    pub const RATE_LIMITED: &str = "rate_limited";
    /// The group stopped using this server (`410`, decision 0021).
    pub const GROUP_LEFT: &str = "group_left";
    pub const UNSUPPORTED: &str = "unsupported";
    pub const INTERNAL: &str = "internal";
    /// Only the admin device may do this, or the admin device can't be removed.
    pub const ADMIN_DEVICE: &str = "admin_device";
    /// Push result: the envelope does not use the current key version.
    pub const STALE_KEY: &str = "stale_key";
    pub const UPGRADE_REQUIRED: &str = "upgrade_required";
    /// The write would make the account's storage grow beyond its limit (507 for blobs).
    pub const QUOTA_EXCEEDED: &str = "quota_exceeded";
}

/// Messages on the `/v1/events` WebSocket, server → client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMessage {
    /// The account's sequence number advanced; pull everything after the last known seq.
    Seq { seq: i64 },
    /// The account itself changed: a device was added or removed, the administrator role
    /// moved, or the key was rotated. Reload the device list (`GET /v1/account`).
    Account,
    /// A message type this version does not know (later: presence, collaboration ops).
    #[serde(other)]
    Unknown,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_results_on_the_wire() {
        let json = r#"{"results":[{"status":"ok","revision":2,"serverSeq":9},{"status":"later","x":1}],"seq":9}"#;
        let response: PushResponse = serde_json::from_str(json).unwrap();
        assert_eq!(
            response.results,
            vec![
                PushResult::Ok {
                    revision: 2,
                    server_seq: 9
                },
                PushResult::Unknown
            ]
        );
        let ok = serde_json::to_string(&response.results[0]).unwrap();
        assert_eq!(ok, r#"{"status":"ok","revision":2,"serverSeq":9}"#);
    }

    #[test]
    fn server_messages_ignore_unknown_types() {
        let seq: ServerMessage = serde_json::from_str(r#"{"type":"seq","seq":4}"#).unwrap();
        assert_eq!(seq, ServerMessage::Seq { seq: 4 });
        let other: ServerMessage =
            serde_json::from_str(r#"{"type":"presence","noteId":"n"}"#).unwrap();
        assert_eq!(other, ServerMessage::Unknown);
        assert_eq!(
            serde_json::to_string(&ServerMessage::Seq { seq: 4 }).unwrap(),
            r#"{"type":"seq","seq":4}"#
        );
    }

    #[test]
    fn envelope_omits_absent_fields() {
        let e = Envelope {
            record_type: "note".into(),
            id: "n".into(),
            kind: "snapshot".into(),
            revision: 1,
            key_version: 1,
            base_revision: Some(0),
            server_seq: None,
            deleted: false,
            expires_at: None,
            ciphertext: "AA==".into(),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"note","id":"n","kind":"snapshot","revision":1,"keyVersion":1,"baseRevision":0,"deleted":false,"ciphertext":"AA=="}"#
        );
    }
}
