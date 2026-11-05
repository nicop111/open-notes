//! Account keys of protocol 2 (spec/CRYPTO.md, "Accounts (protocol 2)", decision 0011).
//!
//! - [`Passphrase`] – the 12-word recovery passphrase; Argon2id + HKDF turn it into the wrapping
//!   key and the auth key.
//! - [`Keyring`] – all account keys by version; [`WrappedKeyring`] is the current key wrapped
//!   with the passphrase for the server.
//! - [`DeviceKey`] / [`KeyBox`] – a device's X25519 key pair and the keyring sealed to it.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_core::crypto;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use crate::protocol::PreloginResponse;
use crate::{Error, Result};

pub const PASSPHRASE_WORDS: usize = 12;
const ENTROPY_BYTES: usize = 16;
const WRAPPING_INFO: &[u8] = b"open-notes/passphrase/wrapping-key/v2";
const AUTH_INFO: &[u8] = b"open-notes/passphrase/auth-key/v2";
const ADMIN_INFO: &[u8] = b"open-notes/lan/admin-key/v1";
const KEYRING_AAD: &[u8] = b"open-notes/keyring/v2";
pub const KDF_ARGON2ID: &str = "argon2id";

/// Argon2id cost parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KdfParams {
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
}

impl KdfParams {
    /// Used for new wrapped keyrings: 64 MiB, 3 passes, parallelism 1.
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

    /// Whether these parameters are at least as strong as `minimum` in memory and passes.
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

/// Argon2id(secret, salt, params) → 32 bytes.
pub fn master_key(secret: &[u8], salt: &[u8], params: &KdfParams) -> Result<Zeroizing<[u8; 32]>> {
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
        .hash_password_into(secret, salt, out.as_mut())
        .map_err(|e| Error::InvalidData(format!("Argon2id: {e}")))?;
    Ok(out)
}
const KEY_BOX_INFO: &[u8] = b"open-notes/key-box/v2";
const KEY_BOX_AAD: &[u8] = b"open-notes/key-box/v2";

pub fn decode_base64(value: &str, field: &str) -> Result<Vec<u8>> {
    BASE64
        .decode(value.trim())
        .map_err(|_| Error::InvalidData(format!("{field} is not valid Base64")))
}

fn hkdf(ikm: &[u8], salt: Option<&[u8]>, info: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut out = Zeroizing::new([0u8; 32]);
    hkdf::Hkdf::<Sha256>::new(salt, ikm)
        .expand(info, out.as_mut())
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    out
}

/// The recovery passphrase: 128 random bits shown as 12 BIP-39 words.
pub struct Passphrase {
    entropy: Zeroizing<[u8; ENTROPY_BYTES]>,
}

impl Passphrase {
    pub fn generate() -> Passphrase {
        let mut entropy = Zeroizing::new([0u8; ENTROPY_BYTES]);
        entropy.copy_from_slice(&crypto::random_bytes(ENTROPY_BYTES));
        Passphrase { entropy }
    }

    pub fn from_entropy(entropy: [u8; ENTROPY_BYTES]) -> Passphrase {
        Passphrase {
            entropy: Zeroizing::new(entropy),
        }
    }

    pub fn entropy(&self) -> &[u8; ENTROPY_BYTES] {
        &self.entropy
    }

    /// Reads typed words: case does not matter, anything but letters separates words, and a
    /// word may be shortened to its first 4 letters. Fails for unknown words, a wrong count or a
    /// wrong checksum.
    pub fn parse(text: &str) -> Result<Passphrase> {
        let list = bip39::Language::English.word_list();
        let lower = text.to_lowercase();
        let typed: Vec<&str> = lower
            .split(|c: char| !c.is_ascii_lowercase())
            .filter(|w| !w.is_empty())
            .collect();
        if typed.len() != PASSPHRASE_WORDS {
            return Err(Error::InvalidData(format!(
                "the passphrase has {PASSPHRASE_WORDS} words, not {}",
                typed.len()
            )));
        }
        let mut bits: u128 = 0;
        let mut checksum = 0u8;
        for (i, word) in typed.iter().enumerate() {
            let index = list
                .iter()
                .position(|w| *w == *word || (word.len() >= 4 && w.starts_with(word)))
                .ok_or_else(|| Error::InvalidData(format!("“{word}” is not a passphrase word")))?;
            // 12 × 11 bits = 128 bits of entropy followed by 4 bits of checksum.
            if i < PASSPHRASE_WORDS - 1 {
                bits = bits << 11 | index as u128;
            } else {
                bits = bits << 7 | (index >> 4) as u128;
                checksum = (index & 0xF) as u8;
            }
        }
        let entropy = bits.to_be_bytes();
        if Sha256::digest(entropy)[0] >> 4 != checksum {
            return Err(Error::InvalidData(
                "the passphrase is mistyped (its checksum does not match)".into(),
            ));
        }
        Ok(Passphrase::from_entropy(entropy))
    }

