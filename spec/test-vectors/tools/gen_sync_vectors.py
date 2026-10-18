#!/usr/bin/env python3
"""Regenerates the crypto parts of spec/test-vectors/sync/ (key-derivation.json, envelopes.json).

An independent implementation (Python `cryptography`) of spec/CRYPTO.md "Account keys for sync"
and spec/SYNC.md "Encrypted envelope". Output is deterministic. The merge vectors in the same
folder are maintained by hand and checked by the Rust core.
"""
import base64, json, pathlib
from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

OUT = pathlib.Path(__file__).resolve().parent.parent / "sync"
b64 = lambda b: base64.b64encode(b).decode()
seq = lambda start, n: bytes((start + i) % 256 for i in range(n))


def aead(key, nonce, plaintext, aad=None):
    return nonce + AESGCM(key).encrypt(nonce, plaintext, aad)


def hkdf(master, info):
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=info.encode()).derive(master)


def key_derivation_vectors():
    cases = []
    for name, password, memory, passes, lanes, salt, nonce, account_key in [
        ("ASCII password", "correct-horse-1", 256, 2, 1, seq(0x20, 16), seq(0x40, 12), seq(0x60, 32)),
        ("non-ASCII password, parallelism 2", "pässwört 🔑", 512, 1, 2, seq(0x30, 16), seq(0x50, 12), seq(0x70, 32)),
    ]:
        master = Argon2id(salt=salt, length=32, iterations=passes, lanes=lanes, memory_cost=memory).derive(password.encode())
        wrapping = hkdf(master, "open-notes/wrapping-key/v1")
        auth = hkdf(master, "open-notes/auth-key/v1")
        cases.append({
            "name": name,
            "password": password,
            "masterKey": master.hex(),
            "wrappingKey": wrapping.hex(),
            "authKey": auth.hex(),
            "accountKey": account_key.hex(),
            "key": {"kdf": "argon2id", "memoryKiB": memory, "passes": passes, "parallelism": lanes,
                    "salt": b64(salt), "wrappedKey": b64(aead(wrapping, nonce, account_key))},
        })
    return {
        "description": "Account key derivation (spec/CRYPTO.md, \"Account keys for sync\"). masterKey = Argon2id(UTF-8 password, "
                       "salt, memoryKiB, passes, parallelism, 32); wrappingKey/authKey = HKDF-SHA256(masterKey, empty salt, "
                       "info \"open-notes/wrapping-key/v1\" / \"open-notes/auth-key/v1\", 32). Unwrapping key.wrappedKey "
                       "with wrappingKey yields accountKey. Parameters are low to keep tests fast. Binary values hex, "
                       "except inside key (Base64).",
        "cases": cases,
    }


def envelope_vectors():
    key = seq(0x80, 32)
    note = {"id": "5d1f8a8e-3c2b-4f7a-9e61-0b2d4c6e8f10", "folderId": None, "document": {"version": 1, "blocks": [
        {"type": "text", "id": "b1", "style": "title", "content": {"text": "Groceries", "spans": []}, "checked": False,
         "indent": 0, "collapsed": False}]},
        "pinned": False, "createdAt": 1760000000000, "updatedAt": 1760000000000, "revision": 3}
    folder = {"id": "f-1", "name": "Work 🗂", "sortOrder": 1, "createdAt": 1, "updatedAt": 2, "revision": 1}
    cases = []
    for name, rtype, rid, kind, revision, record, nonce in [
        ("note snapshot", "note", note["id"], "snapshot", 1, note, seq(0x90, 12)),
        ("folder snapshot, later revision", "folder", "f-1", "snapshot", 17, folder, seq(0xA0, 12)),
    ]:
        aad = f"open-notes/envelope/v1\n{rtype}\n{rid}\n{kind}\n{revision}".encode()
        payload = b"\x00" + json.dumps(record, ensure_ascii=False, separators=(",", ":")).encode()
        cases.append({"name": name, "type": rtype, "id": rid, "kind": kind, "revision": revision,
                      "nonce": nonce.hex(), "associatedData": aad.hex(), "payload": payload.hex(),
                      "record": record, "ciphertext": b64(aead(key, nonce, payload, aad))})
    blob_id = "a-77"
    blob = seq(0x00, 40)
    blob_aad = f"open-notes/blob/v1\n{blob_id}".encode()
    return {
        "description": "Envelope and blob encryption (spec/SYNC.md, \"Encrypted envelope\"). payload = encoding byte 0 + "
                       "UTF-8 JSON of record; ciphertext = Base64(nonce || AES-256-GCM(accountKey, payload, associatedData) "
                       "|| tag). A reader decrypts ciphertext with the associated data built from type/id/kind/revision and "
                       "must get payload; the wrong revision must fail. Other binary values hex.",
        "accountKey": key.hex(),
        "cases": cases,
        "blobs": [{"name": "attachment blob", "id": blob_id, "nonce": seq(0xB0, 12).hex(),
                   "associatedData": blob_aad.hex(), "bytes": blob.hex(),
                   "blob": aead(key, seq(0xB0, 12), blob, blob_aad).hex()}],
    }


for name, data in [("key-derivation.json", key_derivation_vectors()), ("envelopes.json", envelope_vectors())]:
    (OUT / name).write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    print("wrote", OUT / name)
