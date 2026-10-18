use std::path::Path;

use crate::{Result, core};
use core::crypto as c;

/// The data key protected by a password; see spec/CRYPTO.md.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PasswordWrappedKey {
    pub kdf: String,
    pub iterations: i32,
    pub salt: String,
    pub wrapped_key: String,
    pub hint: Option<String>,
}

impl From<c::PasswordWrappedKey> for PasswordWrappedKey {
    fn from(k: c::PasswordWrappedKey) -> Self {
        PasswordWrappedKey {
            kdf: k.kdf,
            iterations: k.iterations,
            salt: k.salt,
            wrapped_key: k.wrapped_key,
            hint: k.hint,
        }
    }
}

impl From<PasswordWrappedKey> for c::PasswordWrappedKey {
    fn from(k: PasswordWrappedKey) -> Self {
        c::PasswordWrappedKey {
            kdf: k.kdf,
            iterations: k.iterations,
            salt: k.salt,
            wrapped_key: k.wrapped_key,
            hint: k.hint,
        }
    }
}

/// A new random 256 bit data key.
#[uniffi::export]
pub fn generate_data_key() -> Vec<u8> {
    c::generate_data_key().to_vec()
}

#[uniffi::export]
pub fn random_bytes(length: u32) -> Vec<u8> {
    c::random_bytes(length as usize)
}

/// AES-256-GCM with a fresh nonce: returns `nonce || ciphertext || tag`.
#[uniffi::export]
pub fn encrypt(key: Vec<u8>, plaintext: Vec<u8>, aad: Vec<u8>) -> Result<Vec<u8>> {
    Ok(c::encrypt(&key, &plaintext, &aad)?)
}

#[uniffi::export]
pub fn decrypt(key: Vec<u8>, blob: Vec<u8>, aad: Vec<u8>) -> Result<Vec<u8>> {
    Ok(c::decrypt(&key, &blob, &aad)?)
}

/// Encrypts a file into another (streaming, atomic).
#[uniffi::export]
pub fn encrypt_file(key: Vec<u8>, source: String, target: String) -> Result<()> {
    Ok(c::encrypt_file(
        &key,
        Path::new(&source),
        Path::new(&target),
    )?)
}

/// Decrypts a file into another (streaming, atomic; nothing is left behind on failure).
#[uniffi::export]
pub fn decrypt_file(key: Vec<u8>, source: String, target: String) -> Result<()> {
    Ok(c::decrypt_file(
        &key,
        Path::new(&source),
        Path::new(&target),
    )?)
}

/// Iterations used for new password-wrapped keys.
#[uniffi::export]
pub fn default_password_iterations() -> u32 {
    c::DEFAULT_ITERATIONS
}

#[uniffi::export]
pub fn wrap_key_with_password(
    data_key: Vec<u8>,
    password: String,
    iterations: u32,
    hint: Option<String>,
) -> Result<PasswordWrappedKey> {
    Ok(c::wrap_key_with_password(&data_key, &password, iterations, hint.as_deref())?.into())
}

/// Recovers the data key; fails with `WrongKeyOrCorrupted` for a wrong password.
#[uniffi::export]
pub fn unwrap_key_with_password(wrapped: PasswordWrappedKey, password: String) -> Result<Vec<u8>> {
    Ok(c::unwrap_key_with_password(&wrapped.into(), &password)?.to_vec())
}

/// PBKDF2-HMAC-SHA256 of the UTF-8 password → 256 bit key. Only needed for legacy locked notes;
/// new code uses [`wrap_key_with_password`] / [`unwrap_key_with_password`].
#[uniffi::export]
pub fn derive_key_pbkdf2(password: String, salt: Vec<u8>, iterations: u32) -> Result<Vec<u8>> {
    Ok(c::derive_key_pbkdf2(&password, &salt, iterations)?.to_vec())
}

/// Whether `prefix` (the first bytes of a file, at least 27) starts an encrypted backup.
#[uniffi::export]
pub fn is_encrypted_backup(prefix: Vec<u8>) -> bool {
    c::is_encrypted_backup(&prefix)
}

/// Number of bytes [`is_encrypted_backup`] needs.
#[uniffi::export]
pub fn encrypted_backup_magic_length() -> u32 {
    c::ENCRYPTED_BACKUP_MAGIC.len() as u32
}