    pub fn words(&self) -> Vec<&'static str> {
        bip39::Mnemonic::from_entropy(self.entropy.as_ref())
            .expect("16 bytes is a valid BIP-39 entropy length")
            .words()
            .collect()
    }

    /// The words separated by spaces.
    pub fn text(&self) -> Zeroizing<String> {
        Zeroizing::new(self.words().join(" "))
    }

    /// The slow step: Argon2id over the entropy, then HKDF.
    pub fn keys(&self, salt: &[u8], params: &KdfParams) -> Result<PassphraseKeys> {
        Ok(split_master_key(&*master_key(
            self.entropy.as_ref(),
            salt,
            params,
        )?))
    }

    /// The keys for the parameters a server answered in `/v1/prelogin`.
    pub fn keys_for_login(&self, prelogin: &PreloginResponse) -> Result<PassphraseKeys> {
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
        self.keys(&decode_base64(&prelogin.salt, "salt")?, &params)
    }
}

/// Splits an Argon2id master key into wrapping key and auth key.
pub fn split_master_key(master: &[u8; 32]) -> PassphraseKeys {
    PassphraseKeys {
        wrapping_key: hkdf(master, None, WRAPPING_INFO),
        auth_key: hkdf(master, None, AUTH_INFO),
        admin_seed: hkdf(master, None, ADMIN_INFO),
    }
}

impl Passphrase {}

/// The keys derived from the passphrase.
pub struct PassphraseKeys {
    /// Encrypts the keyring stored on the server.
    pub wrapping_key: Zeroizing<[u8; 32]>,
    /// Proves knowledge of the passphrase to the server.
    pub auth_key: Zeroizing<[u8; 32]>,
    /// The administrator's Ed25519 seed (decision 0021, `group::AdminKey`).
    pub admin_seed: Zeroizing<[u8; 32]>,
}

impl PassphraseKeys {
    /// The auth key as sent to the server (Base64).
    pub fn auth_key_base64(&self) -> String {
        BASE64.encode(self.auth_key.as_ref())
    }
}

/// All account keys by version; `current` encrypts everything new.
#[derive(Clone, PartialEq, Eq)]
pub struct Keyring {
    current: u32,
    keys: BTreeMap<u32, Zeroizing<Vec<u8>>>,
}

impl std::fmt::Debug for Keyring {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let versions: Vec<_> = self.keys.keys().collect();
        write!(
            f,
            "Keyring {{ current: {}, versions: {versions:?} }}",
            self.current
        )
    }
}

#[derive(Serialize, Deserialize)]
struct KeyringJson {
    current: u32,
    keys: Vec<KeyringEntryJson>,
}

#[derive(Serialize, Deserialize)]
struct KeyringEntryJson {
    version: u32,
    key: String,
}

impl Keyring {
    /// A keyring with one new random key (version 1).
    pub fn generate() -> Keyring {
        Keyring::single(1, crypto::generate_data_key())
    }

    pub fn single(version: u32, key: Zeroizing<Vec<u8>>) -> Keyring {
        Keyring {
            current: version,
            keys: BTreeMap::from([(version, key)]),
        }
    }

    pub fn current_version(&self) -> u32 {
        self.current
    }

    pub fn current_key(&self) -> &[u8] {
        &self.keys[&self.current]
    }

    pub fn key(&self, version: u32) -> Option<&[u8]> {
        self.keys.get(&version).map(|k| k.as_slice())
    }

