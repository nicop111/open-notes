//! Tokens, auth key hashes, invite codes and the failed-login limiter.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use argon2::password_hash::phc::PasswordHash;
use argon2::password_hash::{PasswordHasher, PasswordVerifier};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hmac::{KeyInit, Mac};
use opennotes_core::crypto::random_bytes;
use opennotes_sync::keys::{KDF_ARGON2ID, KdfParams};
use opennotes_sync::protocol::PreloginResponse;
use sha2::{Digest, Sha256};

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn sha256(bytes: &[u8]) -> Vec<u8> {
    Sha256::digest(bytes).to_vec()
}

/// A new bearer token (32 random bytes, Base64url) and its SHA-256 for storage.
pub fn new_token() -> (String, Vec<u8>) {
    let token = URL_SAFE_NO_PAD.encode(random_bytes(32));
    let hash = sha256(token.as_bytes());
    (token, hash)
}

fn hasher(params: &KdfParams) -> argon2::Argon2<'static> {
    argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon2::Params::new(params.memory_kib, params.passes, params.parallelism, None)
            .expect("valid server hash parameters"),
    )
}

/// Argon2id PHC string of an auth key.
pub fn hash_auth_key(auth_key: &[u8], params: &KdfParams) -> String {
    let hash: PasswordHash = hasher(params)
        .hash_password_with_salt(auth_key, &random_bytes(16))
        .expect("hashing with valid parameters");
    hash.to_string()
}

/// Checks an auth key against a stored hash (the parameters come from the hash itself).
pub fn verify_auth_key(auth_key: &[u8], hash: &str) -> bool {
    PasswordHash::new(hash)
        .map(|parsed| {
            argon2::Argon2::default()
                .verify_password(auth_key, &parsed)
                .is_ok()
        })
        .unwrap_or(false)
}

/// Prelogin answer for an unknown username: default parameters and a salt derived from the
/// server secret, stable per username, so the answer does not reveal whether the account exists.
pub fn fake_prelogin(secret: &[u8], username: &str) -> PreloginResponse {
    let mut mac = hmac::Hmac::<Sha256>::new_from_slice(secret).expect("HMAC takes any key length");
    mac.update(b"open-notes/prelogin/v1\n");
    mac.update(username.as_bytes());
    let salt = &mac.finalize().into_bytes()[..16];
    PreloginResponse {
        kdf: KDF_ARGON2ID.into(),
        memory_kib: KdfParams::DEFAULT.memory_kib,
        passes: KdfParams::DEFAULT.passes,
        parallelism: KdfParams::DEFAULT.parallelism,
        salt: base64::engine::general_purpose::STANDARD.encode(salt),
    }
}

const INVITE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKMNPQRSTVWXYZ0123456789";

/// A new invite code like `K7QW-3MZD-P0XA-9TRB` (80 random bits).
pub fn new_invite_code() -> String {
    let bytes = random_bytes(16);
    let chars: Vec<char> = bytes
        .iter()
        .map(|b| INVITE_ALPHABET[(*b as usize) % 32] as char)
        .collect();
    chars
        .chunks(4)
        .map(|c| c.iter().collect::<String>())
        .collect::<Vec<_>>()
        .join("-")
}

/// SHA-256 of the code without separators, upper-cased (codes are typed by people).
pub fn invite_hash(code: &str) -> Vec<u8> {
    let normalized: String = code
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    sha256(normalized.as_bytes())
}

/// Locks a username after repeated failed logins: 5 free attempts, then 1 s, 2 s, 4 s … up to
/// 15 minutes between attempts. In memory only; a restart resets it.
#[derive(Default)]
pub struct LoginLimiter {
    failures: Mutex<HashMap<String, (u32, Instant)>>,
}

const FREE_ATTEMPTS: u32 = 5;
const MAX_LOCK: Duration = Duration::from_secs(15 * 60);

impl LoginLimiter {
    /// `Err(seconds)` if the username is locked right now.
    pub fn check(&self, username: &str) -> Result<(), u64> {
        let failures = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        match failures.get(username) {
            Some((count, last)) if *count >= FREE_ATTEMPTS => {
                let lock = Duration::from_secs(1 << (count - FREE_ATTEMPTS).min(10)).min(MAX_LOCK);
                let elapsed = last.elapsed();
                if elapsed < lock {
                    Err((lock - elapsed).as_secs().max(1))
                } else {
                    Ok(())
                }
            }
            _ => Ok(()),
        }
    }

    pub fn failed(&self, username: &str) {
        let mut failures = self.failures.lock().unwrap_or_else(|p| p.into_inner());
        if failures.len() > 100_000 {
            failures.retain(|_, (_, last)| last.elapsed() < MAX_LOCK);
        }
        let entry = failures
            .entry(username.to_owned())
            .or_insert((0, Instant::now()));
        entry.0 += 1;
        entry.1 = Instant::now();
    }

    pub fn succeeded(&self, username: &str) {
        self.failures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(username);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auth_key_hashes_verify() {
        let params = KdfParams {
            memory_kib: 64,
            passes: 1,
            parallelism: 1,
        };
        let hash = hash_auth_key(b"key", &params);
        assert!(hash.starts_with("$argon2id$"));
        assert!(verify_auth_key(b"key", &hash));
        assert!(!verify_auth_key(b"other", &hash));
        assert!(!verify_auth_key(b"key", "garbage"));
    }

    #[test]
    fn invite_codes_normalize() {
        let code = new_invite_code();
        assert_eq!(code.len(), 19);
        assert_eq!(
            invite_hash(&code),
            invite_hash(&code.to_lowercase().replace('-', " "))
        );
    }

    #[test]
    fn fake_prelogin_is_stable() {
        assert_eq!(fake_prelogin(b"s", "ann"), fake_prelogin(b"s", "ann"));
        assert_ne!(
            fake_prelogin(b"s", "ann").salt,
            fake_prelogin(b"s", "bob").salt
        );
    }

    #[test]
    fn limiter_locks_after_failures() {
        let limiter = LoginLimiter::default();
        for _ in 0..FREE_ATTEMPTS {
            assert!(limiter.check("ann").is_ok());
            limiter.failed("ann");
        }
        assert!(limiter.check("ann").is_err());
        assert!(limiter.check("bob").is_ok());
        limiter.succeeded("ann");
        assert!(limiter.check("ann").is_ok());
    }
}
