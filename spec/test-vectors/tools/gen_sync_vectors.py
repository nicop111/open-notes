#!/usr/bin/env python3
"""Regenerates the crypto parts of spec/test-vectors/sync/ (accounts.json, envelopes.json, lan.json).

An independent implementation (Python `cryptography`) of spec/CRYPTO.md "Accounts (protocol 2)"
and spec/SYNC.md "Encrypted envelope". Output is deterministic. SPAKE2 itself is not covered (no
independent implementation at hand); the pairing vectors start from its output. The merge vectors
in the same folder are maintained by hand and checked by the Rust core.
"""
import base64, hashlib, json, pathlib
from compression import zstd  # Python 3.14+, libzstd
from cryptography.hazmat.primitives import hashes, serialization
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.argon2 import Argon2id
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

OUT = pathlib.Path(__file__).resolve().parent.parent / "sync"
WORDS = (pathlib.Path(__file__).resolve().parent.parent.parent / "bip39-english.txt").read_text().split()
assert len(WORDS) == 2048
b64 = lambda b: base64.b64encode(b).decode()
seq = lambda start, n: bytes((start + i) % 256 for i in range(n))
compact = lambda value: json.dumps(value, ensure_ascii=False, separators=(",", ":"))


def aead(key, nonce, plaintext, aad=None):
    return nonce + AESGCM(key).encrypt(nonce, plaintext, aad)


def hkdf(ikm, info, salt=None):
    return HKDF(algorithm=hashes.SHA256(), length=32, salt=salt, info=info.encode()).derive(ikm)


def words(entropy):
    bits = int.from_bytes(entropy, "big") << 4 | hashlib.sha256(entropy).digest()[0] >> 4
    return [WORDS[(bits >> (11 * (11 - i))) & 0x7FF] for i in range(12)]


def passphrase_keys(entropy, salt, memory, passes, lanes):
    master = Argon2id(salt=salt, length=32, iterations=passes, lanes=lanes, memory_cost=memory).derive(entropy)
    return master, hkdf(master, "open-notes/passphrase/wrapping-key/v2"), hkdf(master, "open-notes/passphrase/auth-key/v2")


def raw(public_key):
    return public_key.public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)