    pub fn versions(&self) -> impl Iterator<Item = u32> + '_ {
        self.keys.keys().copied()
    }

    /// This keyring plus a new random key that becomes current (rotation).
    pub fn with_new_key(&self) -> Keyring {
        let mut next = self.clone();
        let version = self.keys.keys().max().copied().unwrap_or(0) + 1;
        next.keys.insert(version, crypto::generate_data_key());
        next.current = version;
        next
    }

    /// Only the current key (after everything was re-encrypted).
    pub fn only_current(&self) -> Keyring {
        Keyring::single(self.current, Zeroizing::new(self.current_key().to_vec()))
    }

    /// Keys of both keyrings; `current` is the higher one.
    pub fn merged(&self, other: &Keyring) -> Keyring {
        let mut merged = self.clone();
        for (version, key) in &other.keys {
            merged.keys.entry(*version).or_insert_with(|| key.clone());
        }
        merged.current = self.current.max(other.current);
        merged
    }

    /// Compact JSON (spec/CRYPTO.md, "Keyring").
    pub fn to_json(&self) -> Zeroizing<String> {
        let json = KeyringJson {
            current: self.current,
            keys: self
                .keys
                .iter()
                .map(|(version, key)| KeyringEntryJson {
                    version: *version,
                    key: BASE64.encode(key.as_slice()),
                })
                .collect(),
        };
        Zeroizing::new(serde_json::to_string(&json).expect("serializable"))
    }

    pub fn from_json(json: &str) -> Result<Keyring> {
        let parsed: KeyringJson = serde_json::from_str(json)?;
        Self::from_parsed(parsed)
    }

    fn from_parsed(parsed: KeyringJson) -> Result<Keyring> {
        let mut keys = BTreeMap::new();
        for entry in parsed.keys {
            let key = Zeroizing::new(decode_base64(&entry.key, "keyring key")?);
            if key.len() != crypto::KEY_BYTES || entry.version == 0 {
                return Err(Error::InvalidData("keyring keys must be 32 bytes".into()));
            }
            keys.insert(entry.version, key);
        }
        if !keys.contains_key(&parsed.current) {
            return Err(Error::InvalidData(
                "the keyring's current key is missing".into(),
            ));
        }
        Ok(Keyring {
            current: parsed.current,
            keys,
        })
    }
}

impl Serialize for Keyring {
    fn serialize<S: serde::Serializer>(
        &self,
        serializer: S,
    ) -> std::result::Result<S::Ok, S::Error> {
        let value: serde_json::Value =
            serde_json::from_str(&self.to_json()).map_err(serde::ser::Error::custom)?;
        value.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Keyring {
    fn deserialize<D: serde::Deserializer<'de>>(
        deserializer: D,
    ) -> std::result::Result<Self, D::Error> {
        let parsed = KeyringJson::deserialize(deserializer)?;
        Keyring::from_parsed(parsed).map_err(serde::de::Error::custom)
    }
}

/// The current account key wrapped with the passphrase, as stored on the server (spec/CRYPTO.md,
/// "Keyring").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WrappedKeyring {
    pub kdf: String,
    #[serde(rename = "memoryKiB")]
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
    /// Base64 salt (16 bytes).
    pub salt: String,
    /// Base64 `nonce || AES-256-GCM(wrappingKey, keyring JSON) || tag`.
    pub keyring: String,
}

