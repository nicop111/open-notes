# Open Notes encryption (v1)

How Open Notes encrypts data. Applies to every client; the record formats themselves are in
[FORMAT.md](FORMAT.md). Fixtures for all primitives are in
[test-vectors/crypto/](test-vectors/crypto/).

## Primitives

| Purpose | Algorithm |
| --- | --- |
| Symmetric encryption | AES-256-GCM, random 12 byte nonce, 16 byte tag. Blob layout `nonce \|\| ciphertext \|\| tag`. |
| Password KDF | PBKDF2-HMAC-SHA256, 32 byte output, 16 byte random salt, iterations stored next to the salt (currently 210000). For sync: Argon2id (RFC 9106, version 0x13), parameters stored next to the salt. |
| Key splitting | HKDF-SHA256 (RFC 5869), empty salt, 32 byte output. |
| Binary in JSON | Standard Base64 with padding. |

## Encryption at rest

All local data is always encrypted. How a client stores it locally is up to the platform (the
Android layout is shown below); what must be identical everywhere is the data key, the attachment
blob layout, the password-wrapped key object and the backup format.

- **Data key**: a random 256 bit key per installation (later: per account).
- **Database** (Android): SQLCipher 4 with the data key as raw key (`PRAGMA key = "x'<hex>'"`). This covers
  notes, folders, tags and the full text index.
- **Attachment files**: `nonce (12 bytes) || AES-256-GCM(dataKey, bytes) || tag (16 bytes)`.
- **Key file** (Android) `files/encryption.json`:

```json
{ "version": 1,
  "device":   { "nonce": "…", "wrappedKey": "…" },
  "password": { "kdf": "pbkdf2-sha256", "iterations": 210000, "salt": "…", "wrappedKey": "…", "hint": null } }
```

`device` is the data key encrypted (AES-GCM) with a non-exportable Android Keystore key, so the app
opens without a password. `password` (optional until the user sets it) is
`nonce || AES-256-GCM(PBKDF2-SHA256(password, salt, iterations, 32 bytes), dataKey) || tag`, all
Base64. It is the only copy usable on other devices; without the password the data cannot be
recovered elsewhere. Changing the password only rewrites this field.

## Encrypted backup (`.onbackup`)

```
OPENNOTES-ENCRYPTED-BACKUP\n
{"format":"open-notes-encrypted-backup","version":1,"key":<password object as above>}\n
<12 byte nonce><AES-256-GCM(dataKey, plain backup zip) with 16 byte tag appended>
```

To open: derive the password key, decrypt `key.wrappedKey` to get the data key, decrypt the body to
get the regular backup zip described in [FORMAT.md](FORMAT.md#backup-archive).

## Account keys for sync

See [SYNC.md](SYNC.md#accounts-and-keys). The account key (random, 256 bit) is the key for
envelopes and blobs on the server; devices keep their own data key locally.

**Derivation from the encryption password** (one expensive step, then two cheap ones):

```
master      = Argon2id(password UTF-8, salt, memoryKiB, passes, parallelism, 32 bytes)
wrappingKey = HKDF-SHA256(ikm = master, salt = empty, info = "open-notes/wrapping-key/v1", 32 bytes)
authKey     = HKDF-SHA256(ikm = master, salt = empty, info = "open-notes/auth-key/v1", 32 bytes)
```

The **wrapped account key** stored on the server (and returned to joining devices):

```json
{ "kdf": "argon2id", "memoryKiB": 65536, "passes": 3, "parallelism": 1,
  "salt": "…", "wrappedKey": "…" }
```

- `wrappedKey` = Base64 of `nonce || AES-256-GCM(wrappingKey, accountKey) || tag` (no associated
  data), `salt` = Base64 of 16 random bytes.
- New wrapped keys use **64 MiB, 3 passes, parallelism 1**. Readers accept any parameters; servers
  enforce a minimum (default 19 MiB, 2 passes).
- **No `hint`**: clients never upload one and the server rejects a wrapped key that has it.
- `authKey` goes to the server (Base64) at registration and login; the server stores only an
  Argon2id hash of it (its own salt and parameters). Knowing `authKey` does not reveal
  `wrappingKey`.
- Changing the password: new salt, new `wrappingKey` and `authKey`; the account key stays.

The local key file and encrypted backups still use `pbkdf2-sha256`; readers of password-wrapped
keys that see `"kdf": "argon2id"` derive `wrappingKey` as above. Fixtures:
[test-vectors/sync/key-derivation.json](test-vectors/sync/key-derivation.json).

## Envelopes and blobs

`nonce || AES-256-GCM(accountKey, payload, associatedData) || tag` – the payload and associated
data are defined in [SYNC.md](SYNC.md#encrypted-envelope). Fixtures:
[test-vectors/sync/envelopes.json](test-vectors/sync/envelopes.json).

## Legacy: locked notes

Version 0.1 could lock single notes (`"locked": {…}` with an empty `document`, AES-256-GCM with a
PBKDF2-SHA256 key from a per-note salt). This was replaced by encrypting all data (see
[Encryption at rest](#encryption-at-rest)). Clients must still read the field so such notes can be
converted with their old password; new data never contains it.
