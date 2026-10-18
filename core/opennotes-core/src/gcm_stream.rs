//! Streaming AES-256-GCM producing exactly the blob layout of [`crate::crypto::encrypt`]
//! (`nonce || ciphertext || tag`), so large files never have to fit in memory.
//!
//! GCM (NIST SP 800-38D) with a 96 bit nonce: `J0 = nonce || 1`, the payload is AES-CTR from
//! `J0 + 1`, and `tag = GHASH_H(aad, ciphertext) xor AES_K(J0)` with `H = AES_K(0)`.

use std::io::{Read, Write};

use aes::Aes256;
use aes::cipher::{BlockEncrypt, KeyInit, KeyIvInit, StreamCipher};
use ghash::GHash;
use ghash::universal_hash::UniversalHash;

use crate::crypto::{KEY_BYTES, NONCE_BYTES, TAG_BYTES, random_bytes};
use crate::error::{Error, Result};

const CHUNK: usize = 64 * 1024;

struct Gcm {
    ctr: ctr::Ctr32BE<Aes256>,
    ghash: GHash,
    /// Ciphertext bytes not yet hashed (less than one block).
    pending: Vec<u8>,
    tag_mask: [u8; 16],
    aad_len: u64,
    text_len: u64,
}

impl Gcm {
    fn new(key: &[u8], nonce: &[u8], aad: &[u8]) -> Result<Self> {
        if key.len() != KEY_BYTES || nonce.len() != NONCE_BYTES {
            return Err(Error::InvalidData(
                "key must be 32 bytes and nonce 12 bytes".into(),
            ));
        }
        let aes = Aes256::new_from_slice(key).expect("key length checked");
        let mut h = aes::Block::default();
        aes.encrypt_block(&mut h);
        let mut j0 = [0u8; 16];
        j0[..NONCE_BYTES].copy_from_slice(nonce);
        j0[15] = 1;
        let mut mask = aes::Block::from(j0);
        aes.encrypt_block(&mut mask);
        let mut counter = j0;
        counter[15] = 2;
        let mut ghash = GHash::new(&h);
        ghash.update_padded(aad);
        Ok(Gcm {
            ctr: ctr::Ctr32BE::<Aes256>::new_from_slices(key, &counter).expect("lengths checked"),
            ghash,
            pending: Vec::with_capacity(16),
            tag_mask: mask.into(),
            aad_len: aad.len() as u64,
            text_len: 0,
        })
    }

    fn hash_ciphertext(&mut self, mut data: &[u8]) {
        self.text_len += data.len() as u64;
        if !self.pending.is_empty() {
            let take = (16 - self.pending.len()).min(data.len());
            self.pending.extend_from_slice(&data[..take]);
            data = &data[take..];
            if self.pending.len() == 16 {
                self.ghash
                    .update(&[ghash::Block::clone_from_slice(&self.pending)]);
                self.pending.clear();
            }
        }
        let full = data.len() / 16 * 16;
        let blocks: Vec<ghash::Block> = data[..full]
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| ghash::Block::from(*b))
            .collect();
        self.ghash.update(&blocks);
        self.pending.extend_from_slice(&data[full..]);
    }

    fn tag(mut self) -> [u8; TAG_BYTES] {
        self.ghash.update_padded(&self.pending);
        let mut lengths = [0u8; 16];
        lengths[..8].copy_from_slice(&(self.aad_len * 8).to_be_bytes());
        lengths[8..].copy_from_slice(&(self.text_len * 8).to_be_bytes());
        self.ghash.update(&[ghash::Block::from(lengths)]);
        let mut tag: [u8; 16] = self.ghash.finalize().into();
        tag.iter_mut().zip(self.tag_mask).for_each(|(t, m)| *t ^= m);
        tag
    }
}

/// A writer that encrypts everything written to it into `inner` as `nonce || ciphertext || tag`.
/// Call [`GcmWriter::finish`] to write the tag; dropping it without finishing leaves an
/// incomplete (undecryptable) blob.
pub struct GcmWriter<W: Write> {
    gcm: Gcm,
    inner: W,
    buffer: Vec<u8>,
}

impl<W: Write> GcmWriter<W> {
    pub fn new(key: &[u8], aad: &[u8], inner: W) -> Result<Self> {
        Self::with_nonce(key, &random_bytes(NONCE_BYTES), aad, inner)
    }

    pub(crate) fn with_nonce(key: &[u8], nonce: &[u8], aad: &[u8], mut inner: W) -> Result<Self> {
        let gcm = Gcm::new(key, nonce, aad)?;
        inner.write_all(nonce)?;
        Ok(GcmWriter {
            gcm,
            inner,
            buffer: Vec::new(),
        })
    }

