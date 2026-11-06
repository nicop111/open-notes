//! LAN sync (spec/SYNC.md, "LAN sync and local groups"; spec/CRYPTO.md, "LAN transport and local
//! groups"; decision 0021): key derivations, the connection preamble, host/client roles and the
//! messages peers exchange. No I/O; the transport and the host live in `opennotes-sync-client`.

use hmac::{KeyInit, Mac};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::Sha256;
use zeroize::Zeroizing;

use crate::keys::Keyring;
use crate::protocol::{Envelope, PushResult};
use crate::{Error, Result};

/// The LAN protocol version (`hello.protocol`, TXT `v`).
pub const LAN_PROTOCOL: u32 = 1;
/// mDNS / DNS-SD service type.
pub const SERVICE_TYPE: &str = "_opennotes._tcp.local.";
/// TCP port of LAN sync; a device uses any free port if it is taken (spec/SYNC.md, "Connection").
pub const SYNC_PORT: u16 = 47820;
/// TCP port of an open LAN pairing, with the same fallback.
pub const PAIRING_PORT: u16 = 47821;
/// The Noise protocol name (Noise revision 34).
pub const NOISE_PATTERN: &str = "Noise_XXpsk3_25519_ChaChaPoly_SHA256";
/// First bytes of every connection, followed by the key version (4 bytes, big-endian).
pub const PREAMBLE_MAGIC: &[u8; 15] = b"opennotes-lan/1";
pub const PREAMBLE_LEN: usize = 19;
/// Largest JSON message (16 MiB) and binary chunk of a blob (1 MiB).
pub const MAX_MESSAGE_BYTES: usize = 16 * 1024 * 1024;
pub const BLOB_CHUNK_BYTES: usize = 1024 * 1024;

const PSK_INFO: &[u8] = b"open-notes/lan/psk/v1";
const DISCOVERY_PREFIX: &str = "open-notes/lan/discovery/v1\n";

/// `HKDF-SHA256(ikm = accountKey[version], salt = empty, info = "open-notes/lan/psk/v1")`.
pub fn psk(keyring: &Keyring, version: u32) -> Result<Zeroizing<[u8; 32]>> {
    let key = keyring
        .key(version)
        .ok_or_else(|| Error::InvalidData(format!("no account key version {version}")))?;
    Ok(psk_from_key(key))
}

pub fn psk_from_key(account_key: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(None, account_key)
        .expand(PSK_INFO, out.as_mut())
        .expect("32 bytes is a valid HKDF length");
    out
}

/// The discovery tag of a UTC date (`YYYY-MM-DD`): the first 8 bytes of
/// `HMAC-SHA256(accountKey, "open-notes/lan/discovery/v1\n" + date)` as lower-case hex.
pub fn discovery_tag(account_key: &[u8], date: &str) -> String {
    let mut mac = <hmac::Hmac<Sha256> as KeyInit>::new_from_slice(account_key)
        .expect("HMAC takes keys of any length");
    mac.update(DISCOVERY_PREFIX.as_bytes());
    mac.update(date.as_bytes());
    mac.finalize().into_bytes()[..8]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// The tags a device accepts at `now_ms`: today's and yesterday's (UTC). The first one is the
/// one it announces.
pub fn accepted_tags(keyring: &Keyring, now_ms: i64) -> [String; 2] {
    let key = keyring.current_key();
    let day = now_ms.div_euclid(86_400_000);
    [
        discovery_tag(key, &utc_date(day)),
        discovery_tag(key, &utc_date(day - 1)),
    ]
}

/// `YYYY-MM-DD` of a day number since 1970-01-01 (proleptic Gregorian calendar).
pub fn utc_date(days_since_epoch: i64) -> String {
    // Howard Hinnant's civil_from_days.
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}")
}

/// The 19 preamble bytes for a key version (also the Noise prologue).
pub fn preamble(key_version: u32) -> [u8; PREAMBLE_LEN] {
    let mut out = [0u8; PREAMBLE_LEN];
    out[..15].copy_from_slice(PREAMBLE_MAGIC);
    out[15..].copy_from_slice(&key_version.to_be_bytes());
    out
}