impl WrappedKeyring {
    pub fn params(&self) -> KdfParams {
        KdfParams {
            memory_kib: self.memory_kib,
            passes: self.passes,
            parallelism: self.parallelism,
        }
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

/// Wraps the current key of `keyring` with the passphrase (fresh salt and nonce) and returns it
/// with the derived keys (the auth key is needed for registering and rotating).
pub fn wrap_keyring(
    keyring: &Keyring,
    passphrase: &Passphrase,
    params: &KdfParams,
) -> Result<(WrappedKeyring, PassphraseKeys)> {
    let salt = crypto::random_bytes(crypto::SALT_BYTES);
    let keys = passphrase.keys(&salt, params)?;
    let sealed = crypto::encrypt(
        keys.wrapping_key.as_ref(),
        keyring.only_current().to_json().as_bytes(),
        KEYRING_AAD,
    )?;
    Ok((wrapped(params, &salt, &sealed), keys))
}

/// [`wrap_keyring`] with a given salt: a local group connecting a server keeps the salt of its
/// passphrase, so the administrator key stays the same (decision 0021).
pub fn wrap_keyring_with_salt(
    keyring: &Keyring,
    passphrase: &Passphrase,
    params: &KdfParams,
    salt: &[u8],
) -> Result<(WrappedKeyring, PassphraseKeys)> {
    let keys = passphrase.keys(salt, params)?;
    let sealed = crypto::encrypt(
        keys.wrapping_key.as_ref(),
        keyring.only_current().to_json().as_bytes(),
        KEYRING_AAD,
    )?;
    Ok((wrapped(params, salt, &sealed), keys))
}

fn wrapped(params: &KdfParams, salt: &[u8], sealed: &[u8]) -> WrappedKeyring {
    WrappedKeyring {
        kdf: KDF_ARGON2ID.into(),
        memory_kib: params.memory_kib,
        passes: params.passes,
        parallelism: params.parallelism,
        salt: BASE64.encode(salt),
        keyring: BASE64.encode(sealed),
    }
}

/// [`wrap_keyring`] with a given salt and nonce. Only for test vectors.
pub fn wrap_keyring_with(
    keyring: &Keyring,
    passphrase: &Passphrase,
    params: &KdfParams,
    salt: &[u8],
    nonce: &[u8],
) -> Result<WrappedKeyring> {
    let keys = passphrase.keys(salt, params)?;
    let sealed = crypto::encrypt_with_nonce(
        keys.wrapping_key.as_ref(),
        nonce,
        keyring.only_current().to_json().as_bytes(),
        KEYRING_AAD,
    )?;
    Ok(wrapped(params, salt, &sealed))
}

/// Fails with [`Error::WrongKeyOrCorrupted`] for a wrong passphrase.
pub fn unwrap_keyring(wrapped: &WrappedKeyring, keys: &PassphraseKeys) -> Result<Keyring> {
    if wrapped.kdf != KDF_ARGON2ID {
        return Err(Error::Unsupported(format!(
            "key derivation '{}'",
            wrapped.kdf
        )));
    }
    let blob = decode_base64(&wrapped.keyring, "keyring")?;
    let json = Zeroizing::new(crypto::decrypt(
        keys.wrapping_key.as_ref(),
        &blob,
        KEYRING_AAD,
    )?);
    Keyring::from_json(
        std::str::from_utf8(&json)
            .map_err(|_| Error::InvalidData("keyring is not UTF-8".into()))?,
    )
}

/// A device's X25519 key pair.
pub struct DeviceKey {
    secret: x25519_dalek::StaticSecret,
}

impl DeviceKey {
    pub fn generate() -> DeviceKey {
        let mut bytes = Zeroizing::new([0u8; 32]);
        bytes.copy_from_slice(&crypto::random_bytes(32));
        DeviceKey::from_bytes(*bytes)
    }

    pub fn from_bytes(secret: [u8; 32]) -> DeviceKey {
        DeviceKey {
            secret: x25519_dalek::StaticSecret::from(secret),
        }
    }

    pub fn from_slice(secret: &[u8]) -> Result<DeviceKey> {
        let bytes: [u8; 32] = secret
            .try_into()
            .map_err(|_| Error::InvalidData("a device key has 32 bytes".into()))?;
        Ok(DeviceKey::from_bytes(bytes))
    }

    pub fn secret_bytes(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.secret.to_bytes())
    }

    pub fn public_bytes(&self) -> [u8; 32] {
        x25519_dalek::PublicKey::from(&self.secret).to_bytes()
    }

    pub fn public_base64(&self) -> String {
        BASE64.encode(self.public_bytes())
    }
}

/// Decodes a device public key (Base64, 32 bytes).
pub fn public_key_bytes(public_key: &str) -> Result<[u8; 32]> {
    decode_base64(public_key, "publicKey")?
        .try_into()
        .map_err(|_| Error::InvalidData("publicKey must be 32 bytes".into()))
}

/// The keyring sealed to one device (spec/CRYPTO.md, "Device keys and key boxes").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KeyBox {
    /// Base64 of the ephemeral X25519 public key.
    pub ephemeral_key: String,
    /// Base64 `nonce || AES-256-GCM(boxKey, keyring JSON) || tag`.
    #[serde(rename = "box")]
    pub sealed: String,
}

