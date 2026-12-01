# Open Notes sync (protocol 2)

> **Status:** v1 is decided ([decision 0008](decisions/0008-sync-v1.md)): the encrypted
> envelope, snapshot exchange with compare-and-swap, block-level merging, blobs and real-time
> notifications. **Protocol 2** ([decision 0011](decisions/0011-passphrase-device-pairing-admin-device.md))
> replaced the account password: a generated recovery passphrase, device key pairs, pairing by
> one-time code, regenerating passphrase and account key together, and an admin device. Protocol 1
> servers and clients don't work together with protocol 2 ones. Sections marked **future** describe planned extensions; they are not part of v1
> and v1 implementations need not support them. [LAN sync and local groups](#lan-sync-and-local-groups)
> ([decision 0021](decisions/0021-lan-sync-and-local-groups.md)) adds direct sync on the local network and groups without a server. Open points are listed at the end.

## Goals

- Sync all records ([FORMAT.md](FORMAT.md#records)) and attachment blobs between a user's devices.
- **End-to-end encrypted**: the server stores ciphertext and the minimum metadata needed to route
  and order records. It never sees note content, folder names, tags or file names.
- Offline-first: every client keeps working without the server and syncs later.
- **Near real time**: while devices are online with the app open, a change shows up on the other
  devices in well under a second (target: < 300 ms network time, < 1 s from the last keystroke).
- Clients on different versions can sync together (same forward-compatibility rules as the format).
- **Easy to self-host, able to grow**: one Docker image that runs on a small VPS in minutes and,
  with different configuration, scales out to a large hosted platform (see
  [Deployment and scaling](#deployment-and-scaling)).
- **Later**: small transfers via block deltas, shared notes and live collaboration – the v1
  protocol leaves room for them (typed messages, `kind`, ignoring unknown fields).

## What the data model already provides

- Client-generated UUIDs, `revision` per record (locally also `syncedRevision`), `deletedAt`
  tombstones, implicit default folder (`folderId: null`) – see [FORMAT.md](FORMAT.md).
- A per-installation 256 bit **data key** that never leaves the device
  ([CRYPTO.md](CRYPTO.md#encryption-at-rest)).
- **Per-block ids** in note documents: the unit for merging (and later for deltas).
- The server is written in Rust and self-hostable ([decision 0005](decisions/0005-self-hostable-rust-server.md));
  protocol types and the merge logic live in the shared core (`core/opennotes-sync`).

## Accounts and keys

Protocol 2, [decision 0011](decisions/0011-passphrase-device-pairing-admin-device.md); the crypto
is in [CRYPTO.md](CRYPTO.md#accounts-protocol-2).

- **Keyring.** An account has one or more 256 bit **account keys**, numbered by `keyVersion`
  (1, 2, …). The newest is the *current* key: everything new is encrypted with it. Older ones
  are only kept until everything on the server has been re-encrypted
  ([Key rotation](#key-rotation)). The keyring is a small JSON object with all of them.
- **Recovery passphrase.** When an account is created, the device generates 12 BIP-39 words
  (128 random bits). It shows them **once**; the user confirms having saved them. No device
  stores them. One Argon2id run plus HKDF turns it into two keys:
  - the **wrapping key**, which encrypts the current account key the server keeps;
  - the **auth key**, which proves knowledge of the passphrase to the server.

  The passphrase has full key strength, so offline guessing is pointless already; Argon2id is
  a second line of defence.
- **Device keys.** Every device has an X25519 key pair. The server keeps the device's public key
  and a **key box**: the keyring sealed to that public key. A device reads the keyring from its
  own box, so a new keyring reaches exactly the devices that should keep access.
- **Local storage.** Every installation **keeps its own data key** for local storage. The
  keyring and the device's private key are stored inside the encrypted local database. Joining,
  logging out or rotating never re-encrypts local data.
- **Adding a device**:
  - normally by [pairing](#pairing) with a one-time code (QR code or typed);
  - otherwise by logging in with username and passphrase, after which the device fetches the
    passphrase-wrapped keyring and stores its own key box.
- **Administrator device** ("admin device" in the protocol). Exactly one device of the account
  (the one that created it) is the administrator device. Only it can:
  - [rotate](#key-rotation) (new passphrase + new key);
  - hand the role to another device.

  **Any device can remove any other device except the administrator device**, which can't be
  removed at all and may log out only as the last device – so a stolen device can't lock the
  owner out. Any device can take the role over with the passphrase, also right when it logs in
  with the passphrase (the client calls the takeover with the same auth key after the login). If
  an account has no device left, the next passphrase login becomes the administrator device.
- **Removed devices** get `401` from then on. A client that gets `401` with a stored account
  deletes its sync data (account, keyring, device key, sync state) and keeps its notes.

## Encrypted envelope

Everything the server stores for a record is an envelope:

```json
{ "type": "note", "id": "…", "kind": "snapshot", "revision": 5, "baseRevision": 4,
  "serverSeq": 1234, "deleted": false, "expiresAt": null, "ciphertext": "Base64" }
```

| Field | Meaning |
| --- | --- |
| `type` | Record type: `folder`, `note`, `attachment`, `smartFolder`, `clip`, `settings`. Clients keep envelopes of unknown types (don't apply, don't drop) and apply them after an update. 1–32 ASCII letters. |
| `id` | The record id (FORMAT.md). 1–128 characters from `A–Z a–z 0–9 - _ .`. |
| `kind` | `snapshot` = the whole record. v1 knows only `snapshot`; `delta` is reserved ([future](#future-block-deltas)). |
| `keyVersion` | Which account key encrypted the ciphertext (≥ 1). Pushes must use the current one. |
| `revision` | Server revision of this version: 1 for the first write, then +1 per accepted write. Unrelated to the record's local `revision` field. |
| `baseRevision` | Only in push requests: the server revision the client changed (0 for a new record). |
| `serverSeq` | Per-account counter assigned by the server on every accepted write. Only in responses. |
| `deleted` | `true` if the record is a tombstone (`deletedAt` set). Lets the server delete blobs of deleted attachments; carries no content. |
| `expiresAt` | Optional, Unix ms. Set by clients to the record's own `expiresAt` (clips); the server deletes the record at that time ([Expiring records](#expiring-records)). Omitted or `null` = never. |
| `ciphertext` | Base64 of `nonce (12) ‖ AES-256-GCM(accountKey[keyVersion], payload, aad) ‖ tag (16)`. |

- **Associated data** binds the envelope to its place, so the server cannot swap envelopes
  between records, kinds, revisions or keys: the UTF-8 bytes of
  `"open-notes/envelope/v2\n" + type + "\n" + id + "\n" + kind + "\n" + revision + "\n" + keyVersion`
  with numbers in decimal (e.g. `open-notes/envelope/v2\nnote\n4f1…\nsnapshot\n5\n1`).
- **Payload** = one encoding byte followed by the content:
  - `0` = UTF-8 JSON of the record exactly as in FORMAT.md (the record's own `revision` field is
    meaningless to other devices and ignored);
  - `1` = a zstd frame of that JSON ([Compression](#compression)).

  Unknown encodings: keep the envelope, don't apply it, ask the user to update.
- A client checks after decrypting that the record's `id` equals the envelope `id`.

### Blobs

- The bytes of an attachment are one blob per attachment id, those of a file clip one blob per
  clip id (FORMAT.md, "Clip"); below, "attachment id" stands for either:
  `keyVersion (4 bytes, big-endian) ‖ nonce (12) ‖ AES-256-GCM(accountKey[keyVersion], bytes, aad) ‖ tag (16)`
  with associated data `"open-notes/blob/v2\n" + attachmentId + "\n" + keyVersion` (UTF-8).
  Devices re-encrypt with their local data key when uploading and downloading. A blob's content
  never changes; only [key rotation](#key-rotation) replaces it with the same bytes under a new
  key.
- A client uploads the blob **before** pushing the attachment (or clip) record, so a record never
  refers to a blob that is missing for long. Blobs are not on the real-time path: the record
  arrives first, the blob follows, and clients show a placeholder until it is there.
- **Images are downloaded automatically, other files on demand** (decision 0018): a pass
  downloads the blobs of living attachments and file clips whose `mimeType` starts with `image/`;
  any other file stays on the server until the user opens "Download" in its preview (the engine's
  `download_blob`). Before exporting a backup, clients download every missing file, so backups
  stay complete.
- After decrypting, clients check the record's `sha256` (the clip's `file.sha256`).
- When an attachment or clip tombstone is accepted, the server deletes the blob with the same
  id; when it deletes an expired clip ([Expiring records](#expiring-records)), its blob too.

## HTTP API

Base path `/v1`, JSON bodies (`application/json`) unless noted. Authenticated endpoints need
`Authorization: Bearer <token>`. Unknown request fields are ignored; clients ignore unknown
response fields.

**Errors**: HTTP status plus `{ "error": "<code>", "message": "…" }`. Codes: `bad_request` (400),
`unauthorized` (401: missing/invalid token or wrong credentials), `forbidden` (403),
`not_found` (404), `username_taken` (409), `registration_closed` (403), `invalid_invite` (403),
`too_large` (413), `quota_exceeded` (507, [Storage and quotas](#storage-and-quotas)),
`rate_limited` (429, with `Retry-After`), `unsupported` (400/422), `internal` (500). Clients treat unknown codes by status.

### Server and accounts

| Request | Body → response |
| --- | --- |
| `GET /v1/info` | → `{ "protocol": 2, "server": "opennotes-server 0.1.0", "registration": "open" \| "invite" \| "closed" }` |
| `POST /v1/prelogin` | `{ "username" }` → `{ "kdf": "argon2id", "memoryKiB", "passes", "parallelism", "salt" }`: the parameters of the account's wrapped keyring. For unknown usernames the server answers with default parameters and a salt derived from a server secret and the username, so the answer does not reveal whether an account exists. |
| `POST /v1/accounts` | `{ "username", "authKey", "keyring", "keyVersion": 1, "inviteCode"?, "deviceName", "publicKey", "keyBox" }` → session. Registers an account; this device becomes its admin device. `keyring` = the wrapped keyring ([CRYPTO.md](CRYPTO.md#keyring)), `keyBox` = the keyring sealed to `publicKey`. `keyring` must use `argon2id` with at least the server's minimum parameters. |
| `POST /v1/sessions` | `{ "username", "authKey", "deviceName", "publicKey" }` → session. Passphrase login of a new device; it then reads `GET /v1/account/keyring` and stores its own box with `PUT /v1/devices/current/key-box`. |
| `DELETE /v1/sessions/current` | → 204. Logs this device out (revokes its token). The admin device gets `403 admin_device` unless it is the last device. |
| `GET /v1/account` | → `{ "accountId", "username", "serverAdmin", "keyVersion", "adminDeviceId", "seq", "devices": [ { "id", "name", "createdAt", "lastSeenAt", "current", "admin", "publicKey" } ] }` |
| `GET /v1/account/keyring` | → `{ "keyVersion", "keyring" }`: the wrapped keyring. |
| `GET /v1/devices/current/key-box` | → `{ "keyVersion", "keyBox" }`, 404 if this device has none yet. |
| `PUT /v1/devices/current/key-box` | `{ "keyVersion", "keyBox" }` → 204. Only for the current `keyVersion`. |
| `DELETE /v1/devices/{id}` | → 204. Any device of the account; never the admin device (`403 admin_device`). |
| `PUT /v1/account/admin` | `{ "deviceId" }` → 204. Admin device only: hands the role to another device of the account. |
| `POST /v1/account/admin/takeover` | `{ "authKey" }` → 204. Any device that knows the passphrase becomes the admin device. |
| `POST /v1/account/rotate` | `{ "authKey", "keyring", "keyVersion", "keyBoxes": { deviceId: keyBox } }` → 204. Admin device only, see [Key rotation](#key-rotation). |
| `PUT /v1/account/key-boxes` | `{ "keyVersion", "keyBoxes": { deviceId: keyBox } }` → 204. Admin device only: replaces every device's box without a new key (drops old keys after re-encryption). `keyVersion` must be the current one, and every device needs a box. |
| `GET /v1/account/stale` | → `{ "envelopes": [ … ], "blobs": [ id … ], "more" }`: up to 100 envelopes and 100 blob ids still encrypted with an older key. |
| `GET /v1/account/storage` | → `{ "used": { "records", "blobs" }, "count": { "records", "blobs" }, "limit" }`, see [Storage and quotas](#storage-and-quotas). |
| `POST /v1/invites` | server admin only, `{ "expiresInDays"? }` → `{ "code", "expiresAt" }` |

A **session** response is `{ "accountId", "deviceId", "token", "adminDevice", "serverAdmin" }`.
Tokens are opaque strings; the server stores only their SHA-256. The server stores an Argon2id
hash of the auth key, the wrapped keyring, and per device its public key and key box. `serverAdmin` (the
first account of a server: may create invites) has nothing to do with the admin device.

**Usernames** are trimmed and lower-cased, 1–64 characters, no control characters.
Failed logins are rate limited per username (HTTP 429). Error codes added in protocol 2:
`admin_device` (403: only the admin device may do this, or the admin device can't be removed),
`stale_key` (push result: the envelope does not use the current `keyVersion`; fetch the key box
and retry), `upgrade_required` (protocol 1 client).

### Records

**Push** – `POST /v1/records`:

```json
{ "envelopes": [ { "type", "id", "kind", "revision", "baseRevision", "deleted", "ciphertext" } ] }
```

→

```json
{ "results": [ { "status": "ok", "revision": 5, "serverSeq": 1234 },
               { "status": "conflict", "current": <envelope> },
               { "status": "rejected", "error": "unsupported", "message": "…" } ],
  "seq": 1234 }
```

- One result per envelope, in request order; each envelope is checked on its own (a batch may mix
  outcomes). At most 100 envelopes and 16 MiB per request (clients split larger uploads into
  several requests); one envelope's ciphertext has at most 8 MiB.
- **Compare-and-swap**: the server accepts an envelope only if `baseRevision` is the record's
  current server revision (0 = the record does not exist yet) and `revision = baseRevision + 1`
  (the client sealed the ciphertext for that revision). It stores it with the next `serverSeq`.
- Otherwise the result is `conflict` with the current envelope. The client merges
  ([Conflict handling](#conflict-handling)) and pushes again with the new base. No timestamps
  are compared, so wrong device clocks cannot lose data.
- If the record does not exist on the server although `baseRevision > 0` (e.g. the server was
  restored from an older backup), the result is `conflict` **without** `current`: the client
  pushes its version again as a new record (`baseRevision` 0).
- `rejected`: the envelope is invalid (bad id/type, unknown `kind`, too large); retrying the same
  envelope will not help. Exception: `error: "stale_key"` – the envelope was sealed with an older
  `keyVersion` than the account's current one. The client reads its key box and seals again.
- `seq` is the account's sequence number after the request.

**Pull** – `GET /v1/records?after=<seq>&limit=<n>` (limit default and maximum 500):

```json
{ "envelopes": [ <envelope with serverSeq> … ], "seq": 1240, "more": false, "keyVersion": 2 }
```

- `keyVersion` is the account's current key. A client whose keyring is older reads its key box
  first.

- Returns the current version of every record written after `after`, ordered by `serverSeq`
  (a record written several times appears once, with its latest version). A page also ends
  after about 8 MB of envelopes (at least one envelope), with `more: true`.
- The client stores `seq` and passes it as `after` next time. With `more: true` it pulls again
  right away.
- Tombstones are kept forever, so a device that was offline for a long time still learns about
  deletions. Expired records are the exception (next section).

### Expiring records

- An envelope with `expiresAt` is removed by the server for good once its own clock passes that
  time: pulls no longer return it, and a periodic sweep (at least once a minute) deletes the
  stored envelope – and the blob with the same id, if there is one (file clips). A push whose `baseRevision` refers to an expired record is answered like one
  for a missing record (`conflict` without `current`).
- `expiresAt` is not covered by the encryption: the server could change it, so clients use the
  `expiresAt` inside the decrypted record and ignore the envelope's. A client never pushes a
  record that has already expired and drops expired records it pulls.
- Devices remove expired records on their own (FORMAT.md, "Clip"); the server sends no deletion
  for them.

### Blobs

| Request | Meaning |
| --- | --- |
| `PUT /v1/blobs/{id}` | Body: the encrypted blob (`application/octet-stream`). 201 = stored, 200 = existed already (the body is ignored). With `?replace=true` an existing blob is overwritten (key rotation only). 413 if larger than the server's limit (default 100 MiB of content plus the 32 bytes of key version, nonce and tag; clients refuse bigger files, FORMAT.md "Files"). The server reads the blob's `keyVersion` from its first 4 bytes. |
| `GET /v1/blobs/{id}` | 200 with the blob, 404 if missing (not uploaded yet, or deleted). |
| `HEAD /v1/blobs/{id}` | 200 / 404. |

### Storage and quotas

The server counts what an account stores in two parts it can tell apart without reading
anything: **records** (the ciphertext bytes of all envelopes – notes, folders, settings, clips,
attachment records, tombstones) and **blobs** (the encrypted attachment bytes – images and
other files). `GET /v1/account/storage` answers

```json
{ "used": { "records": 81234, "blobs": 52428800 },
  "count": { "records": 412, "notes": 120, "blobs": 37 }, "limit": 1073741824 }
```

in bytes; `limit` is `null` when the account has no limit. `count.notes` is how many of the
records are notes that exist (type `note`, not a tombstone; notes in Recently Deleted count – the
server can't tell them apart). Clients show it as "N notes · M other entries" because the record
count alone looks far too high to users (it includes folders, attachment records, settings and
tombstones). It's optional: servers before it leave it out, clients then show the record count
as "notes and other entries". Clients show records as "text" and
blobs as "images and files" (the server can't tell images from other files; a client may split
the blobs further with its own attachment records).

- **Limit**: per account, set by the server operator (`opennotes-server quota <username>
  <size | none | default>`); accounts without their own limit get the server's default
  (`OPENNOTES_DEFAULT_QUOTA`, no limit unless set). Changing it never deletes data.
- **Enforcement**: a write that makes the account's usage grow beyond its limit is refused – a
  pushed envelope gets `rejected` with `error: "quota_exceeded"`, a blob upload
  `507 quota_exceeded`. Writes that keep the size or shrink it (tombstones, smaller versions)
  and blob replacement during key rotation are always accepted, so a full account can still
  delete. An account over its limit (the limit was lowered) keeps all its data.
- Clients keep refused changes and retry them on later passes (after the user deleted
  something or the limit was raised) and tell the user that the cloud storage is full.

### Pairing

Adding a device with a **one-time code**, without typing the passphrase. Two devices:

- the **signed-in device** (has a token);
- the **new device** (has nothing yet).

Either one creates the pairing and shows the code; the other scans or types it. The code never
reaches the server.

1. **Create.** The creating side makes the code (8 random Crockford Base32 characters, see
   [CRYPTO.md](CRYPTO.md#pairing)) and calls:
   - signed-in: `POST /v1/pairings` (authenticated) → `{ "pairingId", "expiresAt" }`;
   - new: `POST /v1/pairings/new` `{ "username" }` → `{ "pairingId", "expiresAt", "ticket" }`.

   An account has at most one open pairing; creating one replaces it. A pairing lives
   **5 minutes**.
2. **Show.** The creating side shows the code as text `XXXX-XXXX` and as a QR code
   `opennotes-pair:2?server=<url>&user=<username>&code=<8 characters>` (query values
   percent-encoded), with a countdown of the time left.
3. **Join.** The other side finds the pairing:
   - new: `POST /v1/pairings/join` `{ "username" }` → `{ "pairingId", "expiresAt", "ticket" }`,
     404 if the account has no open pairing created by a signed-in device;
   - signed-in: `GET /v1/pairings/current` → `{ "pairingId", "expiresAt" }`, 404 if there is no
     open pairing created by a new device.
4. **Exchange.** Both sides post their SPAKE2 message once with
   `PUT /v1/pairings/{id}/pake { "message" }` and poll `GET /v1/pairings/{id}` (about once a
   second) until the other one is there.
   - **Credentials:** the signed-in side authenticates with its token. The new side sends
     `X-Pairing-Ticket: <ticket>`.
   - **Poll answer:** `{ "pairingId", "expiresAt", "device"?, "new"?, "request"?, "response"?,
     "session"? }`. `device` and `new` are the two SPAKE2 messages; `session` goes only to the
     ticket holder.
5. **Request.** The new device sends `PUT /v1/pairings/{id}/request { "request" }`: its public
   key and device name, encrypted with the session key.
6. **Approve.** The signed-in device decrypts the request. A wrong code fails here: it deletes
   the pairing, and the new side sees 404. On success it asks the user "Add *name*?". On yes it
   sends `POST /v1/pairings/{id}/approve`
   `{ "publicKey", "deviceName", "keyBox", "response" }`, where `response` is the keyring
   encrypted with the session key. The server then:
   - creates the device with that public key and box;
   - issues its token;
   - hands the new side `session: { "accountId", "deviceId", "token" }` in its next poll.
7. **Finish.** The new device decrypts `response`, stores account and keyring, and the pairing is
   deleted. `DELETE /v1/pairings/{id}` cancels a pairing from either side.

One guess per pairing: a wrong code ends it. The server can't learn the code or test guesses
offline, and it can't slip in its own key: the request and the response are authenticated by the
session key.

### Key rotation

"Regenerate secret" on the admin device always replaces the passphrase **and** the account key:

1. **New secrets.** The admin device generates a new passphrase and a new key with
   `keyVersion = current + 1`. The new keyring holds the old keys and the new one, `current` =
   the new version.
2. **Rotate.** It calls `POST /v1/account/rotate` with:
   - the new `authKey` and the new wrapped keyring (the new key only);
   - `keyBoxes` for every device that stays (it must include itself).

   The server removes every device without a box. The old passphrase stops working at once.
   Pushes must use the new key from then on; older ones get `stale_key`.
3. **Pick up.** Other devices notice the new `keyVersion` (pull response, `stale_key`, or an
   envelope with an unknown key version) and read their key box.
4. **Re-encrypt.** The admin device works through `GET /v1/account/stale` until it is empty:
   - **envelopes:** open with the old key, seal unchanged with the new key and push with
     compare-and-swap (`baseRevision` = their revision; a conflict means another device wrote a
     newer version, which already uses the new key);
   - **blobs:** download, decrypt, encrypt with the new key, upload with `?replace=true`.

   It resumes on every sync pass until nothing is left.
5. **Drop old keys.** When nothing stale is left, the admin device gives every device a box with
   only the current key (`PUT /v1/account/key-boxes`), and devices forget older keys when they
   read it.

Removing a device on its own (`DELETE /v1/devices/{id}`) only revokes its token. Clients offer to
regenerate right after, so a device that may have kept the keyring can't read anything that is
stored on the server from then on.

### Real-time notifications

- `GET /v1/events` upgrades to a WebSocket. Authentication: the `Authorization` header, or
  `?token=` for clients that cannot set headers (browsers).
- Server → client: JSON text messages with a `type`:
  - `{ "type": "seq", "seq": 1234 }`: once right after connecting and whenever the account's seq
    advances by a write from **another** device. No content, no record ids. The client then
    pulls everything after its last seq.
  - `{ "type": "account" }` (protocol 2): the account itself changed – a device joined, left or
    was removed, the administrator role moved, or the key was rotated. Sent to **every**
    connected device of the account, including the one that made the change. Clients reload
    `GET /v1/account` (device lists on screen update at once; a removed device gets `401`
    there and leaves).
- Client → server: none in v1 (the server ignores what it receives). Both sides ignore message
  types they don't know; this is where presence and collaboration messages go later.
- The server pings every 30 s; clients reconnect with exponential backoff (1 s up to 60 s) and
  always pull after reconnecting, so missed notifications never lose data.
- Fallback without WebSocket (proxies, background): pull periodically.

### Operations

- `GET /healthz` → 200 `ok` once the database is reachable.
- `GET /metrics` → Prometheus text format (accounts, devices, records, blobs, connected
  WebSockets, requests by status).

## Client sync engine

Every client follows the same loop (the Rust implementation is `core/opennotes-sync-client`):

1. **State per record**: the server revision it is based on and the **base** – the record as it
   was last synced (needed to merge). A record is *dirty* when its local `revision` is greater
   than its `syncedRevision`.
2. **Pull**: for each envelope after the last seq: decrypt; if the local record is not dirty,
   write the remote version as is; if it is dirty, merge `base`, local and remote, write the
   result (still dirty) and remember the remote revision as the new base. Then store the new seq.
3. **Push**: upload missing blobs of dirty attachments, then push all dirty records (snapshots)
   with `baseRevision` = their server revision. `ok` → mark synced up to the revision that was
   sent (edits made meanwhile stay dirty). `conflict` → merge with `current`, push again.
4. **Download blobs** of image attachments and image clips whose bytes are missing (other files
   on demand, see [Blobs](#blobs)).
5. **When**: after every local save (debounced 300–500 ms after the last keystroke), on every
   `seq` notification, on start and on reconnect. While offline, changes simply stay dirty and
   go out in one batch later.

Records that were never synced and are deleted locally simply disappear; once synced, a deletion
is a tombstone.

**Keys**: a pass first compares the pull's `keyVersion` with the local keyring and reads the key
box if the server is ahead. Pushes use the current key. The admin device also re-encrypts stale
envelopes and blobs ([Key rotation](#key-rotation)).

**Server restored from an older backup**: a pull answering a `seq` lower than the client's means
the server went back in time. The client then forgets all server revisions and bases (everything
becomes dirty, seq 0) and syncs again; merges without a base keep both versions of paragraphs
that changed after the backup, so nothing is lost. A push conflict whose `current.revision` is not
higher than the client's base is handled the same way for that record.

## Conflict handling

A merge takes three versions of a record: **base** (last synced), **local** and **remote** (the
server's current version). Without a base (the same record id was created on two devices, e.g.
by importing the same backup) the base is treated as empty. The local writer is the one that
merges and will write after the remote version, so "later write wins" means **local wins**
wherever both sides changed the same thing.

**Note documents** – merged by block id:

1. For every block id: if only one side changed it (content, or deleted it), take that change.
   If both changed it to the same content, take it. If both changed it differently, local wins
   and the remote version is kept as a **conflict copy** directly below. If one side deleted the
   block and the other changed it, the changed block is kept (no typed text disappears).
2. **Order**: if only local reordered the blocks both sides still have, local's order is used,
   otherwise remote's order. Blocks that only one side added are inserted after their nearest
   preceding block in that side's document (at the start if there is none).
3. A conflict copy's id is derived, so two devices merging the same conflict produce the same
   block: the UUID formed from the first 16 bytes of
   `SHA-256("open-notes/conflict-copy/v1\n" + blockId + "\n" + canonical JSON of the remote block)`
   with the version nibble set to 8 and the variant bits to `10` (RFC 9562 UUIDv8), lower-case
   with hyphens. (Canonical JSON: the block as the reference encoder writes it, keys sorted.)
   A copy that already exists in the document is not inserted twice.
4. `version` of the merged document is the higher of both.
5. Document-level options (`sortChecked`): local if it differs from base, otherwise remote.

**Record fields** (all record types, including the note's fields outside `document`): per
top-level JSON field, take local if it differs from base, otherwise remote. Then:

- `updatedAt` = the later of both, `createdAt` = the earlier of both.
- A **note tombstone** on one side and content changes since base on the other: the note is kept
  (not deleted) with the merged content – nothing typed is lost; the user can delete it again.
- Fields unknown to the merging client are merged the same way, so they survive.

- **Clips**: a tombstone on either side wins (deleting is the user's explicit wish);
  otherwise `expiresAt` and `updatedAt` are the later of both (the text never changes).
- **Settings**: `views` is merged per list key like the top-level fields (local wins where it
  differs from base); a field that one side never set takes the other side's value.

Blocks are the smallest unit in v1: two devices typing in the same paragraph at the same time
produce the paragraph plus a conflict copy. Character-level merging needs a text CRDT
([future](#future-live-collaboration)).

## Platform notes

- **Android without Google Play services** ([decision 0003](decisions/0003-no-proprietary-platform-services.md)):
  no Firebase push. Real-time works while the app is open (WebSocket); in the background Android
  only allows periodic sync (WorkManager, at least every 15 minutes). For instant background sync
  the option that fits decision 0003 is **UnifiedPush** (e.g. a self-hosted ntfy server) carrying
  the same content-free `{ seq }` notification.
- Desktop and web keep the WebSocket while running.

## Metadata the server sees

Usernames, device names, record ids and types, envelope and blob sizes, kinds, tombstone flags,
the expiry time of clips and the timing of writes, plus the passphrase-wrapped current key, an Argon2id
hash of the auth key, the key version of every envelope and blob, device public keys and key boxes,
which device is the admin device, and when pairings and rotations happen. Real-time sync makes the timing fine-grained (the server can tell when someone is
typing in some note, not what). Padding sizes or batching on a timer would hide more at the cost
of latency – see the open questions.

## Deployment and scaling

The same server binary and Docker image serve a single person on a small VPS and a large hosted
platform; only the configuration (storage backends, number of instances) differs. Because the
server only stores and forwards ciphertext (no indexing, no previews, no processing), it needs
little CPU per user and scales mostly with storage and connections.

### Packaging

- One statically linked Rust binary (`opennotes-server`, musl) in a minimal image (`scratch`),
  about 10–20 MB, for **amd64 and arm64** (Raspberry Pi and ARM VPS included), later published
  to a container registry (e.g. `ghcr.io/nicop111/open-notes-server`) with version tags.
- Configured by environment variables:

  | Variable | Default | Meaning |
  | --- | --- | --- |
  | `OPENNOTES_LISTEN` | `0.0.0.0:8080` | Address to listen on (plain HTTP; TLS by the reverse proxy). |
  | `OPENNOTES_DATA_DIR` | `/data` | Database and blobs, unless set separately. |
  | `OPENNOTES_DATABASE_URL` | `sqlite://$DATA_DIR/opennotes.db` | Later also `postgres://…`. |
  | `OPENNOTES_BLOB_STORE` | `file://$DATA_DIR/blobs` | Later also `s3://bucket`. |
  | `OPENNOTES_PUBLIC_URL` | – | The URL clients use (shown in logs and in invite output). |
  | `OPENNOTES_REGISTRATION` | `invite` | `open`, `invite` or `closed`. |
  | `OPENNOTES_MAX_BLOB_BYTES` | `104857600` | Largest attachment blob. |
  | `OPENNOTES_LOG` | `info` | Log filter (`tracing` syntax). |

- Database migrations run automatically at startup; updating is pulling the new image and
  restarting. `/healthz` and `/metrics` for operations.
- Clients let the user enter a server URL, so any self-hosted instance works with the official
  apps.

### Small setup: one VPS

`server/docker-compose.yml` runs the server and Caddy as reverse proxy (automatic HTTPS via
Let's Encrypt, WebSocket support out of the box):

```yaml
services:
  opennotes:
    image: ghcr.io/nicop111/open-notes-server:1
    environment:
      OPENNOTES_PUBLIC_URL: https://notes.example.org
      OPENNOTES_REGISTRATION: invite
    volumes: [ "./data:/data" ]          # SQLite database + encrypted blobs
    restart: unless-stopped
  caddy:
    image: caddy:2
    command: caddy reverse-proxy --from notes.example.org --to opennotes:8080
    ports: [ "80:80", "443:443" ]
    volumes: [ "./caddy:/data" ]
    restart: unless-stopped
```

- Setup: point a domain at the VPS, set it in the file, `docker compose up -d`. On first start
  without accounts the server logs an invite code for the first account, which becomes the admin;
  `opennotes-server invite` (e.g. `docker compose exec opennotes opennotes-server invite`) creates
  more.
- Storage: SQLite and blob files on one volume – no separate database server. A 1 vCPU / 1 GB RAM
  VPS is enough for a family or a few hundred users.
- Backups: `opennotes-server backup <dir>` writes a consistent SQLite snapshot and copies the
  blobs (or stop the server and copy `./data`). Everything in it is already end-to-end encrypted,
  so backups can go to any storage provider without extra encryption. Without the users'
  passphrases or devices nobody can read them.

### Large setup: hosted platform (future)

- **Stateless server instances** behind a load balancer (e.g. on Kubernetes; a Helm chart later),
  added or removed with the load. Any instance can take any request; no sticky sessions.
- **PostgreSQL** instead of SQLite. `serverSeq` and compare-and-swap are per account, so writes of
  different accounts never wait for each other; there is no global lock or counter. Accounts can
  later be spread over several PostgreSQL clusters by account id (sharding) without changing the
  protocol.
- **Notifications across instances**: a device's WebSocket may be on another instance than the
  one that took the write, so instances publish "account X is at seq N" through PostgreSQL
  LISTEN/NOTIFY, or NATS/Redis at higher volume. Each instance forwards it to its own connections.
- **Blobs in S3-compatible object storage** (AWS S3, Backblaze B2, Hetzner, self-hosted MinIO /
  Garage). Clients upload and download blobs directly with short-lived pre-signed URLs, so large
  files never pass through the server instances.
- Per-account **quotas and rate limits** (storage, requests, connections), and abuse protection
  for open registration.
- Rough capacity: tens of thousands of idle WebSockets per instance; database load is dominated
  by small writes (one per autosave per active user), which PostgreSQL handles well into the
  thousands per second on one machine.

### Growing from small to large (future)

- SQLite mode runs exactly **one** instance (it cannot be shared between servers); that is the
  only limit of the small setup.
- `opennotes-server migrate --to postgres://… [--blobs s3://…]` copies an existing installation to
  PostgreSQL and object storage; clients notice nothing (same URL, same data, same `serverSeq`).
- Both backends implement one storage interface in the server (`Storage` trait) and run the same
  protocol test suite, so the small setup is not a second-class variant.

## LAN sync and local groups

> **Status:** decided in [decision 0021](decisions/0021-lan-sync-and-local-groups.md) and built
> (core `opennotes-sync::lan`/`group`, `opennotes-sync-client::lan`/`group`/`server_link`;
> desktop with `mdns-sd`, Android with `NsdManager`). Devices of one group sync directly on the local network; a **local group** syncs without
> any server. Crypto details: [CRYPTO.md](CRYPTO.md#lan-transport-and-local-groups).

A **group** is what a device syncs with: a *local group* without a server (the default) or a
server account (*server group*). A device belongs to at most one group. **Peers** are the other devices of the
group reachable on the LAN. A peer is identified by its X25519 public key (`peerKey`, Base64),
because device ids exist only on a server.

### Hosts and clients

- In every pair of peers the device with the **higher** public key (32 bytes compared as unsigned
  bytes) is the **host**, the other the **client**. Roles don't depend on who opened the
  connection.
- The host plays the server, the client runs the [client sync engine](#client-sync-engine)
  against it. Only the client keeps state about the pair. With three devices A < B < C: A is a
  client of B and C, and B is a client of C.
- One connection per pair. If a second connection between the same pair comes up, the host
  closes the older one.

### The host side

- **Local change counter.** Every device keeps a counter `localSeq`. Every record write (UI edit,
  merge, server pull, peer push, tombstone) stamps the record with the next value. Records are
  indexed by it.
- **Host revision.** The host's revision of a record is the record's local `revision`
  (FORMAT.md). Envelopes the host sends carry it as `revision`, so the associated data binds them
  to it as with the server.
- **Pull** (`after`) → the current version of every record with `localSeq > after`, ordered by
  `localSeq`, sealed on the fly with the current account key. The answer has the same shape as
  `GET /v1/records` with `seq` = the host's counter (no `serverSeq` per envelope; `keyVersion`
  as there). Pages work the same way (500 envelopes or about 8 MB, `more`). Expired clips are
  left out.
- **Push** → the same results as `POST /v1/records`, with compare-and-swap on the local
  revision:
  - accepted if `baseRevision` is the record's current local revision (0 = the host doesn't have
    it) and `revision = baseRevision + 1`;
  - the host writes the decrypted record with that expected revision, so its new local revision
    is `revision`;
  - if the content equals the host's (ignoring `revision`), the host writes nothing and answers
    `ok` with its **current** revision (`baseRevision`); the client records that revision;
  - it does not mark the record synced: it stays dirty towards the host's server and its own
    hosts;
  - `conflict` with the current envelope otherwise, or if the record changed locally in between.
- **Blobs:**
  - `get` answers the blob (format as on the server, sealed on the fly) or `not_found` if the
    bytes aren't on the host (e.g. a file that was never downloaded). The client then gets it
    from the server, or later;
  - `put` stores the bytes after checking the SHA-256 against the record once it is there.
- **Notifications:** while the connection is open, the host sends `{ "type": "seq", "seq": n }`
  whenever its counter advances by a write that didn't come over this connection.
- **No account requests:** devices, pairing, storage and rotation stay server endpoints (server
  groups) or [group state](#local-groups) (local groups).

### The client side

The engine loop is the one in [Client sync engine](#client-sync-engine), with the host as the
remote:

- **State per host:** `lastSeq` (the host's counter, for pulls) and `pushedSeq` (this device's
  counter up to which everything was offered to the host).
- **State per (host, record):** `hostRevision`, `base`, `syncedLocalRevision`, `blobSent`. The
  same fields as the per-record server state, with `syncedLocalRevision` instead of the record's
  `syncedRevision` column. A record is **dirty for a host** when its local `revision >
  syncedLocalRevision` (missing = 0); candidates are the records with `localSeq > pushedSeq`.
- **Pull first, then push.** The first contact with a host pulls everything (`after = 0`):
  - records with equal content only get state;
  - different ones are merged without a base (both versions of changed paragraphs are kept);
  - only the remaining differences are pushed.
- **When:** on connecting, after local saves (debounced as for the server), on every `seq` from
  the host.

### Rules for every engine

- **No identical writes.** If a pulled or merged version equals the local content (ignoring
  `revision`), the device does not write the record. It only updates the sync state (server:
  `mark_synced` and the record state; host: the peer record state). The same change arriving from
  the server and from a peer then costs one comparison, and revisions don't bounce between the two
  paths.
- **Tombstones always.** On a device in a group with LAN sync, deleting a record always leaves a
  tombstone, even if it never reached the server: a peer may have it.
- Server and peer passes run independently on the same storage. Compare-and-swap on local
  revisions (`write_record` with the expected revision) keeps them and the UI safe from each
  other, as today.
- **Uploads of changes from nearby devices wait.** A change that arrived from a peer and was
  written unchanged (not merged with edits of this device) is still dirty for the server, but
  a server pass skips it for a while: the device that made it uploads it itself, and the next
  pull then marks it synced here – no second upload, which matters for files. The wait is
  **2 s, plus 1 s per 2 MB** of the record's file (attachments, file clips), **at most 20 s**.
  After it, the change goes out like any other (its device may have gone offline). An edit on
  this device ends the wait at once. The engine reports the earliest end of a wait
  (`retryInMs`), and the app runs a pass then. Clients may keep the waits in memory: after a
  restart, a waiting change goes out at once (only costs traffic).

### Connection

- **Discovery:** mDNS / DNS-SD service `_opennotes._tcp.local`. The instance name is random per
  app start (never the device name). The port is **47820** (TCP); if it is taken, any free port
  (the announcement carries the actual port). A fixed port lets users allow the app in a
  firewall once for every network (desktop packages ship a firewall profile "Open Notes" with
  47820/tcp, 47821/tcp and 5353/udp). TXT record:
  - `v=1` – LAN protocol version;
  - `g=<tag>` – today's [discovery tag](CRYPTO.md#discovery-tag) in lower-case hex, 16
    characters.

  A device connects to every instance whose tag matches its own for today or yesterday (UTC).
  Clients may also offer a manual address (`host:port`).
- **Handshake:** TCP, then the [LAN transport](CRYPTO.md#lan-transport) (Noise `XXpsk3` with the
  device keys and a PSK from the account key). After it, each side:
  - checks the other's static key against the group's devices (server groups:
    `GET /v1/account`, refreshed when unknown; local groups: the group state) and closes the
    connection if it isn't there;
  - sends `hello`.
- **Messages:** JSON objects with a `type`, at most 16 MiB each; blob bytes travel as binary
  messages of up to 1 MiB after a JSON header. Requests carry an `id` that the response repeats.

| `type` | Direction | Content |
| --- | --- | --- |
| `hello` | both, first | `{ "protocol": 1, "name", "keyVersion", "group"? }` – `group` only in local groups ([Local groups](#local-groups)) |
| `pull` | client → host | `{ "id", "after", "limit"? }` → `records` |
| `records` | host → client | `{ "id", "envelopes", "seq", "more", "keyVersion" }` |
| `push` | client → host | `{ "id", "envelopes" }` (limits as `POST /v1/records`) → `pushed` |
| `pushed` | host → client | `{ "id", "results", "seq" }` |
| `blobGet` | client → host | `{ "id", "blobId" }` → `blob` + binary messages, or `error` |
| `blobPut` | client → host | `{ "id", "blobId", "size" }` + binary messages → `ok` / `error` |
| `blob` | host → client | `{ "id", "size" }`, then the binary messages |
| `seq` | host → client | `{ "seq" }` |
| `group` | both | `{ "group" }` – a newer group state learned meanwhile |
| `ok` / `error` | both | `{ "id" }` / `{ "id", "error", "message" }` (codes as the server's) |

  Unknown types are ignored; unknown fields too.
- Reconnect with backoff (1 s up to 60 s) while the peer is still announced.

### Latency

Target: **under 250 ms** from a pause in typing until the other device shows the change, and
updates every ~200 ms while someone keeps typing. The network takes a few milliseconds on a LAN,
so only the delays on the devices matter. While at least one peer is connected:

- **Save while typing, not only after it.** The editor saves at most every **150 ms** while text
  changes (throttled: a first save 150 ms after the first change, then every 150 ms, and one
  150 ms after the last keystroke). Without a peer, the editors keep their usual delay after the
  last keystroke (400 ms today).
- **Push right after a save.** The engine pushes to its hosts as soon as the save is written,
  waiting at most **20 ms** to bundle several writes. There is no extra wait for further saves.
  A host announces the write with `seq` at once, and its clients pull at once.
- **Only the changed record.** In a quick pass, a push and its pull carry only the records
  written since the last one: one note, usually a few KB.
- **One pass at a time per peer.** A save during a running pass marks the peer "again", and the
  next pass starts right after the current one, so a slow device never builds up a queue.
- **The open note on the other device** is reloaded the way it is after a server sync. The more
  often both devices exchange changes, the less often they edit the same paragraph at the same
  time (which gives conflict copies).
- **Server pushes** keep their own timing (sending a request to the server per keystroke pause
  would cost the server and mobile data). They run after LAN pushes and don't delay them.

Rough budget after a pause: 150 ms save + 20 ms bundling + ~5 ms network + ~25 ms decrypt,
merge and write + one UI frame ≈ **200 ms**.

### Local groups

**Local is the default** (owner's decision): setting up sync creates a local group, and a server
is an upgrade that a group can also drop again. Clients offer, in this order:

- **"Sync my devices"** – create a local group;
- **"Join"** – pair with a device of an existing group;
- **"Use a server"** – connect one, or sign in to a server account with the passphrase.

A local group always syncs over the LAN (it has no other way). In a server group, LAN sync is a
device setting, **off by default**: firewalls, VPNs and many networks keep devices from reaching
each other, so the apps say it is unreliable and let the user opt in.

- **Creating** a local group: the device generates
  - a `groupId` (UUID);
  - a keyring (version 1);
  - its device key;
  - a recovery passphrase (12 words, shown once as in [Accounts and keys](#accounts-and-keys)).

  It derives the [administrator signing key](CRYPTO.md#administrator-signing-key) from the
  passphrase, stores the signing key (not the passphrase) and signs epoch 1 with itself as the
  only device and administrator.
- **Group state** (exchanged in `hello`, inside the encrypted connection):

```json
{ "groupId": "…",
  "epoch": { "serial": 3, "keyVersion": 2, "adminKey": "<Ed25519 public, Base64>",
             "adminDevice": "<peerKey>", "kdf": { "salt", "memoryKiB", "passes", "parallelism" },
             "devices": [ { "peerKey", "name" } ],
             "removed": [ "<peerKey>" ],
             "keyBoxes": { "<peerKey>": <key box> },
             "server": null,
             "signature": "<Base64>" },
  "additions": [ { "peerKey", "name", "keyVersion", "addedBy": "<peerKey>" } ] }
```

  - **Epoch:** the part only the administrator changes. `serial` grows with every change.
    `signature` is made with the administrator key of the **previous** epoch (epoch 1: its own),
    so every member can check the chain. `keyBoxes` seal the keyring to each listed device
    ([CRYPTO.md](CRYPTO.md#device-keys-and-key-boxes)).
  - **Removed:** devices taken out of the group (by any epoch so far); they get
    `error: "removed"` and additions of them are dropped.
  - **Additions:** devices paired since the epoch, by any member. Additions with a `keyVersion`
    lower than the epoch's are dropped.
  - **The group's devices** are `epoch.devices` plus the additions.
  - **Merging two states:**
    - the epoch with the higher `serial` wins, then the one with the lower signature bytes;
    - additions are joined by `peerKey`;
    - the merged state is passed on with `group` to the other connected peers.

### Pairing on the LAN

Adding a device to a local group, with the same one-time code as [Pairing](#pairing) but no
server in between. There are two devices:

- the **member** (already in the group);
- the **new device**.

Either one can **show** the code; the other **enters** it (scan or type).

1. **Show.** The showing device:
   - opens a TCP port for this pairing: **47821**, or any free port if it is taken;
   - makes the code (8 characters, 40 bits) and a `pairingId` (16 random bytes, hex);
   - announces itself via mDNS with TXT `p=<pairingId>` and `n=<its device name>`, only while
     the pairing is open;
   - shows the code as text `XXXX-XXXX` and as a QR code
     `opennotes-pair:2?lan=<ip:port>&id=<pairingId>&code=<8 characters>`, with a 5-minute
     countdown.
2. **Find.** The entering device:
   - QR code: connects to the address in it;
   - typed code: lists the devices announcing an open pairing by name ("Pixel 9", "Laptop"),
     picks it at once if there is only one, and connects.
3. **SPAKE2.** Both send `{ "type": "pake", "message" }` (identities member/new as in
   [CRYPTO.md](CRYPTO.md#lan-pairing)) and derive the session key from the code and the
   `pairingId`. The code never travels over the network; a wrong guess ends the pairing.
4. **Request.** The new device sends `{ "type": "request", "request" }`: its public key and
   device name, sealed with the session key.
5. **Confirm.** The member opens it. A wrong code fails here, and the pairing ends on both
   sides. Otherwise the member asks **"Add *name*?"** (after the fingerprint / screen-lock check
   on Android, as for server pairing).
6. **Response.** On yes, the member sends `{ "type": "response", "response" }`:
   `{ "groupId", "keyring", "group" }`, sealed with the session key, after first adding the new
   device to `additions`.
7. **Done.** The new device stores keyring and group state and closes the pairing connection. It
   then connects to the group's devices normally (discovery tag, Noise) and pulls everything.
   The member passes the new group state to the other peers.

Each pairing allows one try and lives 5 minutes; the TXT entries disappear when it ends. Somebody
on the same network sees that a pairing is open and the showing device's name, but can't join
without the code. The member's "Add *name*?" confirmation stops a stranger who races the real
device and happens to guess the code.

In a server group, devices pair through the server as before; the server is then needed only for
the device's token.

### Managing a local group

- **Removing a device / regenerating** (administrator only):
  1. The administrator device makes a new passphrase and a new current key (`keyVersion + 1`).
  2. It writes an epoch with the devices that stay, their key boxes and the new administrator
     key, signed with the old one, and stores the new signing key.
  3. Members accept a connection with the **previous** key version's PSK only from devices listed
     in the newest epoch they know, and send them the group state. A removed device that connects
     gets `error: "removed"`; it deletes its group data and keeps its notes.

  A local group stores no envelopes, so there is nothing to re-encrypt. If two devices with the
  administrator key regenerate at the same time, the merge rule picks one epoch everywhere, and
  devices that took the other one read their box from the winner.
- **Taking over the administrator role:**
  1. The user enters the passphrase on any member.
  2. The device derives the signing key with the epoch's `kdf` and checks that it matches
     `adminKey`.
  3. It signs a new epoch (same key) with itself as `adminDevice`.
- **Only the administrator device removes devices** (owner's decision). It can't be removed
  itself, and other devices can't remove each other.

### Connecting a server

On the administrator device, "Use a server":

1. It registers an account with the group's **current keyring**, wrapped with the passphrase.
   The user types the passphrase again, or regenerates it. The registration also sends
   `adminKey`, which stays the same as long as the passphrase does.
2. It creates a server device for every other member with `POST /v1/devices`
   (administrator device only; `{ "publicKey", "deviceName", "keyBox" }` →
   `{ "deviceId", "token" }`).
3. It writes an epoch with `server`: `{ "url", "username", "accountId", "devices":
   { "<peerKey>": <sealed { deviceId, token }> } }`, each entry sealed to that device's public
   key ([CRYPTO.md](CRYPTO.md#sealed-server-tokens)).
4. Every member that receives the epoch stores the account and becomes part of the server
   group.
   - Records upload once. Copies of the same record from several devices end as identical
     merges.
   - Members that are offline at that moment get the epoch from any peer later.

**While a group has a server:**
- the server's device list, pairing and [key rotation](#key-rotation) apply;
- the group state is kept but not changed;
- the account stores the current `adminKey`:
  - **set** at registration, at regeneration (`POST /v1/account/rotate`) and when the role is
    taken over (`POST /v1/account/admin/takeover`) – the moments when the passphrase is entered
    anyway;
  - **read** by every device from `GET /v1/account`, which caches it.

  Accounts created before this have none; the first takeover or regeneration sets it.

### Leaving the server

Possible for every server group, also one that was created on a server. On the administrator
device, "Stop using the server":

1. **Fetch everything.** The administrator device runs a pass (every record) and downloads all
   blobs it doesn't have yet (`download_all_blobs`), so nothing exists only on the server. Other members get missing files
   from it over the LAN later.
2. **Sign the local epoch** with the signing key of the current `adminKey`. If the device
   doesn't hold it, the user types the passphrase.
   - `serial` = the last local epoch's + 1 (1 if the group never had one).
   - `devices` = the account's current devices (public keys and names).
   - `kdf` = the parameters of the server's wrapped keyring, so the passphrase keeps working
     for taking over.
   - `keyVersion` = the current one, `keyBoxes` empty (everyone already has the key), `server`
     = null.
3. **Leave.** It sends `POST /v1/account/leave` with `{ "group" }`, the group state sealed as an
   envelope (`type` `group`, `id` = groupId, current key). The administrator device only. The
   server then:
   - deletes all records and blobs at once (the storage is freed);
   - keeps only the account id, the device tokens and that envelope for **90 days**;
   - answers every request of the account with `410` `{ "error": "group_left", "group":
     <envelope> }`.
4. **Other members** learn of it from that `410`, or from a peer on the LAN (`group`). Each one:
   - opens the envelope;
   - checks the signature against the `adminKey` it cached;
   - drops the account (token, seq, server revisions);
   - continues as a local group with the same keyring.

   Their notes stay; nothing has to sync again between devices that were already in sync.

After the 90 days the server forgets the account. A device that only comes back later gets `401`
and still meets the rest of the group on the LAN. Its keyring is unchanged, and the peers send it
the group state.

**Removed or left?** A `401` normally means "removed from the account" (see
[Accounts and keys](#accounts-and-keys)), so devices delete their sync data. A device that also
has a local group state does this instead:

- it keeps the keyring and stops using the server;
- if a peer on the LAN refuses it (not in the group), it deletes its group data then;
- if no peer accepts it within 30 days, it deletes its group data too.

### Changing networks

A group is not tied to a network: it is defined by its keys, and the tag is derived from them.

- **Any shared network works.** Devices find each other on any network they share (home,
  office, a phone's hotspot) and sync what changed while they were apart. Changes stay dirty
  per peer until they meet again; that is the normal offline case.
- **Server groups** sync over the server in the meantime.
- **Networks that block device-to-device traffic** (client isolation in hotels, cafés, guest
  WiFi, many company and university networks, or a VPN on one device) show no peers. Clients
  then show "No other devices found on this network" and suggest:
  - a hotspot;
  - the manual address;
  - a server.
- **On a network change** the client restarts discovery and drops connections to peers that are
  gone. This covers WiFi to WiFi, WiFi to mobile data, and a new IP address.

### Platform notes (LAN)

- Android: `NsdManager` for discovery (part of AOSP, decision 0003), a `WifiManager.MulticastLock`
  while discovering, and the local-network permission on Android versions that require it. The
  session runs while the app is open; in the background the periodic sync job (WorkManager,
  about every 15 minutes) opens it for about 10 seconds, so phones also catch up without being
  opened. Instant background LAN sync would need a foreground service (not planned).
- Desktop: the `mdns-sd` crate; the listener runs while the app is open.

## Future: block deltas

Not part of v1. Typing in a long note currently sends the whole note; deltas send only the changed
blocks (typically 50–500 bytes).

- An envelope with `kind: "delta"` carries a list of block operations against its `baseRevision`:

  ```json
  {
    "base": 41,
    "ops": [
      { "op": "put", "block": { "type": "text", "id": "b7", "style": "body", "content": { … } }, "after": "b3" },
      { "op": "delete", "id": "b9" },
      { "op": "move", "id": "b4", "after": null },
      { "op": "meta", "folderId": "…", "pinned": true }
    ]
  }
  ```

  `put` inserts or replaces a whole block; `after` is the preceding block id (`null` = first,
  omitted for a replaced block = keep the position). `delete` removes a block, `move` changes its
  position, `meta` changes note-level fields.
- The core provides `diff(old, new) → ops` and `apply(document, ops)`, both covered by vectors.
- **Delta chains**: the server keeps, per note, the latest snapshot plus the deltas after it; pull
  returns the snapshot and the chain. A new device downloads the latest snapshot plus the deltas.
- **Compaction**: the server cannot merge deltas (it only sees ciphertext). After about 50 deltas
  or 64 KB of deltas on a note, the next client that writes uploads a `snapshot`; the server then
  drops the deltas up to that revision. A snapshot is always allowed instead of a delta.
- Introducing it: servers announce support in `/v1/info` (`"kinds": ["snapshot", "delta"]`);
  clients send deltas only to such servers. Older clients that receive a delta they cannot apply
  pull the snapshot instead (to be specified with the extension).

## Compression

- Writers compress the JSON with zstd (any level; the Rust core uses its fastest, about level 1)
  when it is **larger than 1 KB** and the result is smaller, and use encoding `1`. Otherwise
  they send encoding `0`. Long notes shrink 3–10×; the initial sync of many notes profits most.
- Readers accept any valid zstd frame and stop at **64 MiB** of output (an envelope that unpacks
  to more is invalid), so a hostile envelope can't exhaust memory.
- Blobs (attachments) are not compressed: photos and PDFs are compressed already, so zstd saves
  almost nothing (0–3 %). See [Future: attachment compression](#future-attachment-compression).
- Local storage is not compressed either: notes are small text inside the encrypted database
  (thousands of notes take a few MB), the full-text index needs the plain text anyway, and every
  open and save would pay for it.
- The server never looks inside, so it needs no change. The size limits of envelopes and push
  requests apply to what is sent, i.e. after compression.
- **Caveat**: compressing before encrypting lets ciphertext sizes reveal something about the
  content if an attacker can inject text and watch sizes (CRIME-style). Not a realistic threat
  for one user's own notes; for shared notes, padding sizes or not compressing will be decided
  with that feature.
- Pure Rust zstd in the core (`ruzstd`), so it builds for Android, desktop and Wasm alike.
  Fixtures: the compressed case in [test-vectors/sync/envelopes.json](test-vectors/sync/envelopes.json)
  (made with libzstd, so it also checks that the core reads other compressors).

## Future: attachment compression

Not built. Photos are the bulk of what is synced and stored: a camera photo is 3–8 MB, a scan
(already JPEG, at most 2400 px) 0.3–1 MB, a drawing a small PNG. Two independent steps were
considered (October 2026); both happen only in the sync engine on the devices – the server keeps
storing ciphertext and needs no change beyond accepting the new encodings.

### Lossless: smaller blobs, bit-identical files (planned first)

- **JPEG** recompression with Lepton (Microsoft's pure-Rust port `lepton_jpeg`, used by
  OneDrive): about **20–23 % smaller**, and decompression restores the **bit-identical** original
  file. **PNG**: re-deflate with `preflate-rs` (same family) or plain zstd.
- Only on the wire and on the server: the local file stays the plain JPEG/PNG, so opening an image
  costs nothing extra. Roughly 0.1–0.3 s per typical photo on a phone for each upload and download,
  in the background; modest memory (works in blocks).
- **Format:** a blob gets an encoding byte in front of the content inside the encryption (like the
  envelope payload): `0` = the file as is, `1` = Lepton JPEG, `2` = preflate/zstd PNG. Writers
  choose `1`/`2` only when the result is smaller and verify that decoding reproduces the input;
  readers check the attachment record's `sha256` after decoding (as today), so a faulty codec can
  never corrupt an image silently. Old blobs (no encoding byte) stay readable by key version.
- **Open before building:** that `lepton_jpeg` builds for all Android ABIs (arm64-v8a,
  armeabi-v7a, x86_64) and Wasm; vectors with a real JPEG and PNG.
- No decision needed about originals: every device and the server keep full quality.

### Lossy: much smaller, a user decision (open)

Scaling photos to about 2500 px at JPEG quality ~85 shrinks them **5–8×** (5 MB → 0.5–1 MB) with
no visible difference on phone and laptop screens, but loses detail for zooming far in or
printing. Cost: decoding at a reduced size (Android `inSampleSize`) needs ~12–25 MB of RAM
briefly and ~0.2–0.5 s on a mid-range phone, once when the photo is added or synced; afterwards
images load **faster** (less to decrypt and decode, which also helps the list thumbnails). Three
variants were discussed; the owner hasn't chosen:

1. **Original stays on the phone that took it, sync carries a compressed copy.** Least traffic
   and server space. The attachment record needs a second checksum and size for the synced copy
   (devices verify downloads against it). Risk: the original exists only on that phone (and in its
   backups); lose the phone and only the compressed copy remains.
2. **Compressed copy synced, the original uploaded too and downloaded on request** ("Download
   original"). Nothing is lost; other devices stay small; the server stores ~15 % more than today.
   Needs a second blob per attachment (original and copy) in the format and the protocol.
3. **Compressed everywhere, with a per-device setting "Keep original photos"** (off by default):
   simplest; with the setting on, nothing changes from today.

Lossless and lossy combine: a scaled-down JPEG can still be Lepton-compressed for sync.

## Future: shared notes and live collaboration

- Per-note keys, wrapped for each participant with their public key; a shared note's envelopes use
  its note key instead of the account key.
- Live collaboration: a text CRDT (e.g. Automerge or Yrs) inside text blocks, so concurrent typing
  in the same paragraph merges character by character. That changes the document format (an edit
  history instead of a snapshot) and needs its own decision.
- Transport: the existing WebSocket gets new message types (e.g. `presence`, `ops` per note),
  which v1 peers ignore. Mention notifications build on the same channel.

## Open questions

1. Rate limits for the unauthenticated pairing endpoints (someone who knows a username can keep
   replacing its open pairing).
2. When to introduce deltas and a CRDT for text blocks.
3. How much metadata the server may see (record types? sizes? write timing?) – padding and
   batching vs. latency.
4. Background sync on Android: periodic only, or UnifiedPush as an optional add-on?
5. An official hosted instance (and who runs/pays for it); admin web UI.
6. Default quotas: storage limits per account exist (decision 0014); a default for an official
   hosted instance and limits on the number of records/blobs are open.
7. Tombstone garbage collection (after all devices have seen them).
8. Attachment compression: lossless recompression of JPEG/PNG blobs is planned; whether photos
   should also be scaled down, and which variant – see
   [Future: attachment compression](#future-attachment-compression).
9. LAN sync: a manual `host:port` (left out for now).
