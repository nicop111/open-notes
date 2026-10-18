//! Encryption (spec/CRYPTO.md).
//!
//! - AES-256-GCM blobs: `nonce (12) || ciphertext || tag (16)`, optional associated data.
//! - PBKDF2-HMAC-SHA256 password keys and the password-wrapped data key object.
//! - The encrypted backup container (`.onbackup`).

use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::error::{Error, Result};

pub const KEY_BYTES: usize = 32;
pub const NONCE_BYTES: usize = 12;
pub const TAG_BYTES: usize = 16;
pub const SALT_BYTES: usize = 16;
pub const KDF_PBKDF2_SHA256: &str = "pbkdf2-sha256";
/// Iterations used for new password-wrapped keys.
pub const DEFAULT_ITERATIONS: u32 = 210_000;

pub fn random_bytes(len: usize) -> Vec<u8> {
    let mut bytes = vec![0u8; len];
    getrandom::getrandom(&mut bytes).expect("system random number generator unavailable");
    bytes
}

/// A new random 256 bit data key.
pub fn generate_data_key() -> Zeroizing<Vec<u8>> {
    Zeroizing::new(random_bytes(KEY_BYTES))
}

fn cipher(key: &[u8]) -> Result<Aes256Gcm> {
    Aes256Gcm::new_from_slice(key).map_err(|_| {
        Error::InvalidData(format!("key must be {KEY_BYTES} bytes, got {}", key.len()))
    })
}

/// Encrypts with a fresh random nonce. Returns `nonce || ciphertext || tag`.
pub fn encrypt(key: &[u8], plaintext: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    encrypt_with_nonce(key, &random_bytes(NONCE_BYTES), plaintext, aad)
}

/// Encrypts with the given nonce. Only for test vectors – never reuse a nonce with the same key.
pub fn encrypt_with_nonce(
    key: &[u8],
    nonce: &[u8],
    plaintext: &[u8],
    aad: &[u8],
) -> Result<Vec<u8>> {
    if nonce.len() != NONCE_BYTES {
        return Err(Error::InvalidData(format!(
            "nonce must be {NONCE_BYTES} bytes"
        )));
    }
    let sealed = cipher(key)?
        .encrypt(
            Nonce::from_slice(nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| Error::InvalidData("encryption failed".into()))?;
    let mut out = Vec::with_capacity(NONCE_BYTES + sealed.len());
    out.extend_from_slice(nonce);
    out.extend_from_slice(&sealed);
    Ok(out)
}

/// Decrypts `nonce || ciphertext || tag`.
pub fn decrypt(key: &[u8], blob: &[u8], aad: &[u8]) -> Result<Vec<u8>> {
    if blob.len() < NONCE_BYTES + TAG_BYTES {
        return Err(Error::WrongKeyOrCorrupted);
    }
    let (nonce, sealed) = blob.split_at(NONCE_BYTES);
    cipher(key)?
        .decrypt(Nonce::from_slice(nonce), Payload { msg: sealed, aad })
        .map_err(|_| Error::WrongKeyOrCorrupted)
}

/// PBKDF2-HMAC-SHA256 of the UTF-8 password → 256 bit key.
pub fn derive_key_pbkdf2(
    password: &str,
    salt: &[u8],
    iterations: u32,
) -> Result<Zeroizing<[u8; KEY_BYTES]>> {
    if iterations == 0 {
        return Err(Error::InvalidData("iterations must be positive".into()));
    }
    let mut key = Zeroizing::new([0u8; KEY_BYTES]);
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(password.as_bytes(), salt, iterations, key.as_mut());
    Ok(key)
}

fn default_kdf() -> String {
    KDF_PBKDF2_SHA256.into()
}

/// The data key protected by a password-derived key. Found as `password` in the key file and as
/// `key` in encrypted backups; the only copy of the data key usable on other devices.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PasswordWrappedKey {
    #[serde(default = "default_kdf")]
    pub kdf: String,
    pub iterations: i32,
    /// Base64 salt.
    pub salt: String,
    /// Base64 `nonce || AES-256-GCM(passwordKey, dataKey) || tag`.
    pub wrapped_key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

fn decode_base64(value: &str, field: &str) -> Result<Vec<u8>> {
    BASE64
        .decode(value)
        .map_err(|_| Error::InvalidData(format!("{field} is not valid Base64")))
}

/// Wraps `data_key` with a key derived from `password` (fresh salt and nonce).
pub fn wrap_key_with_password(
    data_key: &[u8],
    password: &str,
    iterations: u32,
    hint: Option<&str>,
) -> Result<PasswordWrappedKey> {
    let salt = random_bytes(SALT_BYTES);
    let password_key = derive_key_pbkdf2(password, &salt, iterations)?;
    Ok(PasswordWrappedKey {
        kdf: KDF_PBKDF2_SHA256.into(),
        iterations: i32::try_from(iterations)
            .map_err(|_| Error::InvalidData("too many iterations".into()))?,
        salt: BASE64.encode(&salt),
        wrapped_key: BASE64.encode(encrypt(password_key.as_ref(), data_key, &[])?),
        hint: hint
            .map(crate::text::trim)
            .filter(|h| !h.is_empty())
            .map(str::to_owned),
    })
}

/// Recovers the data key. Fails with [`Error::WrongKeyOrCorrupted`] for a wrong password.
pub fn unwrap_key_with_password(
    wrapped: &PasswordWrappedKey,
    password: &str,
) -> Result<Zeroizing<Vec<u8>>> {
    if wrapped.kdf != KDF_PBKDF2_SHA256 {
        return Err(Error::Unsupported(format!(
            "key derivation '{}'",
            wrapped.kdf
        )));
    }
    let iterations = u32::try_from(wrapped.iterations)
        .map_err(|_| Error::InvalidData("negative iterations".into()))?;
    let salt = decode_base64(&wrapped.salt, "salt")?;
    let password_key = derive_key_pbkdf2(password, &salt, iterations)?;
    let blob = decode_base64(&wrapped.wrapped_key, "wrappedKey")?;
    Ok(Zeroizing::new(decrypt(password_key.as_ref(), &blob, &[])?))
}

/// First line of an encrypted backup file.
pub const ENCRYPTED_BACKUP_MAGIC: &[u8] = b"OPENNOTES-ENCRYPTED-BACKUP\n";
pub const ENCRYPTED_BACKUP_FORMAT: &str = "open-notes-encrypted-backup";
pub const ENCRYPTED_BACKUP_VERSION: i32 = 1;

fn encrypted_backup_format() -> String {
    ENCRYPTED_BACKUP_FORMAT.into()
}

fn one() -> i32 {
    1
}

/// Second line of an encrypted backup file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EncryptedBackupHeader {
    #[serde(default = "encrypted_backup_format")]
    pub format: String,
    #[serde(default = "one")]
    pub version: i32,
    pub key: PasswordWrappedKey,
}

