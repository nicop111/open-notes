//! Pairing a new device with a one-time code (spec/SYNC.md, "Pairing"; spec/CRYPTO.md,
//! "Pairing"): the code, its QR payload, SPAKE2 and the two messages sealed with the session key.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_core::crypto;
use serde::{Deserialize, Serialize};
use spake2::{Ed25519Group, Identity, Password, Spake2};
use zeroize::Zeroizing;

use crate::keys::{Keyring, decode_base64};
use crate::{Error, Result};

/// Crockford Base32.
const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
pub const CODE_LENGTH: usize = 8;
const QR_PREFIX: &str = "opennotes-pair:2?";
const IDENTITY_DEVICE: &[u8] = b"open-notes/pairing/v2/device";
const IDENTITY_NEW: &[u8] = b"open-notes/pairing/v2/new";
const REQUEST_AAD: &[u8] = b"open-notes/pairing/v2/request";
const RESPONSE_AAD: &[u8] = b"open-notes/pairing/v2/response";

/// A new random code (8 characters, 40 bits).
pub fn generate_code() -> String {
    let bits = crypto::random_bytes(5)
        .iter()
        .fold(0u64, |acc, b| acc << 8 | u64::from(*b));
    (0..CODE_LENGTH)
        .map(|i| ALPHABET[((bits >> (5 * (CODE_LENGTH - 1 - i))) & 31) as usize] as char)
        .collect()
}

/// Reads a typed code: case and separators don't matter, `O` is `0`, `I` and `L` are `1`.
/// `None` if it is not 8 valid characters.
pub fn normalize_code(input: &str) -> Option<String> {
    let mut code = String::with_capacity(CODE_LENGTH);
    for c in input.chars().filter(char::is_ascii_alphanumeric) {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        if !ALPHABET.contains(&(c as u8)) {
            return None;
        }
        code.push(c);
    }
    (code.len() == CODE_LENGTH).then_some(code)
}

/// `K7QM4XPA` → `K7QM-4XPA`.
pub fn display_code(code: &str) -> String {
    match normalize_code(code) {
        Some(code) => format!("{}-{}", &code[..4], &code[4..]),
        None => code.to_owned(),
    }
}

fn percent_encode(value: &str) -> String {
    value
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn percent_decode(value: &str) -> Option<String> {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
                out.push(u8::from_str_radix(hex, 16).ok()?);
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

/// What a pairing QR code carries.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingInvite {
    pub server_url: String,
    pub username: String,
    /// Normalized, without separator.
    pub code: String,
}

impl PairingInvite {
    /// `opennotes-pair:2?server=…&user=…&code=…`.
    pub fn qr_payload(&self) -> String {
        format!(
            "{QR_PREFIX}server={}&user={}&code={}",
            percent_encode(&self.server_url),
            percent_encode(&self.username),
            self.code
        )
    }

    /// `None` if `payload` is not an Open Notes pairing code.
    pub fn parse(payload: &str) -> Option<PairingInvite> {
        let query = payload.trim().strip_prefix(QR_PREFIX)?;
        let (mut server, mut user, mut code) = (None, None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=')?;
            let value = percent_decode(value)?;
            match key {
                "server" => server = Some(value),
                "user" => user = Some(value),
                "code" => code = normalize_code(&value),
                _ => {}
            }
        }
        Some(PairingInvite {
            server_url: server.filter(|s| !s.is_empty())?,
            username: user.filter(|u| !u.is_empty())?,
            code: code?,
        })
    }
}

/// The modules of a QR code for `text` (row by row, `true` = dark), and its width.
pub fn qr_matrix(text: &str) -> Result<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M)
        .map_err(|e| Error::InvalidData(format!("QR code: {e}")))?;
    let width = code.width();
    let modules = code
        .to_colors()
        .into_iter()
        .map(|c| c == qrcode::Color::Dark)
        .collect();
    Ok((width, modules))
}

/// Which side of a pairing this device is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Already signed in: approves and hands over the keyring.
    SignedIn,
    /// Joining the account.
    New,
}

/// The first half of SPAKE2; [`Pake::finish`] with the other side's message gives the session.
pub struct Pake {
    state: Spake2<Ed25519Group>,
    /// Our message (Base64), to post to the server.
    pub message: String,
}

impl Pake {
    /// `code` is normalized first; fails if it is not a valid code.
    pub fn start(side: Side, code: &str) -> Result<Pake> {
        let code = normalize_code(code)
            .ok_or_else(|| Error::InvalidData("the code has 8 letters and digits".into()))?;
        let password = Password::new(code.as_bytes());
        let (device, new) = (Identity::new(IDENTITY_DEVICE), Identity::new(IDENTITY_NEW));
        let (state, message) = match side {
            Side::SignedIn => Spake2::<Ed25519Group>::start_a(&password, &device, &new),
            Side::New => Spake2::<Ed25519Group>::start_b(&password, &device, &new),
        };
        Ok(Pake {
            state,
            message: BASE64.encode(message),
        })
    }

