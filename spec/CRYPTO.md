# Open Notes encryption (v1)

How Open Notes encrypts data. Applies to every client; the record formats themselves are in
[FORMAT.md](FORMAT.md). Fixtures for all primitives are in
[test-vectors/crypto/](test-vectors/crypto/).

## Primitives

| Purpose | Algorithm |
| --- | --- |
| Symmetric encryption | AES-256-GCM, random 12 byte nonce, 16 byte tag. Blob layout `nonce \|\| ciphertext \|\| tag`. |
| Password KDF | PBKDF2-HMAC-SHA256, 32 byte output, 16 byte random salt, iterations stored next to the salt (currently 210000). |
| Key splitting | HKDF-SHA256 (RFC 5869), 32 byte output; empty salt unless stated. |
| Sync accounts | BIP-39 English word list (passphrase), X25519 (device keys, key boxes), SPAKE2 over Ed25519 (pairing). |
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
  "device":   { "nonce": "…", "wrappedKey": "…" } }
```

`device` is the data key encrypted (AES-GCM) with a non-exportable Android Keystore key, so the app
opens without a password. The desktop keeps the data key in the system keyring instead.
- **No stored encryption password** (decision 0011). The data key never leaves the device's key
  store, so a copy of the data can't be opened anywhere else; apps keep their data out of platform
  backups and device transfer. If the key is lost (data moved to another device), the app offers to
  start over; sync or a backup bring the notes back. Key files of older versions may still contain
  a `password` object; readers ignore it.
- **Password object** (used by encrypted backups):
  `{ "kdf": "pbkdf2-sha256", "iterations": 210000, "salt": "…", "wrappedKey": "…", "hint": null }`
  with `wrappedKey` = Base64 of
  `nonce || AES-256-GCM(PBKDF2-SHA256(password, salt, iterations, 32 bytes), dataKey) || tag` and
  `salt` Base64. `hint` is optional and stored unencrypted.

## Encrypted backup (`.onbackup`)

The user chooses a password (and optionally a hint) for every encrypted export; it wraps the
device's data key in the backup's password object.

```
OPENNOTES-ENCRYPTED-BACKUP\n
{"format":"open-notes-encrypted-backup","version":1,"key":<password object as above>}\n
<12 byte nonce><AES-256-GCM(dataKey, plain backup zip) with 16 byte tag appended>
```

To open: derive the password key, decrypt `key.wrappedKey` to get the data key, decrypt the body to
get the regular backup zip described in [FORMAT.md](FORMAT.md#backup-archive).

## Accounts (protocol 2)

See [SYNC.md](SYNC.md#accounts-and-keys) and
[decision 0011](decisions/0011-passphrase-device-pairing-admin-device.md). Fixtures:
[test-vectors/sync/accounts.json](test-vectors/sync/accounts.json).

### Recovery passphrase

- **12 words** from the BIP-39 English word list ([bip39-english.txt](bip39-english.txt), 2048
  words, SHA-256 `2f5eed53…3b24dbda` like the official list), encoding 16 random bytes (`entropy`) plus a
  4 bit checksum (the first 4 bits of SHA-256(entropy)), exactly as BIP-39. Only the words and
  the checksum are used: no BIP-39 seed, no PBKDF2.
- **Reading input:**
  - lower-case it and split it at everything that is not a letter;
  - a word may be shortened to its first 4 letters (unique in the list);
  - 12 words with a wrong checksum are rejected before anything is sent.
- **Keys:** one Argon2id run over the 16 entropy bytes, then HKDF. The passphrase alone is
  already too strong to guess; Argon2id is kept as a second line of defence, and it runs only
  when an account is created, a device logs in with the passphrase, or the secret is
  regenerated.

```
master      = Argon2id(entropy, salt, memoryKiB, passes, parallelism, 32 bytes)   (RFC 9106, version 0x13)
wrappingKey = HKDF-SHA256(ikm = master, salt = empty, info = "open-notes/passphrase/wrapping-key/v2", 32 bytes)
authKey     = HKDF-SHA256(ikm = master, salt = empty, info = "open-notes/passphrase/auth-key/v2", 32 bytes)
```

- `salt` is 16 random bytes, new for every wrapped keyring. New keyrings use **64 MiB, 3
  passes, parallelism 1**. Readers accept any parameters up to 1 GiB / 64 passes / 16 lanes;
  servers enforce a minimum (default 19 MiB, 2 passes).
- `authKey` goes to the server in Base64 at registration, login, admin takeover and rotation.
  The server stores only an Argon2id hash of it (its own salt and parameters). Knowing `authKey`
  reveals nothing about `wrappingKey`.

### Keyring

```json
{ "current": 2, "keys": [ { "version": 1, "key": "<Base64, 32 bytes>" },
                          { "version": 2, "key": "<Base64, 32 bytes>" } ] }
