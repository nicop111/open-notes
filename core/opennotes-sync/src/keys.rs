//! Account keys for sync (spec/CRYPTO.md, "Account keys for sync").
//!
//! One Argon2id run on the encryption password gives a master key; HKDF-SHA256 splits it into the
//! wrapping key (encrypts the account key) and the auth key (sent to the server at login).

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_core::crypto;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use crate::protocol::PreloginResponse;
use crate::{Error, Result};

pub const KDF_ARGON2ID: &str = "argon2id";
const WRAPPING_INFO: &[u8] = b"open-notes/wrapping-key/v1";
const AUTH_INFO: &[u8] = b"open-notes/auth-key/v1";

/// Argon2id cost parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
}

impl KdfParams {
    /// Used for new wrapped keys: 64 MiB, 3 passes, parallelism 1.
    pub const DEFAULT: KdfParams = KdfParams {
        memory_kib: 64 * 1024,
        passes: 3,
        parallelism: 1,
    };
    /// The weakest parameters a server accepts by default (OWASP minimum: 19 MiB, 2 passes).
    pub const MINIMUM: KdfParams = KdfParams {
        memory_kib: 19 * 1024,
        passes: 2,
        parallelism: 1,
    };
    /// Upper bounds a client accepts from a server, so a malicious server cannot make the device
    /// run out of memory or spin for minutes.
    const MAXIMUM: KdfParams = KdfParams {
        memory_kib: 1024 * 1024,
        passes: 64,
        parallelism: 16,
    };

    /// Whether these parameters are at least as strong as `minimum` in every dimension that
    /// matters (memory and passes).
    pub fn at_least(&self, minimum: &KdfParams) -> bool {
        self.memory_kib >= minimum.memory_kib && self.passes >= minimum.passes
    }

    fn check(&self) -> Result<()> {
        let max = KdfParams::MAXIMUM;
        if self.parallelism == 0
            || self.passes == 0
            || self.parallelism > max.parallelism
            || self.passes > max.passes
            || self.memory_kib > max.memory_kib
            || self.memory_kib < 8 * self.parallelism
        {
            return Err(Error::Unsupported(format!(
                "Argon2id parameters out of range: {self:?}"
            )));
        }
        Ok(())
    }
}

/// The account key wrapped with the password, as stored on the server.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrappedAccountKey {
    pub kdf: String,
    #[serde(rename = "memoryKiB")]
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
    /// Base64 salt (16 bytes).
    pub salt: String,
    /// Base64 `nonce || AES-256-GCM(wrappingKey, accountKey) || tag`.
    pub wrapped_key: String,
    /// Never sent by clients; present only so servers can reject it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
}

impl WrappedAccountKey {
    pub fn params(&self) -> KdfParams {
        KdfParams {
            memory_kib: self.memory_kib,
            passes: self.passes,
            parallelism: self.parallelism,
        }
    }

    pub fn salt_bytes(&self) -> Result<Vec<u8>> {
        decode_base64(&self.salt, "salt")
    }

    /// The public part answered by `/v1/prelogin`.
    pub fn prelogin(&self) -> PreloginResponse {
        PreloginResponse {
            kdf: self.kdf.clone(),
            memory_kib: self.memory_kib,
            passes: self.passes,
            parallelism: self.parallelism,
            salt: self.salt.clone(),
        }
    }
}

/// Wrapping key and auth key derived from the password.
pub struct DerivedKeys {
    pub wrapping_key: Zeroizing<[u8; 32]>,
    pub auth_key: Zeroizing<[u8; 32]>,
}

impl DerivedKeys {
    /// The auth key as sent to the server (Base64).
    pub fn auth_key_base64(&self) -> String {
        BASE64.encode(self.auth_key.as_ref())
    }
}

pub fn decode_base64(value: &str, field: &str) -> Result<Vec<u8>> {
    BASE64
        .decode(value)
        .map_err(|_| Error::InvalidData(format!("{field} is not valid Base64")))
}

/// Argon2id(password, salt, params) → 32 bytes.
pub fn master_key(password: &str, salt: &[u8], params: &KdfParams) -> Result<Zeroizing<[u8; 32]>> {
    params.check()?;
    let argon_params = argon2::Params::new(
        params.memory_kib,
        params.passes,
        params.parallelism,
        Some(32),
    )
    .map_err(|e| Error::Unsupported(format!("Argon2id parameters: {e}")))?;
    let argon = argon2::Argon2::new(
        argon2::Algorithm::Argon2id,
        argon2::Version::V0x13,
        argon_params,
    );
    let mut out = Zeroizing::new([0u8; 32]);
    argon
        .hash_password_into(password.as_bytes(), salt, out.as_mut())
        .map_err(|e| Error::InvalidData(format!("Argon2id: {e}")))?;
    Ok(out)
}