def account_vectors():
    passphrases = []
    for name, entropy, typed, salt, memory, passes, lanes in [
        ("all zero", bytes(16), None, seq(0x20, 16), 256, 2, 1),
        ("sequence, typed with 4-letter prefixes and odd spacing", seq(0x10, 16), "prefix", seq(0x30, 16), 512, 1, 2),
        ("random-looking", hashlib.sha256(b"open-notes").digest()[:16], "upper", seq(0x40, 16), 64, 1, 1),
    ]:
        w = words(entropy)
        if typed == "prefix":
            text = "  " + ",  ".join(x[:4] for x in w) + "\n"
        elif typed == "upper":
            text = "-".join(x.upper() for x in w)
        else:
            text = " ".join(w)
        master, wrapping, auth = passphrase_keys(entropy, salt, memory, passes, lanes)
        passphrases.append({
            "name": name, "entropy": entropy.hex(), "words": w, "typed": text,
            "kdf": {"kdf": "argon2id", "memoryKiB": memory, "passes": passes, "parallelism": lanes, "salt": b64(salt)},
            "masterKey": master.hex(), "wrappingKey": wrapping.hex(), "authKey": auth.hex(),
        })
    invalid = [
        " ".join(words(bytes(16))[:11] + ["abandon"]),
        " ".join(words(bytes(16))[:11]),
        " ".join(words(bytes(16))[:11] + ["notaword"]),
        " ".join(words(bytes(16))[:11] + ["ab"]),
    ]

    keyring = {"current": 2, "keys": [{"version": 1, "key": b64(seq(0x60, 32))},
                                      {"version": 2, "key": b64(seq(0x80, 32))}]}
    keyring_json = compact(keyring).encode()
    current_only = {"current": 2, "keys": [{"version": 2, "key": b64(seq(0x80, 32))}]}
    entropy, salt = seq(0x10, 16), seq(0x50, 16)
    _, wrapping, _ = passphrase_keys(entropy, salt, 128, 1, 1)
    wrapped = {"kdf": "argon2id", "memoryKiB": 128, "passes": 1, "parallelism": 1, "salt": b64(salt),
               "keyring": b64(aead(wrapping, seq(0x40, 12), compact(current_only).encode(), b"open-notes/keyring/v2"))}

    device = X25519PrivateKey.from_private_bytes(seq(0xC0, 32))
    ephemeral = X25519PrivateKey.from_private_bytes(seq(0xE0, 32))
    device_pub, eph_pub = raw(device.public_key()), raw(ephemeral.public_key())
    shared = ephemeral.exchange(X25519PublicKey.from_public_bytes(device_pub))
    box_key = hkdf(shared, "open-notes/key-box/v2", salt=eph_pub + device_pub)
    key_box = {"ephemeralKey": b64(eph_pub),
               "box": b64(aead(box_key, seq(0x50, 12), keyring_json, b"open-notes/key-box/v2"))}

    spake_key = seq(0x70, 32)
    pairing_id = "3f2a6c1e-8d4b-4c2a-9e1f-5b7d0a9c8e21"
    session = hkdf(spake_key, "open-notes/pairing/v2/" + pairing_id)
    request = {"publicKey": b64(device_pub), "deviceName": "Pixel 8"}
    response = {"accountId": "acc-1", "username": "ann", "keyring": keyring}
    return {
        "description": "Accounts of protocol 2 (spec/CRYPTO.md, \"Accounts (protocol 2)\"). passphrases: entropy -> 12 "
                       "BIP-39 words (spec/bip39-english.txt), typed -> the same entropy, masterKey = Argon2id(entropy, "
                       "kdf.salt, kdf parameters), wrappingKey/authKey = HKDF-SHA256(masterKey, no salt, info). "
                       "invalidPassphrases must be rejected. keyring: wrappedKeyring holds only the current key of "
                       "keyring, wrapped with the wrapping key of entropy and its own salt/parameters (low to keep tests "
                       "fast) and the given nonce. keyBox: the "
                       "keyring sealed to devicePublicKey with the given ephemeral private key; a reader opens it with "
                       "devicePrivateKey. pairing: codes normalize as listed (null = invalid); sessionKey = "
                       "HKDF-SHA256(spakeKey, no salt, info \"open-notes/pairing/v2/\" + pairingId); request/response "
                       "sealed with the given nonces. Binary values hex unless named Base64 by the spec.",
        "passphrases": passphrases,
        "invalidPassphrases": invalid,
        "keyring": {"keyring": keyring, "keyringJson": keyring_json.decode(), "entropy": entropy.hex(),
                    "nonce": seq(0x40, 12).hex(), "wrappedKeyring": wrapped},
        "keyBox": {"devicePrivateKey": seq(0xC0, 32).hex(), "devicePublicKey": b64(device_pub),
                   "ephemeralPrivateKey": seq(0xE0, 32).hex(), "nonce": seq(0x50, 12).hex(),
                   "boxKey": box_key.hex(), "keyBox": key_box},
        "pairing": {
            "codes": [["k7qm-4xpa", "K7QM4XPA"], ["K7QM 4XPA", "K7QM4XPA"], ["oil1-OIL1", "0111011" + "1"],
                      ["K7QM-4XP", None], ["K7QM-4XPAA", None], ["K7QM-4XPU", None]],
            "spakeKey": spake_key.hex(), "pairingId": pairing_id, "sessionKey": session.hex(),
            "requestNonce": seq(0x01, 12).hex(), "request": request,
            "sealedRequest": b64(aead(session, seq(0x01, 12), compact(request).encode(), b"open-notes/pairing/v2/request")),
            "responseNonce": seq(0x02, 12).hex(), "response": response,
            "sealedResponse": b64(aead(session, seq(0x02, 12), compact(response).encode(), b"open-notes/pairing/v2/response")),
            "qr": {"server": "https://notes.example.org", "username": "ann b", "code": "K7QM4XPA",
                   "payload": "opennotes-pair:2?server=https%3A%2F%2Fnotes.example.org&user=ann%20b&code=K7QM4XPA"},
        },
    }