    /// Writes the authentication tag and returns the inner writer.
    pub fn finish(mut self) -> Result<W> {
        let tag = self.gcm.tag();
        self.inner.write_all(&tag)?;
        self.inner.flush()?;
        Ok(self.inner)
    }
}

impl<W: Write> Write for GcmWriter<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let data = &data[..data.len().min(CHUNK)];
        self.buffer.clear();
        self.buffer.extend_from_slice(data);
        self.gcm.ctr.apply_keystream(&mut self.buffer);
        self.gcm.hash_ciphertext(&self.buffer);
        self.inner.write_all(&self.buffer)?;
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

/// Encrypts everything from `input` to `output` as `nonce || ciphertext || tag`.
pub fn encrypt_stream(
    key: &[u8],
    aad: &[u8],
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Result<()> {
    encrypt_stream_with_nonce(key, &random_bytes(NONCE_BYTES), aad, input, output)
}

pub(crate) fn encrypt_stream_with_nonce(
    key: &[u8],
    nonce: &[u8],
    aad: &[u8],
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Result<()> {
    let mut writer = GcmWriter::with_nonce(key, nonce, aad, output)?;
    std::io::copy(input, &mut writer)?;
    writer.finish()?;
    Ok(())
}

/// Decrypts `nonce || ciphertext || tag` from `input` to `output`.
///
/// Plaintext is written *before* the tag can be checked. On any error the caller must discard
/// everything written to `output` (e.g. decrypt into a temporary file and delete it).
pub fn decrypt_stream(
    key: &[u8],
    aad: &[u8],
    input: &mut dyn Read,
    output: &mut dyn Write,
) -> Result<()> {
    let mut nonce = [0u8; NONCE_BYTES];
    input
        .read_exact(&mut nonce)
        .map_err(|_| Error::WrongKeyOrCorrupted)?;
    let mut gcm = Gcm::new(key, &nonce, aad)?;
    // Always keep the last TAG_BYTES bytes back: they may be the tag.
    let mut held: Vec<u8> = Vec::with_capacity(CHUNK + TAG_BYTES);
    let mut buffer = vec![0u8; CHUNK];
    loop {
        let n = input.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        held.extend_from_slice(&buffer[..n]);
        if held.len() > TAG_BYTES {
            let ready = held.len() - TAG_BYTES;
            let mut chunk: Vec<u8> = held.drain(..ready).collect();
            gcm.hash_ciphertext(&chunk);
            gcm.ctr.apply_keystream(&mut chunk);
            output.write_all(&chunk)?;
        }
    }
    if held.len() != TAG_BYTES {
        return Err(Error::WrongKeyOrCorrupted);
    }
    let expected = gcm.tag();
    // Constant time comparison.
    let diff = expected
        .iter()
        .zip(&held)
        .fold(0u8, |acc, (a, b)| acc | (a ^ b));
    if diff != 0 {
        return Err(Error::WrongKeyOrCorrupted);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crypto::{decrypt, encrypt_with_nonce};

    #[test]
    fn matches_one_shot_aes_gcm() {
        let key = random_bytes(32);
        let nonce = random_bytes(12);
        for len in [
            0usize,
            1,
            15,
            16,
            17,
            31,
            32,
            100,
            CHUNK - 1,
            CHUNK,
            CHUNK + 17,
            3 * CHUNK + 5,
        ] {
            let plain = random_bytes(len);
            for aad in [&b""[..], b"note:1", &[7u8; 33]] {
                let expected = encrypt_with_nonce(&key, &nonce, &plain, aad).unwrap();
                let mut streamed = Vec::new();
                encrypt_stream_with_nonce(&key, &nonce, aad, &mut &plain[..], &mut streamed)
                    .unwrap();
                assert_eq!(streamed, expected, "len {len}");
                let mut back = Vec::new();
                decrypt_stream(&key, aad, &mut &expected[..], &mut back).unwrap();
                assert_eq!(back, plain);
                assert_eq!(decrypt(&key, &streamed, aad).unwrap(), plain);
            }
        }
    }

    #[test]
    fn rejects_tampering_and_truncation() {
        let key = random_bytes(32);
        let mut blob = Vec::new();
        encrypt_stream(&key, b"", &mut &b"hello world"[..], &mut blob).unwrap();
        let mut sink = Vec::new();
        assert!(decrypt_stream(&key, b"", &mut &blob[..blob.len() - 1], &mut sink).is_err());
        blob[14] ^= 1;
        assert!(matches!(
            decrypt_stream(&key, b"", &mut &blob[..], &mut Vec::new()),
            Err(Error::WrongKeyOrCorrupted)
        ));
        assert!(decrypt_stream(&key, b"", &mut &b"short"[..], &mut Vec::new()).is_err());
    }
}