/// The key version of a received preamble, `None` if it is not an Open Notes LAN connection.
pub fn read_preamble(bytes: &[u8; PREAMBLE_LEN]) -> Option<u32> {
    (&bytes[..15] == PREAMBLE_MAGIC)
        .then(|| u32::from_be_bytes(bytes[15..].try_into().expect("4 bytes")))
}

/// Whether a device with key `own` is the host for a peer with key `other` (the higher public
/// key, compared as unsigned bytes, is the host).
pub fn is_host(own: &[u8; 32], other: &[u8; 32]) -> bool {
    own > other
}

/// A JSON message between peers (spec/SYNC.md, "Connection"). Unknown types read as
/// [`LanMessage::Unknown`] and are ignored.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "type",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
pub enum LanMessage {
    Hello {
        protocol: u32,
        name: String,
        key_version: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        group: Option<Value>,
    },
    Pull {
        id: u64,
        after: i64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        limit: Option<u32>,
    },
    Records {
        id: u64,
        envelopes: Vec<Envelope>,
        seq: i64,
        #[serde(default)]
        more: bool,
        key_version: u32,
    },
    Push {
        id: u64,
        envelopes: Vec<Envelope>,
    },
    Pushed {
        id: u64,
        results: Vec<PushResult>,
        seq: i64,
    },
    /// Followed by the blob's bytes in binary messages.
    BlobPut {
        id: u64,
        blob_id: String,
        size: u64,
    },
    BlobGet {
        id: u64,
        blob_id: String,
    },
    /// Answer to `blobGet`, followed by the bytes in binary messages.
    Blob {
        id: u64,
        size: u64,
    },
    Seq {
        seq: i64,
    },
    Group {
        group: Value,
    },
    Ok {
        id: u64,
    },
    Error {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        id: Option<u64>,
        error: String,
        #[serde(default)]
        message: String,
    },
    #[serde(other)]
    Unknown,
}

impl LanMessage {
    /// The request id of a response, if it has one.
    pub fn response_id(&self) -> Option<u64> {
        match self {
            LanMessage::Records { id, .. }
            | LanMessage::Pushed { id, .. }
            | LanMessage::Blob { id, .. }
            | LanMessage::Ok { id } => Some(*id),
            LanMessage::Error { id, .. } => *id,
            _ => None,
        }
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("serializable")
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<LanMessage> {
        serde_json::from_slice(bytes).map_err(|e| Error::InvalidData(format!("LAN message: {e}")))
    }
}

/// Error codes only the LAN uses (the others are the server's, `protocol::error_code`).
pub mod lan_error {
    /// The connecting device is not (any more) in the group.
    pub const REMOVED: &str = "removed";
    /// The requested blob is not on this device.
    pub const NOT_FOUND: &str = "not_found";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(utc_date(0), "1970-01-01");
        assert_eq!(utc_date(-1), "1969-12-31");
        assert_eq!(utc_date(11_016), "2000-02-29");
        assert_eq!(utc_date(20_762), "2026-11-05");
    }

    #[test]
    fn preamble_round_trip() {
        let p = preamble(7);
        assert_eq!(&p[..15], b"opennotes-lan/1");
        assert_eq!(read_preamble(&p), Some(7));
        let mut wrong = p;
        wrong[0] = b'x';
        assert_eq!(read_preamble(&wrong), None);
    }

    #[test]
    fn roles() {
        let (a, b) = ([1u8; 32], [2u8; 32]);
        assert!(is_host(&b, &a));
        assert!(!is_host(&a, &b));
    }

    #[test]
    fn messages() {
        let m = LanMessage::Pull {
            id: 3,
            after: 10,
            limit: None,
        };
        let json = String::from_utf8(m.to_bytes()).unwrap();
        assert_eq!(json, r#"{"type":"pull","id":3,"after":10}"#);
        assert_eq!(LanMessage::from_bytes(json.as_bytes()).unwrap(), m);
        let blob = LanMessage::BlobGet {
            id: 1,
            blob_id: "x".into(),
        };
        assert_eq!(
            String::from_utf8(blob.to_bytes()).unwrap(),
            r#"{"type":"blobGet","id":1,"blobId":"x"}"#
        );
        assert_eq!(
            LanMessage::from_bytes(br#"{"type":"presence","x":1}"#).unwrap(),
            LanMessage::Unknown
        );
    }
}
