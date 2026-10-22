//! Envelopes and blobs (spec/SYNC.md, "Encrypted envelope").
//!
//! `ciphertext = nonce || AES-256-GCM(accountKey[keyVersion], encodingByte || recordJson, aad) || tag`,
//! with type, id, kind, revision and key version bound as associated data. Blobs carry their key
//! version in front.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_core::crypto;

use crate::keys::{Keyring, decode_base64};
use crate::protocol::Envelope;
use crate::{Error, Result};

pub const KIND_SNAPSHOT: &str = "snapshot";
/// Reserved for block deltas (spec/SYNC.md, "Future: block deltas"); not used by v1.
pub const KIND_DELTA: &str = "delta";

/// Payload encoding: UTF-8 JSON.
pub const ENCODING_JSON: u8 = 0;
/// Payload encoding: zstd-compressed UTF-8 JSON (spec/SYNC.md, "Compression").
pub const ENCODING_ZSTD_JSON: u8 = 1;
/// Payloads with more JSON bytes than this are compressed if that makes them smaller.
pub const COMPRESS_ABOVE_BYTES: usize = 1024;
/// The most a compressed payload may unpack to; readers stop there (no decompression bombs).
pub const MAX_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

pub fn associated_data(
    record_type: &str,
    id: &str,
    kind: &str,
    revision: i64,
    key_version: u32,
) -> Vec<u8> {
    format!("open-notes/envelope/v2\n{record_type}\n{id}\n{kind}\n{revision}\n{key_version}")
        .into_bytes()
}

pub fn blob_associated_data(id: &str, key_version: u32) -> Vec<u8> {
    format!("open-notes/blob/v2\n{id}\n{key_version}").into_bytes()
}