fn hkdf(master: &[u8; 32], info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<sha2::Sha256>::new(None, master)
        .expand(info, out.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// Splits a master key into wrapping key and auth key.
pub fn split_master_key(master: &[u8; 32]) -> DerivedKeys {
    DerivedKeys {
        wrapping_key: hkdf(master, WRAPPING_INFO),
        auth_key: hkdf(master, AUTH_INFO),
    }
}

/// Derives both keys from the password (the slow step: one Argon2id run).
pub fn derive_keys(password: &str, salt: &[u8], params: &KdfParams) -> Result<DerivedKeys> {
    Ok(split_master_key(&*master_key(password, salt, params)?))
}

/// Derives the keys for the parameters a server answered in `/v1/prelogin`.
pub fn derive_keys_for_login(password: &str, prelogin: &PreloginResponse) -> Result<DerivedKeys> {
    if prelogin.kdf != KDF_ARGON2ID {
        return Err(Error::Unsupported(format!(
            "key derivation '{}'",
            prelogin.kdf
        )));
    }
    let params = KdfParams {
        memory_kib: prelogin.memory_kib,
        passes: prelogin.passes,
        parallelism: prelogin.parallelism,
    };
    derive_keys(password, &decode_base64(&prelogin.salt, "salt")?, &params)
}

/// A new random 256 bit account key.
pub fn generate_account_key() -> Zeroizing<Vec<u8>> {
    crypto::generate_data_key()
}

/// Wraps `account_key` with `password` (fresh salt and nonce, no hint) and returns the wrapped
/// key together with the derived keys (the auth key is needed for registering).
pub fn wrap_account_key(
    account_key: &[u8],
    password: &str,
    params: &KdfParams,
) -> Result<(WrappedAccountKey, DerivedKeys)> {
    let salt = crypto::random_bytes(crypto::SALT_BYTES);
    let keys = derive_keys(password, &salt, params)?;
    let wrapped = crypto::encrypt(keys.wrapping_key.as_ref(), account_key, &[])?;
    Ok((
        WrappedAccountKey {
            kdf: KDF_ARGON2ID.into(),
            memory_kib: params.memory_kib,
            passes: params.passes,
            parallelism: params.parallelism,
            salt: BASE64.encode(&salt),
            wrapped_key: BASE64.encode(wrapped),
            hint: None,
        },
        keys,
    ))
}

/// Unwraps with already derived keys (e.g. after logging in with them).
pub fn unwrap_account_key_with(
    wrapped: &WrappedAccountKey,
    keys: &DerivedKeys,
) -> Result<Zeroizing<Vec<u8>>> {
    if wrapped.kdf != KDF_ARGON2ID {
        return Err(Error::Unsupported(format!(
            "key derivation '{}'",
            wrapped.kdf
        )));
    }
    let blob = decode_base64(&wrapped.wrapped_key, "wrappedKey")?;
    let key = Zeroizing::new(crypto::decrypt(keys.wrapping_key.as_ref(), &blob, &[])?);
    if key.len() != crypto::KEY_BYTES {
        return Err(Error::InvalidData("account key must be 32 bytes".into()));
    }
    Ok(key)
}

/// Recovers the account key. Fails with [`Error::WrongKeyOrCorrupted`] for a wrong password.
pub fn unwrap_account_key(
    wrapped: &WrappedAccountKey,
    password: &str,
) -> Result<(Zeroizing<Vec<u8>>, DerivedKeys)> {
    if wrapped.kdf != KDF_ARGON2ID {
        return Err(Error::Unsupported(format!(
            "key derivation '{}'",
            wrapped.kdf
        )));
    }
    let keys = derive_keys(password, &wrapped.salt_bytes()?, &wrapped.params())?;
    let key = unwrap_account_key_with(wrapped, &keys)?;
    Ok((key, keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FAST: KdfParams = KdfParams {
        memory_kib: 64,
        passes: 1,
        parallelism: 1,
    };

    #[test]
    fn wrap_and_unwrap() {
        let account_key = generate_account_key();
        let (wrapped, keys) = wrap_account_key(&account_key, "pw", &FAST).unwrap();
        assert_eq!(wrapped.hint, None);
        let (unwrapped, again) = unwrap_account_key(&wrapped, "pw").unwrap();
        assert_eq!(unwrapped.as_slice(), account_key.as_slice());
        assert_eq!(keys.auth_key_base64(), again.auth_key_base64());
        assert!(matches!(
            unwrap_account_key(&wrapped, "wrong"),
            Err(Error::WrongKeyOrCorrupted)
        ));
        let via_prelogin = derive_keys_for_login("pw", &wrapped.prelogin()).unwrap();
        assert_eq!(via_prelogin.auth_key_base64(), keys.auth_key_base64());
    }

    #[test]
    fn auth_and_wrapping_keys_differ() {
        let keys = derive_keys("pw", &[1; 16], &FAST).unwrap();
        assert_ne!(keys.auth_key.as_ref(), keys.wrapping_key.as_ref());
    }

    #[test]
    fn refuses_absurd_parameters() {
        let huge = KdfParams {
            memory_kib: 64 * 1024 * 1024,
            passes: 1,
            parallelism: 1,
        };
        assert!(matches!(
            derive_keys("pw", &[1; 16], &huge),
            Err(Error::Unsupported(_))
        ));
        assert!(KdfParams::DEFAULT.at_least(&KdfParams::MINIMUM));
        assert!(!FAST.at_least(&KdfParams::MINIMUM));
    }
}
