# Open Notes sync (protocol v1)

> **Status:** v1 is decided ([decision 0008](decisions/0008-sync-v1.md)): accounts, the encrypted
> envelope, snapshot exchange with compare-and-swap, block-level merging, blobs and real-time
> notifications. Sections marked **future** describe planned extensions; they are not part of v1
> and v1 implementations need not support them. Open points are listed at the end.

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
- A per-installation 256 bit **data key** and a password-wrapped copy of it
  ([CRYPTO.md](CRYPTO.md#encryption-at-rest)).
- **Per-block ids** in note documents: the unit for merging (and later for deltas).
- The server is written in Rust and self-hostable ([decision 0005](decisions/0005-self-hostable-rust-server.md));
  protocol types and the merge logic live in the shared core (`core/opennotes-sync`).

## Accounts and keys

> **Decided replacement:** [decision 0011](decisions/0011-passphrase-device-pairing-admin-device.md)
> (generated recovery passphrase, one-time code / QR pairing, device key boxes, regenerating passphrase and account
> key together, an admin device). Not built yet; this section describes v1.

- An account has a random 256 bit **account key**, created by the device that registers the
  account. It encrypts everything the server stores for the account.
- Every installation **keeps its own data key** for local storage. The account key is stored on
  the device next to it, inside the encrypted local database (so it is protected by the data key),
  and is used only for envelopes and blobs. Joining, logging out or (later) rotating the account
  key never re-encrypts local data.
- The **encryption password** protects the account key on the server. On register and join a
  client also wraps its local data key with the same password, so one password works on every
  device.
- **Key derivation** ([CRYPTO.md](CRYPTO.md#account-keys-for-sync)): one Argon2id run on the
  password gives a master key; HKDF splits it into the **wrapping key** (encrypts the account key)
  and the **auth key** (proves knowledge of the password to the server). The server cannot derive
  the wrapping key from the auth key.
- The server stores the Argon2id-wrapped account key **without hint** and an Argon2id hash of the
  auth key. Whoever copies the server's data can still guess passwords offline against the wrapped
  key – Argon2id (64 MiB, 3 passes) makes each guess expensive; a strong password matters most and
  clients show a strength indicator when it is set.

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
| `revision` | Server revision of this version: 1 for the first write, then +1 per accepted write. Unrelated to the record's local `revision` field. |
| `baseRevision` | Only in push requests: the server revision the client changed (0 for a new record). |
| `serverSeq` | Per-account counter assigned by the server on every accepted write. Only in responses. |
| `deleted` | `true` if the record is a tombstone (`deletedAt` set). Lets the server delete blobs of deleted attachments; carries no content. |
| `expiresAt` | Optional, Unix ms. Set by clients to the record's own `expiresAt` (clips); the server deletes the record at that time ([Expiring records](#expiring-records)). Omitted or `null` = never. |
| `ciphertext` | Base64 of `nonce (12) ‖ AES-256-GCM(accountKey, payload, aad) ‖ tag (16)`. |

- **Associated data** binds the envelope to its place, so the server cannot swap envelopes
  between records, kinds or revisions: the UTF-8 bytes of
  `"open-notes/envelope/v1\n" + type + "\n" + id + "\n" + kind + "\n" + revision` with
  `revision` in decimal (e.g. `open-notes/envelope/v1\nnote\n4f1…\nsnapshot\n5`).
- **Payload** = one encoding byte followed by the content: `0` = UTF-8 JSON of the record exactly
  as in FORMAT.md (the record's own `revision` field is meaningless to other devices and ignored).
  `1` is reserved for zstd-compressed JSON ([future](#future-compression)). Unknown encodings:
  keep the envelope, don't apply it, ask the user to update.
- A client checks after decrypting that the record's `id` equals the envelope `id`.

### Blobs

- The bytes of an attachment are one immutable blob per attachment id:
  `nonce (12) ‖ AES-256-GCM(accountKey, bytes, aad) ‖ tag (16)` with associated data
  `"open-notes/blob/v1\n" + attachmentId` (UTF-8). This is the local attachment layout with the
  account key instead of the data key, so devices re-encrypt when uploading and downloading.
- A client uploads the blob **before** pushing the attachment record, so a record never refers to
  a blob that is missing for long. Blobs are not on the real-time path: the record arrives first,
  the blob is downloaded in the background, and clients show a placeholder until it is there.
- After decrypting, clients check the attachment record's `sha256`.
- When an attachment tombstone is accepted, the server deletes the blob with the same id.

## HTTP API

Base path `/v1`, JSON bodies (`application/json`) unless noted. Authenticated endpoints need
`Authorization: Bearer <token>`. Unknown request fields are ignored; clients ignore unknown
response fields.

**Errors**: HTTP status plus `{ "error": "<code>", "message": "…" }`. Codes: `bad_request` (400),
`unauthorized` (401: missing/invalid token or wrong credentials), `forbidden` (403),
`not_found` (404), `username_taken` (409), `registration_closed` (403), `invalid_invite` (403),
`too_large` (413), `rate_limited` (429, with `Retry-After`), `unsupported` (400/422),
`internal` (500). Clients treat unknown codes by status.

### Server and accounts

| Request | Body → response |
| --- | --- |
| `GET /v1/info` | → `{ "protocol": 1, "server": "opennotes-server 0.1.0", "registration": "open" \| "invite" \| "closed" }` |
| `POST /v1/prelogin` | `{ "username" }` → `{ "kdf": "argon2id", "memoryKiB", "passes", "parallelism", "salt" }`: the parameters of the account's wrapped key. For unknown usernames the server answers with default parameters and a salt derived from a server secret and the username, so the answer does not reveal whether an account exists. |
| `POST /v1/accounts` | `{ "username", "authKey", "accountKey": <wrapped key>, "inviteCode"?, "deviceName" }` → session. Registers an account and logs this device in. `authKey` is Base64 (32 bytes). `accountKey` must use `argon2id` with at least the server's minimum parameters and must not contain `hint`. |
| `POST /v1/sessions` | `{ "username", "authKey", "deviceName" }` → session. Logs a device in. |
| `DELETE /v1/sessions/current` | → 204. Logs this device out (revokes its token). |
| `GET /v1/account` | → `{ "accountId", "username", "admin", "seq", "devices": [ { "id", "name", "createdAt", "lastSeenAt", "current" } ] }` |
| `GET /v1/account/key` | → the wrapped account key. |
| `PUT /v1/account/password` | `{ "authKey", "newAuthKey", "accountKey": <new wrapped key> }` → 204. Changes the encryption password: the account key stays the same, only its wrapping and the auth key change. Other devices keep working; they use the new password on their next unlock or login. |
| `DELETE /v1/devices/{id}` | → 204. Revokes another device of the account. |
| `POST /v1/invites` | admin only, `{ "expiresInDays"? }` → `{ "code", "expiresAt" }` |

A **session** response is `{ "accountId", "deviceId", "token", "admin" }`. Tokens are opaque
strings; the server stores only their SHA-256.

**Usernames** are trimmed and lower-cased, 1–64 characters, no control characters.
Failed logins are rate limited per username (HTTP 429).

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
  envelope will not help.
- `seq` is the account's sequence number after the request.

**Pull** – `GET /v1/records?after=<seq>&limit=<n>` (limit default and maximum 500):

```json
{ "envelopes": [ <envelope with serverSeq> … ], "seq": 1240, "more": false }
```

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
  stored envelope. A push whose `baseRevision` refers to an expired record is answered like one
  for a missing record (`conflict` without `current`).
- `expiresAt` is not covered by the encryption: the server could change it, so clients use the
  `expiresAt` inside the decrypted record and ignore the envelope's. A client never pushes a
  record that has already expired and drops expired records it pulls.
- Devices remove expired records on their own (FORMAT.md, "Clip"); the server sends no deletion
  for them.

### Blobs

| Request | Meaning |
| --- | --- |
| `PUT /v1/blobs/{id}` | Body: the encrypted blob (`application/octet-stream`). 201 = stored, 200 = existed already (blobs are immutable; the body is ignored). 413 if larger than the server's limit (default 100 MiB). |
| `GET /v1/blobs/{id}` | 200 with the blob, 404 if missing (not uploaded yet, or deleted). |
| `HEAD /v1/blobs/{id}` | 200 / 404. |

### Real-time notifications

- `GET /v1/events` upgrades to a WebSocket. Authentication: the `Authorization` header, or
  `?token=` for clients that cannot set headers (browsers).
- Server → client: JSON text messages with a `type`. v1 sends only
  `{ "type": "seq", "seq": 1234 }`: once right after connecting and whenever the account's seq
  advances by a write from **another** device. No content, no record ids. The client then pulls
  everything after its last seq.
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
4. **Download blobs** of attachment records whose bytes are missing.
5. **When**: after every local save (debounced 300–500 ms after the last keystroke), on every
   `seq` notification, on start and on reconnect. While offline, changes simply stay dirty and
   go out in one batch later.

Records that were never synced and are deleted locally simply disappear; once synced, a deletion
is a tombstone.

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
the expiry time of clips and the timing of writes, plus the Argon2id-wrapped account key (without hint) and a hash of the
auth key. Real-time sync makes the timing fine-grained (the server can tell when someone is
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
  passwords nobody can read them.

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

## Future: compression

- Payload encoding `1`: zstd-compressed JSON, only for payloads larger than about 1 KB and only if
  the result is smaller. Mostly helps snapshots of long notes and the initial sync (JSON shrinks
  3–5×). Blobs are sent as they are.
- Pure Rust zstd in the core, so it also works in the Wasm build. Readers must support it before
  any writer uses it (announce via `/v1/info`).
- **Caveat**: compressing before encrypting lets ciphertext sizes reveal something about the
  content if an attacker can inject text and watch sizes (CRIME-style). Not a realistic threat
  for one user's own notes; for shared notes disable it or pad sizes.

## Future: shared notes and live collaboration

- Per-note keys, wrapped for each participant with their public key; a shared note's envelopes use
  its note key instead of the account key.
- Live collaboration: a text CRDT (e.g. Automerge or Yrs) inside text blocks, so concurrent typing
  in the same paragraph merges character by character. That changes the document format (an edit
  history instead of a snapshot) and needs its own decision.
- Transport: the existing WebSocket gets new message types (e.g. `presence`, `ops` per note),
  which v1 peers ignore. Mention notifications build on the same channel.

## Open questions

1. Key rotation of the account key (e.g. after removing a stolen device) – decided in
   [decision 0011](decisions/0011-passphrase-device-pairing-admin-device.md).
2. Argon2id parameters (64 MiB / 3 passes chosen) – lower for old phones, or higher?
3. When to introduce deltas, compression and a CRDT for text blocks.
4. How much metadata the server may see (record types? sizes? write timing?) – padding and
   batching vs. latency.
5. Background sync on Android: periodic only, or UnifiedPush as an optional add-on?
6. An official hosted instance (and who runs/pays for it); admin web UI.
7. Default quotas (storage, attachment size) and whether self-hosters can change them per user.
8. Tombstone garbage collection (after all devices have seen them).