```

- `current` must be one of the versions. Readers ignore unknown fields.
- **Wrapped keyring** (stored on the server, answered to passphrase logins). It holds only the
  current key: older keys reach devices through their key boxes, and old envelopes become
  readable once they are re-encrypted.

```json
{ "kdf": "argon2id", "memoryKiB": 65536, "passes": 3, "parallelism": 1,
  "salt": "<Base64, 16 bytes>",
  "keyring": "<Base64 of nonce || AES-256-GCM(wrappingKey, keyring JSON, aad = \"open-notes/keyring/v2\") || tag>" }
```

  `POST /v1/prelogin` answers the same object without `keyring`, so a device can derive the
  auth key before it logs in.

### Device keys and key boxes

- Every device has an **X25519** key pair (RFC 7748). The public key travels as Base64 of 32
  bytes; the private key stays in the device's encrypted database.
- A **key box** seals the keyring to one device's public key `P`:
  1. Make a fresh ephemeral key pair `(e, E)` and compute `shared = X25519(e, P)`.
  2. Derive `boxKey = HKDF-SHA256(ikm = shared, salt = E || P, info = "open-notes/key-box/v2", 32 bytes)`.
  3. Write
     `{ "ephemeralKey": Base64(E), "box": Base64(nonce || AES-256-GCM(boxKey, keyring JSON, aad = "open-notes/key-box/v2") || tag) }`.

  The device opens it with `shared = X25519(p, E)`, where `p` is its private key.

### Pairing

- **Code:** 8 characters of Crockford Base32 (`0123456789ABCDEFGHJKMNPQRSTVWXYZ`, 40 bits from 5
  random bytes), shown as `XXXX-XXXX`.
  - **Reading:** upper-case, drop everything except letters and digits, read `O` as `0` and `I`
    and `L` as `1`. Anything else, or not exactly 8 characters, is invalid.
- **SPAKE2** over Ed25519 (the construction of the RustCrypto `spake2` crate, version 0.4).
  - password: the 8 normalized characters (ASCII);
  - identity A: `open-notes/pairing/v2/device` (the signed-in device);
  - identity B: `open-notes/pairing/v2/new` (the new device).

  Messages go Base64-encoded through the server.
- **Session key:**
  `sessionKey = HKDF-SHA256(ikm = SPAKE2 key, salt = empty, info = "open-notes/pairing/v2/" + pairingId, 32 bytes)`.
- **Request** (new → signed-in): Base64 of
  `nonce || AES-256-GCM(sessionKey, {"publicKey","deviceName"} JSON, aad = "open-notes/pairing/v2/request") || tag`.
- **Response** (signed-in → new): Base64 of
  `nonce || AES-256-GCM(sessionKey, {"accountId","username","keyring"} JSON, aad = "open-notes/pairing/v2/response") || tag`,
  where `keyring` is the keyring object itself.
- If either side can't decrypt, the code was wrong (or the server tampered): the pairing ends.

## LAN transport and local groups

See [SYNC.md](SYNC.md#lan-sync-and-local-groups) and
[decision 0021](decisions/0021-lan-sync-and-local-groups.md). Fixtures:
[test-vectors/sync/lan.json](test-vectors/sync/lan.json) (PSK, discovery tag, preamble, roles,
administrator key, epoch signature).

Several items below sign or seal **canonical JSON**: UTF-8, no insignificant whitespace, object
keys sorted by code point, integers without exponent, strings escaped minimally (as
`serde_json` writes them). Unknown fields are included, so they are covered too.

### LAN transport

- **Preamble:** the connecting side first sends 19 bytes in the clear:
  - the ASCII `opennotes-lan/1`;
  - the `keyVersion` it uses, as 4 bytes big-endian.

  The other side continues only if it has that key version and it is its current one or the one
  before (see [SYNC.md](SYNC.md#local-groups), regenerating); otherwise it closes the connection.
- **Handshake:** `Noise_XXpsk3_25519_ChaChaPoly_SHA256` (Noise revision 34):
  - prologue = the 19 preamble bytes;
  - static key = the device's X25519 key ([Device keys](#device-keys-and-key-boxes));
  - `psk = HKDF-SHA256(ikm = accountKey[keyVersion], salt = empty, info = "open-notes/lan/psk/v1", 32 bytes)`.

  A peer without the account key fails at the third handshake message. Each side then checks
  the other's static key against the group's device list.
- **Framing:** every Noise message is preceded by its length (2 bytes, big-endian, at most
  65535). An application message is `length (4 bytes, big-endian) ‖ kind (1 byte: 0 = JSON,
  1 = binary) ‖ content`, split over as many Noise transport messages as needed.
- The X25519 device key now serves both key boxes and Noise. The two uses never share derived
  keys: they use different HKDF labels and protocol names.

### Discovery tag

```
tag(date) = first 8 bytes of HMAC-SHA256(key = accountKey[current], "open-notes/lan/discovery/v1\n" + date)
```

`date` is the UTC date `YYYY-MM-DD`. The tag goes into the TXT record as 16 lower-case hex
characters. A device accepts the tags of today and yesterday, so clocks a few hours apart still
match.

### Administrator signing key

The recovery passphrase is read and stretched exactly as in
[Recovery passphrase](#recovery-passphrase), so one passphrase gives the wrapping key, the auth
key and the administrator key. The salt and parameters come from:

- the epoch's `kdf` in a local group;
- the wrapped keyring in a server group.

The derivation:

```
master    = Argon2id(entropy, kdf.salt, kdf.memoryKiB, kdf.passes, kdf.parallelism, 32 bytes)
adminSeed = HKDF-SHA256(ikm = master, salt = empty, info = "open-notes/lan/admin-key/v1", 32 bytes)
```

`adminSeed` is the Ed25519 secret key (RFC 8032). `epoch.adminKey` is its public key, Base64.

- **One key per group.** Connecting a server wraps the keyring with the same salt and parameters
  as the epoch's `kdf`, so the administrator key stays the same.
- **Server groups:** the account stores the public key (`adminKey`), and devices cache it.
- **Leaving the server:** the leave epoch ([SYNC.md](SYNC.md#leaving-the-server)) is the first
  epoch signed under a new chain. Members check it against the cached `adminKey`, not against an
  older epoch.

### Epoch signature

```
signature = Ed25519(signing key of the previous epoch's adminKey,
                    "open-notes/lan/epoch/v1\n" + groupId + "\n" + canonical JSON of the epoch without "signature")
