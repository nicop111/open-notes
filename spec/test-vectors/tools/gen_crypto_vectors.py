#!/usr/bin/env python3
"""Regenerates spec/test-vectors/crypto/*.json with fixed inputs.

An independent implementation (Python `cryptography`), so the vectors check every client
instead of just mirroring one of them. Output is deterministic.
"""
import base64, hashlib, json, pathlib
from cryptography.hazmat.primitives.ciphers.aead import AESGCM

OUT = pathlib.Path(__file__).resolve().parent.parent / "crypto"
b64 = lambda b: base64.b64encode(b).decode()
seq = lambda start, n: bytes((start + i) % 256 for i in range(n))


def aead(key, nonce, plaintext, aad=None):
    return nonce + AESGCM(key).encrypt(nonce, plaintext, aad)


def aes_gcm_vectors():
    key = seq(0x00, 32)
    cases = [
        ("empty plaintext", seq(0xA0, 12), b""),
        ("short UTF-8 text", seq(0xB0, 12), "Groceries – Milk 🥛".encode()),
        ("binary, more than one AES block", seq(0xC0, 12), seq(0x10, 100)),
    ]
    return {
        "description": "AES-256-GCM blobs as used for attachment files and wrapped keys: "
                       "blob = nonce (12 bytes) || ciphertext || tag (16 bytes). All values hex.",
        "cases": [
            {"name": name, "key": key.hex(), "nonce": nonce.hex(), "plaintext": pt.hex(),
             "blob": aead(key, nonce, pt).hex()}
            for name, nonce, pt in cases
        ],
    }


def password_wrap_vectors():
    cases = []
    for name, password, iterations, salt, nonce, data_key in [
        ("ASCII password", "correct-horse-1", 1000, seq(0x20, 16), seq(0x40, 12), seq(0x60, 32)),
        ("non-ASCII password (UTF-8)", "pässwört 🔑", 1000, seq(0x30, 16), seq(0x50, 12), seq(0x70, 32)),
    ]:
        derived = hashlib.pbkdf2_hmac("sha256", password.encode(), salt, iterations, 32)
        cases.append({
            "name": name,
            "password": password,
            "derivedKey": derived.hex(),
            "dataKey": data_key.hex(),
            "key": {"kdf": "pbkdf2-sha256", "iterations": iterations, "salt": b64(salt),
                    "wrappedKey": b64(aead(derived, nonce, data_key)), "hint": None},
        })
    return {
        "description": "Password-wrapped data key object (spec/CRYPTO.md, \"password\" in the key file and "
                       "\"key\" in .onbackup). derivedKey = PBKDF2-HMAC-SHA256(UTF-8 password, salt, iterations, 32); "
                       "unwrapping key.wrappedKey with it yields dataKey. Iterations are low to keep tests fast.",
        "cases": cases,
    }


for name, data in [("aes-gcm.json", aes_gcm_vectors()), ("password-wrap.json", password_wrap_vectors())]:
    (OUT / name).write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    print("wrote", OUT / name)