def envelope_vectors():
    key = seq(0x80, 32)
    note = {"id": "5d1f8a8e-3c2b-4f7a-9e61-0b2d4c6e8f10", "folderId": None, "document": {"version": 1, "blocks": [
        {"type": "text", "id": "b1", "style": "title", "content": {"text": "Groceries", "spans": []}, "checked": False,
         "indent": 0, "collapsed": False}]},
        "pinned": False, "createdAt": 1760000000000, "updatedAt": 1760000000000, "revision": 3}
    folder = {"id": "f-1", "name": "Work 🗂", "sortOrder": 1, "createdAt": 1, "updatedAt": 2, "revision": 1}
    long_note = {"id": "9a0c3d52-7e14-4b8f-a1d2-3c4e5f607182", "folderId": None, "document": {"version": 1, "blocks": [
        {"type": "text", "id": f"b{i}", "style": "body", "content": {"text": f"Line {i}: milk, eggs, bread and coffee", "spans": []},
         "checked": False, "indent": 0, "collapsed": False} for i in range(60)]},
        "pinned": False, "createdAt": 1760000000000, "updatedAt": 1760000000500, "revision": 9}
    cases = []
    for name, rtype, rid, kind, revision, key_version, record, nonce in [
        ("note snapshot", "note", note["id"], "snapshot", 1, 1, note, seq(0x90, 12)),
        ("folder snapshot, later revision and key", "folder", "f-1", "snapshot", 17, 3, folder, seq(0xA0, 12)),
        ("long note, zstd-compressed payload", "note", long_note["id"], "snapshot", 4, 1, long_note, seq(0xC0, 12)),
    ]:
        aad = f"open-notes/envelope/v2\n{rtype}\n{rid}\n{kind}\n{revision}\n{key_version}".encode()
        text = json.dumps(record, ensure_ascii=False, separators=(",", ":")).encode()
        payload = b"\x01" + zstd.compress(text, level=3) if len(text) > 1024 else b"\x00" + text
        cases.append({"name": name, "type": rtype, "id": rid, "kind": kind, "revision": revision,
                      "keyVersion": key_version,
                      "nonce": nonce.hex(), "associatedData": aad.hex(), "payload": payload.hex(),
                      "record": record, "ciphertext": b64(aead(key, nonce, payload, aad))})
    blob_id = "a-77"
    blob = seq(0x00, 40)
    blob_aad = f"open-notes/blob/v2\n{blob_id}\n2".encode()
    return {
        "description": "Envelope and blob encryption (spec/SYNC.md, \"Encrypted envelope\", protocol 2). payload = encoding "
                       "byte 0 + UTF-8 JSON of record, or for records over 1 KB byte 1 + zstd frame of that JSON (any compression level, "
                       "here libzstd level 3; readers must accept any valid frame, so sealing reproduces ciphertext only "
                       "for encoding 0); ciphertext = Base64(nonce || AES-256-GCM(accountKey, payload, "
                       "associatedData) || tag). A reader decrypts ciphertext with the associated data built from "
                       "type/id/kind/revision/keyVersion and must get payload; the wrong revision or key version must "
                       "fail. blob = keyVersion (4 bytes big-endian) || nonce || AES-256-GCM(accountKey, bytes, "
                       "associatedData) || tag. The same accountKey is used for every keyVersion here. Other binary "
                       "values hex.",
        "accountKey": key.hex(),
        "cases": cases,
        "blobs": [{"name": "attachment blob", "id": blob_id, "keyVersion": 2, "nonce": seq(0xB0, 12).hex(),
                   "associatedData": blob_aad.hex(), "bytes": blob.hex(),
                   "blob": ((2).to_bytes(4, "big") + aead(key, seq(0xB0, 12), blob, blob_aad)).hex()}],
    }