impl KeyBox {
    /// Rough shape check for servers (sizes only; they can't open it).
    pub fn is_well_formed(&self) -> bool {
        public_key_bytes(&self.ephemeral_key).is_ok()
            && decode_base64(&self.sealed, "box").is_ok_and(|b| b.len() > 28 && b.len() < 64 * 1024)
    }
}

fn box_key(shared: &[u8; 32], ephemeral: &[u8; 32], device: &[u8; 32]) -> Zeroizing<[u8; 32]> {
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(ephemeral);
    salt[32..].copy_from_slice(device);
    hkdf(shared, Some(&salt), KEY_BOX_INFO)
}

/// Seals `keyring` to the device with `public_key` (Base64).
pub fn seal_key_box(keyring: &Keyring, public_key: &str) -> Result<KeyBox> {
    let ephemeral = DeviceKey::generate();
    seal_key_box_with(keyring, public_key, &ephemeral, None)
}

/// [`seal_key_box`] with a given ephemeral key and nonce. Only for test vectors.
pub fn seal_key_box_with(
    keyring: &Keyring,
    public_key: &str,
    ephemeral: &DeviceKey,
    nonce: Option<&[u8]>,
) -> Result<KeyBox> {
    let device = public_key_bytes(public_key)?;
    let shared = ephemeral
        .secret
        .diffie_hellman(&x25519_dalek::PublicKey::from(device));
    let key = box_key(shared.as_bytes(), &ephemeral.public_bytes(), &device);
    let json = keyring.to_json();
    let sealed = match nonce {
        Some(nonce) => {
            crypto::encrypt_with_nonce(key.as_ref(), nonce, json.as_bytes(), KEY_BOX_AAD)?
        }
        None => crypto::encrypt(key.as_ref(), json.as_bytes(), KEY_BOX_AAD)?,
    };
    Ok(KeyBox {
        ephemeral_key: ephemeral.public_base64(),
        sealed: BASE64.encode(sealed),
    })
}

/// Seals any bytes to a device's public key like a key box, with its own `label` as HKDF info
/// and associated data (spec/CRYPTO.md, "Sealed server tokens").
pub fn seal_to(public_key: &str, plaintext: &[u8], label: &[u8]) -> Result<KeyBox> {
    let device = public_key_bytes(public_key)?;
    let ephemeral = DeviceKey::generate();
    let shared = ephemeral
        .secret
        .diffie_hellman(&x25519_dalek::PublicKey::from(device));
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(&ephemeral.public_bytes());
    salt[32..].copy_from_slice(&device);
    let key = hkdf(shared.as_bytes(), Some(&salt), label);
    Ok(KeyBox {
        ephemeral_key: ephemeral.public_base64(),
        sealed: BASE64.encode(crypto::encrypt(key.as_ref(), plaintext, label)?),
    })
}

/// Opens what [`seal_to`] sealed to this device.
pub fn open_sealed(
    sealed: &KeyBox,
    device: &DeviceKey,
    label: &[u8],
) -> Result<Zeroizing<Vec<u8>>> {
    let ephemeral = public_key_bytes(&sealed.ephemeral_key)?;
    let shared = device
        .secret
        .diffie_hellman(&x25519_dalek::PublicKey::from(ephemeral));
    let mut salt = [0u8; 64];
    salt[..32].copy_from_slice(&ephemeral);
    salt[32..].copy_from_slice(&device.public_bytes());
    let key = hkdf(shared.as_bytes(), Some(&salt), label);
    let blob = decode_base64(&sealed.sealed, "box")?;
    Ok(Zeroizing::new(crypto::decrypt(key.as_ref(), &blob, label)?))
}