/// Whether `bytes` (at least the first 27 bytes of a file) start an encrypted backup.
pub fn is_encrypted_backup(bytes: &[u8]) -> bool {
    bytes.starts_with(ENCRYPTED_BACKUP_MAGIC)
}

/// The magic and header lines that start an encrypted backup.
pub fn backup_preamble(key: &PasswordWrappedKey) -> Result<Vec<u8>> {
    let header = EncryptedBackupHeader {
        format: ENCRYPTED_BACKUP_FORMAT.into(),
        version: ENCRYPTED_BACKUP_VERSION,
        key: key.clone(),
    };
    let mut out = ENCRYPTED_BACKUP_MAGIC.to_vec();
    out.extend_from_slice(serde_json::to_string(&header)?.as_bytes());
    out.push(b'\n');
    Ok(out)
}

/// Builds an encrypted backup from a plain backup zip: magic line, header line, then
/// `nonce || AES-256-GCM(dataKey, zip) || tag`.
pub fn seal_backup(plain_zip: &[u8], data_key: &[u8], key: &PasswordWrappedKey) -> Result<Vec<u8>> {
    let mut out = backup_preamble(key)?;
    out.extend_from_slice(&encrypt(data_key, plain_zip, &[])?);
    Ok(out)
}

/// Reads the header of an encrypted backup; returns it with the offset of the encrypted body.
pub fn read_backup_header(bytes: &[u8]) -> Result<(EncryptedBackupHeader, usize)> {
    let mut reader = bytes;
    let header = read_backup_header_from(&mut reader)?;
    Ok((header, bytes.len() - reader.len()))
}

/// Decrypts an encrypted backup with its password; returns the plain backup zip.
pub fn open_backup(bytes: &[u8], password: &str) -> Result<Vec<u8>> {
    let (header, offset) = read_backup_header(bytes)?;
    let data_key = unwrap_key_with_password(&header.key, password)?;
    decrypt(&data_key, &bytes[offset..], &[])
}

