//! Envelopes and blobs (spec/SYNC.md, "Encrypted envelope").
//!
//! `ciphertext = nonce || AES-256-GCM(accountKey, encodingByte || recordJson, aad) || tag`, with
//! type, id, kind and revision bound as associated data.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_core::crypto;

use crate::keys::decode_base64;
use crate::protocol::Envelope;
use crate::{Error, Result};

pub const KIND_SNAPSHOT: &str = "snapshot";
/// Reserved for block deltas (spec/SYNC.md, "Future: block deltas"); not used by v1.
pub const KIND_DELTA: &str = "delta";

/// Payload encoding: UTF-8 JSON.
pub const ENCODING_JSON: u8 = 0;
/// Payload encoding reserved for zstd-compressed JSON (not used by v1).
pub const ENCODING_ZSTD_JSON: u8 = 1;

pub fn associated_data(record_type: &str, id: &str, kind: &str, revision: i64) -> Vec<u8> {
    format!("open-notes/envelope/v1\n{record_type}\n{id}\n{kind}\n{revision}").into_bytes()
}

pub fn blob_associated_data(id: &str) -> Vec<u8> {
    format!("open-notes/blob/v1\n{id}").into_bytes()
}

/// What a client needs to build a snapshot envelope.
pub struct SnapshotInput<'a> {
    pub record_type: &'a str,
    pub id: &'a str,
    /// The server revision this change is based on (0 = new record).
    pub base_revision: i64,
    pub deleted: bool,
    /// Copied to the envelope so the server can delete the record then (clips).
    pub expires_at: Option<i64>,
    /// The record as FORMAT.md JSON.
    pub record_json: &'a str,
}

fn payload(record_json: &str) -> Vec<u8> {
    let mut payload = Vec::with_capacity(record_json.len() + 1);
    payload.push(ENCODING_JSON);
    payload.extend_from_slice(record_json.as_bytes());
    payload
}

/// Seals a snapshot for a push request (`revision = base_revision + 1`).
pub fn seal_snapshot(account_key: &[u8], input: &SnapshotInput) -> Result<Envelope> {
    seal_snapshot_with(input, |aad, payload| {
        crypto::encrypt(account_key, payload, aad)
    })
}

/// Like [`seal_snapshot`] with a fixed nonce. Only for test vectors.
pub fn seal_snapshot_with_nonce(
    account_key: &[u8],
    nonce: &[u8],
    input: &SnapshotInput,
) -> Result<Envelope> {
    seal_snapshot_with(input, |aad, payload| {
        crypto::encrypt_with_nonce(account_key, nonce, payload, aad)
    })
}

fn seal_snapshot_with(
    input: &SnapshotInput,
    encrypt: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>>,
) -> Result<Envelope> {
    let revision = input.base_revision + 1;
    let aad = associated_data(input.record_type, input.id, KIND_SNAPSHOT, revision);
    let sealed = encrypt(&aad, &payload(input.record_json))?;
    Ok(Envelope {
        record_type: input.record_type.to_owned(),
        id: input.id.to_owned(),
        kind: KIND_SNAPSHOT.into(),
        revision,
        base_revision: Some(input.base_revision),
        server_seq: None,
        deleted: input.deleted,
        expires_at: input.expires_at,
        ciphertext: BASE64.encode(sealed),
    })
}

/// Decrypts an envelope and returns the record JSON. Fails with
/// [`Error::WrongKeyOrCorrupted`] if it was modified or moved, and with [`Error::Unsupported`]
/// for kinds or encodings this version cannot read (keep such envelopes for later).
pub fn open_envelope(account_key: &[u8], envelope: &Envelope) -> Result<String> {
    let aad = associated_data(
        &envelope.record_type,
        &envelope.id,
        &envelope.kind,
        envelope.revision,
    );
    let blob = decode_base64(&envelope.ciphertext, "ciphertext")?;
    let payload = crypto::decrypt(account_key, &blob, &aad)?;
    if envelope.kind != KIND_SNAPSHOT {
        return Err(Error::Unsupported(format!(
            "envelope kind '{}'",
            envelope.kind
        )));
    }
    match payload.split_first() {
        Some((&ENCODING_JSON, json)) => String::from_utf8(json.to_vec())
            .map_err(|_| Error::InvalidData("envelope payload is not UTF-8".into())),
        Some((encoding, _)) => Err(Error::Unsupported(format!(
            "envelope payload encoding {encoding}"
        ))),
        None => Err(Error::InvalidData("empty envelope payload".into())),
    }
}

/// Encrypts attachment bytes for upload.
pub fn seal_blob(account_key: &[u8], attachment_id: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    crypto::encrypt(account_key, bytes, &blob_associated_data(attachment_id))
}

/// Decrypts a downloaded blob.
pub fn open_blob(account_key: &[u8], attachment_id: &str, blob: &[u8]) -> Result<Vec<u8>> {
    crypto::decrypt(account_key, blob, &blob_associated_data(attachment_id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_binding() {
        let key = crypto::generate_data_key();
        let sealed = seal_snapshot(
            &key,
            &SnapshotInput {
                record_type: "folder",
                id: "f1",
                base_revision: 4,
                deleted: false,
                expires_at: None,
                record_json: r#"{"id":"f1","name":"Work"}"#,
            },
        )
        .unwrap();
        assert_eq!(sealed.revision, 5);
        assert_eq!(sealed.base_revision, Some(4));
        assert_eq!(
            open_envelope(&key, &sealed).unwrap(),
            r#"{"id":"f1","name":"Work"}"#
        );
        let mut moved = sealed.clone();
        moved.id = "f2".into();
        assert!(matches!(
            open_envelope(&key, &moved),
            Err(Error::WrongKeyOrCorrupted)
        ));
        let mut replayed = sealed;
        replayed.revision = 7;
        assert!(matches!(
            open_envelope(&key, &replayed),
            Err(Error::WrongKeyOrCorrupted)
        ));
    }

    #[test]
    fn blobs_are_bound_to_their_id() {
        let key = crypto::generate_data_key();
        let blob = seal_blob(&key, "a1", b"png").unwrap();
        assert_eq!(open_blob(&key, "a1", &blob).unwrap(), b"png");
        assert!(open_blob(&key, "a2", &blob).is_err());
    }
}