/// Opens this device's key box.
pub fn open_key_box(key_box: &KeyBox, device: &DeviceKey) -> Result<Keyring> {
    let ephemeral = public_key_bytes(&key_box.ephemeral_key)?;
    let shared = device
        .secret
        .diffie_hellman(&x25519_dalek::PublicKey::from(ephemeral));
    let key = box_key(shared.as_bytes(), &ephemeral, &device.public_bytes());
    let blob = decode_base64(&key_box.sealed, "box")?;
    let json = Zeroizing::new(crypto::decrypt(key.as_ref(), &blob, KEY_BOX_AAD)?);
    Keyring::from_json(
        std::str::from_utf8(&json)
            .map_err(|_| Error::InvalidData("keyring is not UTF-8".into()))?,
    )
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
    fn refuses_absurd_parameters() {
        let huge = KdfParams {
            memory_kib: 64 * 1024 * 1024,
            passes: 1,
            parallelism: 1,
        };
        assert!(matches!(
            master_key(b"pw", &[1; 16], &huge),
            Err(Error::Unsupported(_))
        ));
        assert!(KdfParams::DEFAULT.at_least(&KdfParams::MINIMUM));
        assert!(!FAST.at_least(&KdfParams::MINIMUM));
    }

    #[test]
    fn passphrase_roundtrip() {
        let passphrase = Passphrase::generate();
        let words = passphrase.words();
        assert_eq!(words.len(), PASSPHRASE_WORDS);
        let again = Passphrase::parse(&passphrase.text().to_uppercase()).unwrap();
        assert_eq!(again.entropy(), passphrase.entropy());
        let keys = passphrase.keys(&[1; 16], &FAST).unwrap();
        assert_eq!(
            again.keys(&[1; 16], &FAST).unwrap().auth_key_base64(),
            keys.auth_key_base64()
        );
        assert_ne!(keys.auth_key.as_ref(), keys.wrapping_key.as_ref());
        // Prefixes shorter than 4 letters are not enough.
        let short: Vec<String> = words
            .iter()
            .map(|w| w[..3.min(w.len())].to_owned())
            .collect();
        if words.iter().any(|w| w.len() > 3) {
            assert!(Passphrase::parse(&short.join(" ")).is_err());
        }
    }

    #[test]
    fn keyrings_wrap_and_rotate() {
        let passphrase = Passphrase::generate();
        let keyring = Keyring::generate();
        let (wrapped, keys) = wrap_keyring(&keyring, &passphrase, &FAST).unwrap();
        assert_eq!(unwrap_keyring(&wrapped, &keys).unwrap(), keyring);
        let login = passphrase.keys_for_login(&wrapped.prelogin()).unwrap();
        assert_eq!(unwrap_keyring(&wrapped, &login).unwrap(), keyring);
        let other = Passphrase::generate()
            .keys_for_login(&wrapped.prelogin())
            .unwrap();
        assert!(matches!(
            unwrap_keyring(&wrapped, &other),
            Err(Error::WrongKeyOrCorrupted)
        ));
        let next = keyring.with_new_key();
        // Only the current key goes to the server.
        let (wrapped, keys) = wrap_keyring(&next, &passphrase, &FAST).unwrap();
        assert_eq!(
            unwrap_keyring(&wrapped, &keys).unwrap(),
            next.only_current()
        );
        assert_eq!(next.current_version(), 2);
        assert_eq!(next.key(1), Some(keyring.current_key()));
        assert_eq!(next.only_current().versions().collect::<Vec<_>>(), [2]);
        assert_eq!(keyring.merged(&next), next);
        let json = serde_json::to_string(&next).unwrap();
        assert_eq!(serde_json::from_str::<Keyring>(&json).unwrap(), next);
    }

    #[test]
    fn key_boxes_open_only_for_their_device() {
        let keyring = Keyring::generate();
        let device = DeviceKey::generate();
        let key_box = seal_key_box(&keyring, &device.public_base64()).unwrap();
        assert!(key_box.is_well_formed());
        assert_eq!(open_key_box(&key_box, &device).unwrap(), keyring);
        assert!(open_key_box(&key_box, &DeviceKey::generate()).is_err());
        let restored = DeviceKey::from_slice(device.secret_bytes().as_ref()).unwrap();
        assert_eq!(restored.public_base64(), device.public_base64());
    }
}