/// Decrypts an encrypted backup with an already known data key.
pub fn open_backup_with_key(bytes: &[u8], data_key: &[u8]) -> Result<Vec<u8>> {
    let (_, offset) = read_backup_header(bytes)?;
    decrypt(data_key, &bytes[offset..], &[])
}

/// Encrypts the file at `source` into `target` (streaming; written atomically).
#[cfg(feature = "fs")]
pub fn encrypt_file(key: &[u8], source: &std::path::Path, target: &std::path::Path) -> Result<()> {
    let mut input = std::io::BufReader::new(std::fs::File::open(source)?);
    write_atomically(target, |out| {
        crate::gcm_stream::encrypt_stream(key, &[], &mut input, out)
    })
}

/// Decrypts the file at `source` into `target` (streaming; written atomically, so `target` is
/// never left with unauthenticated content).
#[cfg(feature = "fs")]
pub fn decrypt_file(key: &[u8], source: &std::path::Path, target: &std::path::Path) -> Result<()> {
    let mut input = std::io::BufReader::new(std::fs::File::open(source)?);
    write_atomically(target, |out| {
        crate::gcm_stream::decrypt_stream(key, &[], &mut input, out)
    })
}

/// Writes `target` via a temporary file next to it, which is removed if `write` fails.
#[cfg(feature = "fs")]
pub(crate) fn write_atomically(
    target: &std::path::Path,
    write: impl FnOnce(&mut dyn std::io::Write) -> Result<()>,
) -> Result<()> {
    use std::io::Write;
    let mut temp = target.as_os_str().to_owned();
    temp.push(".tmp");
    let temp = std::path::PathBuf::from(temp);
    let result = (|| {
        let mut out = std::io::BufWriter::new(std::fs::File::create(&temp)?);
        write(&mut out)?;
        out.flush()?;
        out.into_inner()
            .map_err(|e| Error::Io(e.to_string()))?
            .sync_all()?;
        std::fs::rename(&temp, target)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    result
}

/// Reads the magic and header lines of an encrypted backup from `input`, leaving it positioned
/// at the encrypted body.
pub fn read_backup_header_from(input: &mut dyn std::io::BufRead) -> Result<EncryptedBackupHeader> {
    let mut magic = vec![0u8; ENCRYPTED_BACKUP_MAGIC.len()];
    input
        .read_exact(&mut magic)
        .map_err(|_| Error::InvalidData("not an encrypted Open Notes backup".into()))?;
    if magic != ENCRYPTED_BACKUP_MAGIC {
        return Err(Error::InvalidData(
            "not an encrypted Open Notes backup".into(),
        ));
    }
    let mut line = Vec::new();
    input.read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return Err(Error::InvalidData("missing backup header".into()));
    }
    let header: EncryptedBackupHeader = serde_json::from_slice(&line)?;
    if header.version > ENCRYPTED_BACKUP_VERSION {
        return Err(Error::Unsupported(
            "backup was created by a newer version".into(),
        ));
    }
    Ok(header)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_detects_tampering() {
        let key = generate_data_key();
        let mut blob = encrypt(&key, b"secret note", b"note:1").unwrap();
        assert_eq!(decrypt(&key, &blob, b"note:1").unwrap(), b"secret note");
        assert!(matches!(
            decrypt(&key, &blob, b"note:2"),
            Err(Error::WrongKeyOrCorrupted)
        ));
        *blob.last_mut().unwrap() ^= 1;
        assert!(matches!(
            decrypt(&key, &blob, b"note:1"),
            Err(Error::WrongKeyOrCorrupted)
        ));
    }

    #[test]
    fn password_wrap_and_backup() {
        let key = generate_data_key();
        let wrapped = wrap_key_with_password(&key, "pw", 1000, Some("  ")).unwrap();
        assert_eq!(wrapped.hint, None);
        assert_eq!(*unwrap_key_with_password(&wrapped, "pw").unwrap(), *key);
        assert!(matches!(
            unwrap_key_with_password(&wrapped, "nope"),
            Err(Error::WrongKeyOrCorrupted)
        ));
        let sealed = seal_backup(b"zip bytes", &key, &wrapped).unwrap();
        assert!(is_encrypted_backup(&sealed));
        assert_eq!(open_backup(&sealed, "pw").unwrap(), b"zip bytes");
        assert_eq!(open_backup_with_key(&sealed, &key).unwrap(), b"zip bytes");
    }
}