    /// Combines with the other side's message. A wrong code is only noticed when a sealed
    /// message fails to open.
    pub fn finish(self, other: &str, pairing_id: &str) -> Result<SessionKey> {
        let other = decode_base64(other, "SPAKE2 message")?;
        let key = Zeroizing::new(
            self.state
                .finish(&other)
                .map_err(|e| Error::InvalidData(format!("SPAKE2: {e:?}")))?,
        );
        Ok(SessionKey::from_spake_key(&key, pairing_id))
    }
}

/// The key both sides share after SPAKE2.
pub struct SessionKey(Zeroizing<[u8; 32]>);

/// New device → signed-in device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingRequest {
    pub public_key: String,
    pub device_name: String,
}

/// Signed-in device → new device.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingResponse {
    pub account_id: String,
    pub username: String,
    pub keyring: Keyring,
}

impl SessionKey {
    pub fn from_spake_key(spake_key: &[u8], pairing_id: &str) -> SessionKey {
        let mut out = Zeroizing::new([0u8; 32]);
        hkdf::Hkdf::<sha2::Sha256>::new(None, spake_key)
            .expand(
                format!("open-notes/pairing/v2/{pairing_id}").as_bytes(),
                out.as_mut(),
            )
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        SessionKey(out)
    }

    pub fn bytes(&self) -> &[u8; 32] {
        &self.0
    }

    fn seal(&self, value: &impl Serialize, aad: &[u8], nonce: Option<&[u8]>) -> Result<String> {
        let json = Zeroizing::new(serde_json::to_vec(value)?);
        let sealed = match nonce {
            Some(nonce) => crypto::encrypt_with_nonce(self.0.as_ref(), nonce, &json, aad)?,
            None => crypto::encrypt(self.0.as_ref(), &json, aad)?,
        };
        Ok(BASE64.encode(sealed))
    }

    fn open<T: for<'de> Deserialize<'de>>(&self, sealed: &str, aad: &[u8]) -> Result<T> {
        let blob = decode_base64(sealed, "pairing message")?;
        let json = Zeroizing::new(crypto::decrypt(self.0.as_ref(), &blob, aad)?);
        Ok(serde_json::from_slice(&json)?)
    }

    pub fn seal_request(&self, request: &PairingRequest) -> Result<String> {
        self.seal(request, REQUEST_AAD, None)
    }

    pub fn seal_request_with_nonce(
        &self,
        request: &PairingRequest,
        nonce: &[u8],
    ) -> Result<String> {
        self.seal(request, REQUEST_AAD, Some(nonce))
    }

    /// Fails with [`Error::WrongKeyOrCorrupted`] for a wrong code.
    pub fn open_request(&self, sealed: &str) -> Result<PairingRequest> {
        self.open(sealed, REQUEST_AAD)
    }

    pub fn seal_response(&self, response: &PairingResponse) -> Result<String> {
        self.seal(response, RESPONSE_AAD, None)
    }

    pub fn seal_response_with_nonce(
        &self,
        response: &PairingResponse,
        nonce: &[u8],
    ) -> Result<String> {
        self.seal(response, RESPONSE_AAD, Some(nonce))
    }

    pub fn open_response(&self, sealed: &str) -> Result<PairingResponse> {
        self.open(sealed, RESPONSE_AAD)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes() {
        for _ in 0..20 {
            let code = generate_code();
            assert_eq!(normalize_code(&code).as_deref(), Some(code.as_str()));
            assert_eq!(display_code(&code).len(), 9);
        }
    }

    #[test]
    fn spake_with_the_same_code_agrees() {
        let a = Pake::start(Side::SignedIn, "K7QM-4XPA").unwrap();
        let b = Pake::start(Side::New, "k7qm4xpa").unwrap();
        let (a_msg, b_msg) = (a.message.clone(), b.message.clone());
        let ka = a.finish(&b_msg, "p1").unwrap();
        let kb = b.finish(&a_msg, "p1").unwrap();
        assert_eq!(ka.bytes(), kb.bytes());
        let request = PairingRequest {
            public_key: "pk".into(),
            device_name: "Pixel".into(),
        };
        assert_eq!(
            kb.open_request(&ka.seal_request(&request).unwrap())
                .unwrap(),
            request
        );

        let c = Pake::start(Side::SignedIn, "K7QM-4XPB").unwrap();
        let d = Pake::start(Side::New, "K7QM-4XPA").unwrap();
        let (c_msg, d_msg) = (c.message.clone(), d.message.clone());
        let kc = c.finish(&d_msg, "p1").unwrap();
        let kd = d.finish(&c_msg, "p1").unwrap();
        assert!(matches!(
            kc.open_request(&kd.seal_request(&request).unwrap()),
            Err(Error::WrongKeyOrCorrupted)
        ));
    }

    #[test]
    fn qr_codes() {
        let invite = PairingInvite {
            server_url: "http://10.0.2.2:18080".into(),
            username: "änn".into(),
            code: "K7QM4XPA".into(),
        };
        assert_eq!(
            PairingInvite::parse(&invite.qr_payload()),
            Some(invite.clone())
        );
        assert_eq!(PairingInvite::parse("https://example.org"), None);
        let (width, modules) = qr_matrix(&invite.qr_payload()).unwrap();
        assert_eq!(modules.len(), width * width);
    }
}