def lan_vectors():
    import datetime, hmac
    keys = [seq(0x40, 32), seq(0x90, 32)]
    epoch = datetime.date(1970, 1, 1)
    tags = []
    for key in keys:
        for days in (20761, 20762):
            date = (epoch + datetime.timedelta(days=days)).isoformat()
            tag = hmac.new(key, b"open-notes/lan/discovery/v1\n" + date.encode(), hashlib.sha256).digest()[:8]
            tags.append({"accountKey": key.hex(), "days": days, "date": date, "tag": tag.hex()})
    a, b = seq(0x10, 32), seq(0x10, 31) + b"\x11"
    from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
    raw_pub = lambda k: k.public_key().public_bytes(serialization.Encoding.Raw, serialization.PublicFormat.Raw)
    admin_keys = []
    for master in (seq(0x01, 32), seq(0xA0, 32)):
        seed = hkdf(master, "open-notes/lan/admin-key/v1")
        admin_keys.append({"master": master.hex(), "seed": seed.hex(),
                           "publicKey": b64(raw_pub(Ed25519PrivateKey.from_private_bytes(seed)))})
    signer = Ed25519PrivateKey.from_private_bytes(bytes.fromhex(admin_keys[0]["seed"]))
    epoch = {"serial": 2, "keyVersion": 1, "adminKey": admin_keys[1]["publicKey"], "adminDevice": b64(seq(0x30, 32)),
             "kdf": {"salt": b64(seq(0x60, 16)), "memoryKiB": 65536, "passes": 3, "parallelism": 1},
             "devices": [{"peerKey": b64(seq(0x30, 32)), "name": "Laptop"}, {"peerKey": b64(seq(0x50, 32)), "name": "Phone – é"}],
             "removed": [b64(seq(0x70, 32))], "server": None, "future": {"z": 1, "a": [2, 1]}}
    group_id = "0b9c3c1e-5c43-4d5e-9a57-1f0e2d3c4b5a"
    signed = ("open-notes/lan/epoch/v1\n" + group_id + "\n" +
              json.dumps(epoch, sort_keys=True, separators=(",", ":"), ensure_ascii=False)).encode()
    epochs = [{"groupId": group_id, "signerPublicKey": admin_keys[0]["publicKey"], "epoch": epoch,
               "signedBytes": signed.decode(), "signature": b64(signer.sign(signed))}]
    return {
        "description": "LAN sync (spec/CRYPTO.md, \"LAN transport and local groups\"). psk = HKDF-SHA256(ikm = accountKey, "
                       "salt = empty, info = \"open-notes/lan/psk/v1\"); tag = first 8 bytes of HMAC-SHA256(accountKey, "
                       "\"open-notes/lan/discovery/v1\\n\" + date) as hex, date = UTC YYYY-MM-DD of days since 1970-01-01; "
                       "preamble = ASCII \"opennotes-lan/1\" + keyVersion (4 bytes big-endian); the device with the higher "
                       "public key (unsigned bytes) is the host. adminKeys: seed = HKDF-SHA256(master, info = "
                       "\"open-notes/lan/admin-key/v1\"), publicKey = its Ed25519 public key (Base64). epochs: signedBytes = "
                       "\"open-notes/lan/epoch/v1\\n\" + groupId + \"\\n\" + canonical JSON of the epoch without signature "
                       "(keys sorted, no whitespace; unknown fields like \"future\" included), signature = Ed25519 (Base64). "
                       "Binary values hex.",
        "psk": [{"accountKey": k.hex(), "psk": hkdf(k, "open-notes/lan/psk/v1").hex()} for k in keys],
        "discoveryTags": tags,
        "preambles": [{"keyVersion": v, "preamble": (b"opennotes-lan/1" + v.to_bytes(4, "big")).hex()} for v in (1, 258)],
        "roles": [{"own": a.hex(), "other": b.hex(), "host": a > b}, {"own": b.hex(), "other": a.hex(), "host": b > a}],
        "adminKeys": admin_keys,
        "epochs": epochs,
    }


for name, data in [("accounts.json", account_vectors()), ("envelopes.json", envelope_vectors()), ("lan.json", lan_vectors())]:
    (OUT / name).write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")
    print("wrote", OUT / name)
