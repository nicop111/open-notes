//! Request and response bodies of the sync API (spec/SYNC.md, "HTTP API"). JSON field names are
//! camelCase; unknown fields are ignored when reading, `None` fields are omitted when writing.

use serde::{Deserialize, Serialize};

use crate::keys::WrappedAccountKey;

/// What the server stores per record (spec/SYNC.md, "Encrypted envelope").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Envelope {
    #[serde(rename = "type")]
    pub record_type: String,
    pub id: String,
    pub kind: String,
    pub revision: i64,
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

/// The key derivation parameters of an account (its wrapped key without `wrappedKey`).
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
    pub account_key: WrappedAccountKey,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invite_code: Option<String>,
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoginRequest {
    pub username: String,
    /// Base64, 32 bytes.
    pub auth_key: String,
    pub device_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionResponse {
    pub account_id: String,
    pub device_id: String,
    pub token: String,
    #[serde(default)]
    pub admin: bool,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccountResponse {
    pub account_id: String,
    pub username: String,
    #[serde(default)]
    pub admin: bool,
    pub seq: i64,
    #[serde(default)]
    pub devices: Vec<DeviceInfo>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub auth_key: String,
    pub new_auth_key: String,
    pub account_key: WrappedAccountKey,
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
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorResponse {
    pub error: String,
    #[serde(default)]
    pub message: String,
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
    pub const UNSUPPORTED: &str = "unsupported";
    pub const INTERNAL: &str = "internal";
}

/// Messages on the `/v1/events` WebSocket, server → client.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ServerMessage {
    /// The account's sequence number advanced; pull everything after the last known seq.
    Seq { seq: i64 },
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
            base_revision: Some(0),
            server_seq: None,
            deleted: false,
            expires_at: None,
            ciphertext: "AA==".into(),
        };
        assert_eq!(
            serde_json::to_string(&e).unwrap(),
            r#"{"type":"note","id":"n","kind":"snapshot","revision":1,"baseRevision":0,"deleted":false,"ciphertext":"AA=="}"#
        );
    }
}