fn missing_key(version: u32) -> Error {
    Error::Unsupported(format!(
        "account key version {version} is not on this device"
    ))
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

/// The encoding byte and the content: zstd-compressed JSON when that is smaller, else the JSON.
pub fn payload(record_json: &str) -> Vec<u8> {
    if record_json.len() > COMPRESS_ABOVE_BYTES {
        let compressed = ruzstd::encoding::compress_to_vec(
            record_json.as_bytes(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        if compressed.len() < record_json.len() {
            let mut payload = Vec::with_capacity(compressed.len() + 1);
            payload.push(ENCODING_ZSTD_JSON);
            payload.extend_from_slice(&compressed);
            return payload;
        }
    }
    let mut payload = Vec::with_capacity(record_json.len() + 1);
    payload.push(ENCODING_JSON);
    payload.extend_from_slice(record_json.as_bytes());
    payload
}

fn decompress(data: &[u8]) -> Result<Vec<u8>> {
    use std::io::Read;
    let bad = |e: &dyn std::fmt::Display| Error::InvalidData(format!("compressed payload: {e}"));
    let decoder = ruzstd::decoding::StreamingDecoder::new(data).map_err(|e| bad(&e))?;
    let mut out = Vec::new();
    decoder
        .take(MAX_DECOMPRESSED_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| bad(&e))?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err(Error::InvalidData(
            "compressed payload unpacks to more than 64 MiB".into(),
        ));
    }
    Ok(out)
}

/// The record JSON of a decrypted payload.
pub fn read_payload(payload: &[u8]) -> Result<String> {
    let utf8 = |bytes: Vec<u8>| {
        String::from_utf8(bytes)
            .map_err(|_| Error::InvalidData("envelope payload is not UTF-8".into()))
    };
    match payload.split_first() {
        Some((&ENCODING_JSON, json)) => utf8(json.to_vec()),
        Some((&ENCODING_ZSTD_JSON, data)) => utf8(decompress(data)?),
        Some((encoding, _)) => Err(Error::Unsupported(format!(
            "envelope payload encoding {encoding}"
        ))),
        None => Err(Error::InvalidData("empty envelope payload".into())),
    }
}

/// Seals a snapshot for a push request (`revision = base_revision + 1`) with the current key.
pub fn seal_snapshot(keyring: &Keyring, input: &SnapshotInput) -> Result<Envelope> {
    let key = keyring.current_key();
    seal_snapshot_with(keyring.current_version(), input, |aad, payload| {
        crypto::encrypt(key, payload, aad)
    })
}

/// Like [`seal_snapshot`] with a given key and nonce. Only for test vectors.
pub fn seal_snapshot_with_nonce(
    account_key: &[u8],
    key_version: u32,
    nonce: &[u8],
    input: &SnapshotInput,
) -> Result<Envelope> {
    seal_snapshot_with(key_version, input, |aad, payload| {
        crypto::encrypt_with_nonce(account_key, nonce, payload, aad)
    })
}

fn seal_snapshot_with(
    key_version: u32,
    input: &SnapshotInput,
    encrypt: impl FnOnce(&[u8], &[u8]) -> Result<Vec<u8>>,
) -> Result<Envelope> {
    let revision = input.base_revision + 1;
    let aad = associated_data(
        input.record_type,
        input.id,
        KIND_SNAPSHOT,
        revision,
        key_version,
    );
    let sealed = encrypt(&aad, &payload(input.record_json))?;
    Ok(Envelope {
        record_type: input.record_type.to_owned(),
        id: input.id.to_owned(),
        kind: KIND_SNAPSHOT.into(),
        revision,
        key_version,
        base_revision: Some(input.base_revision),
        server_seq: None,
        deleted: input.deleted,
        expires_at: input.expires_at,
        ciphertext: BASE64.encode(sealed),
    })
}

/// Decrypts an envelope and returns the record JSON. Fails with
/// [`Error::WrongKeyOrCorrupted`] if it was modified or moved, and with [`Error::Unsupported`]
/// for kinds, encodings or key versions this device cannot read (keep such envelopes for later).
pub fn open_envelope(keyring: &Keyring, envelope: &Envelope) -> Result<String> {
    let key = keyring
        .key(envelope.key_version)
        .ok_or_else(|| missing_key(envelope.key_version))?;
    open_envelope_with(key, envelope)
}

/// [`open_envelope`] with the key of the envelope's version.
pub fn open_envelope_with(account_key: &[u8], envelope: &Envelope) -> Result<String> {
    let aad = associated_data(
        &envelope.record_type,
        &envelope.id,
        &envelope.kind,
        envelope.revision,
        envelope.key_version,
    );
    let blob = decode_base64(&envelope.ciphertext, "ciphertext")?;
    let payload = crypto::decrypt(account_key, &blob, &aad)?;
    if envelope.kind != KIND_SNAPSHOT {
        return Err(Error::Unsupported(format!(
            "envelope kind '{}'",
            envelope.kind
        )));
    }
    read_payload(&payload)
}

/// Encrypts attachment bytes for upload with the current key.
pub fn seal_blob(keyring: &Keyring, attachment_id: &str, bytes: &[u8]) -> Result<Vec<u8>> {
    let version = keyring.current_version();
    let sealed = crypto::encrypt(
        keyring.current_key(),
        bytes,
        &blob_associated_data(attachment_id, version),
    )?;
    let mut blob = Vec::with_capacity(sealed.len() + 4);
    blob.extend_from_slice(&version.to_be_bytes());
    blob.extend_from_slice(&sealed);
    Ok(blob)
}

/// The key version a blob was sealed with (its first 4 bytes).
pub fn blob_key_version(blob: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(blob.get(..4)?.try_into().ok()?))
}

/// Decrypts a downloaded blob.
pub fn open_blob(keyring: &Keyring, attachment_id: &str, blob: &[u8]) -> Result<Vec<u8>> {
    let version = blob_key_version(blob).ok_or(Error::WrongKeyOrCorrupted)?;
    let key = keyring.key(version).ok_or_else(|| missing_key(version))?;
    crypto::decrypt(
        key,
        &blob[4..],
        &blob_associated_data(attachment_id, version),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_binding() {
        let key = Keyring::generate();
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
        let mut replayed = sealed.clone();
        replayed.revision = 7;
        assert!(matches!(
            open_envelope(&key, &replayed),
            Err(Error::WrongKeyOrCorrupted)
        ));
        // Envelopes of a key this device doesn't have yet are kept, not dropped.
        let rotated = key.with_new_key();
        let newer = seal_snapshot(
            &rotated,
            &SnapshotInput {
                record_type: "folder",
                id: "f1",
                base_revision: 5,
                deleted: false,
                expires_at: None,
                record_json: "{}",
            },
        )
        .unwrap();
        assert_eq!(newer.key_version, 2);
        assert!(matches!(
            open_envelope(&key, &newer),
            Err(Error::Unsupported(_))
        ));
        assert_eq!(
            open_envelope(&rotated, &sealed).unwrap(),
            r#"{"id":"f1","name":"Work"}"#
        );
    }

    #[test]
    fn large_payloads_are_compressed() {
        let key = Keyring::generate();
        let small = r#"{"id":"n1","text":"short"}"#;
        assert_eq!(payload(small)[0], ENCODING_JSON);
        let long = format!(
            r#"{{"id":"n1","text":"{}"}}"#,
            "groceries and more ".repeat(400)
        );
        let packed = payload(&long);
        assert_eq!(packed[0], ENCODING_ZSTD_JSON);
        assert!(
            packed.len() * 4 < long.len(),
            "{} vs {}",
            packed.len(),
            long.len()
        );
        assert_eq!(read_payload(&packed).unwrap(), long);
        let sealed = seal_snapshot(
            &key,
            &SnapshotInput {
                record_type: "note",
                id: "n1",
                base_revision: 0,
                deleted: false,
                expires_at: None,
                record_json: &long,
            },
        )
        .unwrap();
        assert!(sealed.ciphertext.len() < long.len() / 2);
        assert_eq!(open_envelope(&key, &sealed).unwrap(), long);
        // Garbage behind the compression byte is invalid, not a crash.
        assert!(read_payload(&[ENCODING_ZSTD_JSON, 1, 2, 3]).is_err());
    }

    #[test]
    fn blobs_are_bound_to_their_id() {
        let key = Keyring::generate();
        let blob = seal_blob(&key, "a1", b"png").unwrap();
        assert_eq!(blob_key_version(&blob), Some(1));
        assert_eq!(open_blob(&key, "a1", &blob).unwrap(), b"png");
        assert!(open_blob(&key, "a2", &blob).is_err());
        let mut moved = blob.clone();
        moved[3] = 2;
        assert!(open_blob(&key.with_new_key(), "a1", &moved).is_err());
    }
}