```

- Epoch 1 (`serial` 1) is signed with its own `adminKey`.
- A member accepts an epoch with a higher `serial` only if the signature verifies with the
  `adminKey` of the epoch it has. Taking over the role with the passphrase signs with the same
  key, so that check still passes.
- A device that was offline over several regenerations receives the epochs it missed in order.
  Every member keeps the epochs since the oldest key version still in its keyring.

### LAN pairing

The [Pairing](#pairing) construction with its own labels:

- SPAKE2 identity A: `open-notes/lan-pairing/v1/member`; identity B: `open-notes/lan-pairing/v1/new`.
- `sessionKey = HKDF-SHA256(ikm = SPAKE2 key, salt = empty, info = "open-notes/lan-pairing/v1/" + pairingId, 32 bytes)`.
- Request: the same JSON as for server pairing, `aad = "open-notes/lan-pairing/v1/request"`.
- Response: `{ "groupId", "keyring", "group" }`, `aad = "open-notes/lan-pairing/v1/response"`.

### Sealed server tokens

When a server is connected to a local group, `epoch.server.devices[peerKey]` is built like a
[key box](#device-keys-and-key-boxes), sealed to that device's public key. The differences:

- the content is `{ "deviceId", "token" }`;
- the label for both `info` and `aad` is `open-notes/server-token/v1`.

## Envelopes and blobs

`nonce || AES-256-GCM(accountKey[keyVersion], payload, associatedData) || tag`; blobs carry
their `keyVersion` in front. The payload and associated data are defined in
[SYNC.md](SYNC.md#encrypted-envelope). Fixtures:
[test-vectors/sync/envelopes.json](test-vectors/sync/envelopes.json).

## Legacy: locked notes

Version 0.1 could lock single notes (`"locked": {…}` with an empty `document`, AES-256-GCM with a
PBKDF2-SHA256 key from a per-note salt). This was replaced by encrypting all data (see
[Encryption at rest](#encryption-at-rest)). Clients must still read the field so such notes can be
converted with their old password; new data never contains it.
