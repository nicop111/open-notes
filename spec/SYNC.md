# Open Notes sync (draft)

> **Status: proposal – nothing here is decided.** The design of sync and end-to-end encryption is
> the owner's decision. This file collects the current ideas so that all components can discuss
> one text. Once a point is decided, record it in [decisions/](decisions/) and move it out of the
> "open questions" list.

## Goals

- Sync all records ([FORMAT.md](FORMAT.md#records)) and attachment blobs between a user's devices.
- **End-to-end encrypted**: the server stores ciphertext and the minimum metadata needed to route
  and order records. It never sees note content, folder names, tags or file names.
- Offline-first: every client keeps working without the server and syncs later.
- **Near real time**: while devices are online with the app open, a change shows up on the other
  devices in well under a second (target: < 300 ms network time, < 1 s from the last keystroke).
- **Small transfers**: typing in a long note sends the changed blocks, not the whole note.
- Clients on different versions can sync together (same forward-compatibility rules as the format).
- **Easy to self-host, able to grow**: one Docker image that runs on a small VPS in minutes and,
  with different configuration, scales out to a large hosted platform (see
  [Deployment and scaling](#deployment-and-scaling)).

## What the data model already provides

- Client-generated UUIDs, `revision` per record (locally also `syncedRevision`), `deletedAt`
  tombstones, implicit default folder (`folderId: null`) – see [FORMAT.md](FORMAT.md).
- A per-installation 256 bit **data key** and a password-wrapped copy of it
  ([CRYPTO.md](CRYPTO.md#encryption-at-rest)).
- **Per-block ids** in note documents: the unit for change exchange and merging (below).
- The server is written in Rust and self-hostable ([decision 0005](decisions/0005-self-hostable-rust-server.md));
  protocol types and the merge logic live in the shared core.

## Proposed model

### Accounts and keys

- An account has an **account key** (256 bit). For the first device it is that installation's
  current data key; its password-wrapped copy is uploaded to the server.
- **Joining** a second device: log in, download the wrapped account key, unwrap it with the
  encryption password. That device already has its own data key, so it re-encrypts its local
  data with the account key (or keeps its local key and stores the account key next to it –
  open question).
- Login authentication must not reveal the encryption password to the server (e.g. a separate
  value derived from the password, or OPAQUE/SRP – open question).

### The wrapped account key on the server

The server must store the password-wrapped account key so new devices can join. Whoever gets a
copy of the server's data (a breach, a backup, a hosting provider) can try passwords offline,
without any rate limit. Two rules for the copy that leaves the device:

- **Argon2id instead of PBKDF2.** The uploaded copy is wrapped with a key derived by Argon2id
  (RFC 9106), which needs a lot of memory per guess and so makes GPU/ASIC guessing far more
  expensive than PBKDF2 (today 210 000 iterations, cheap on a GPU). Proposed parameters:
  **64 MiB memory, 3 passes, parallelism 1**, 16 byte random salt, 32 byte output – about 0.3–1 s
  on a phone, done once per unlock or join. The parameters are stored next to the salt so they can
  be raised later (re-wrap on the next unlock):

  ```json
  { "kdf": "argon2id", "memoryKiB": 65536, "passes": 3, "parallelism": 1, "salt": "…", "wrappedKey": "…" }
  ```

  The Rust core implements it (the pure Rust `argon2` crate), so every client gets it through the
  bindings, including Wasm. Readers keep accepting `pbkdf2-sha256` for existing local copies and
  backups; the local copy and new encrypted backups switch to Argon2id too.
- **No password hint on the server.** The wrapped key format has an optional `hint` in plain
  text. A hint can make guessing much easier (and may contain personal details), so it is
  **never uploaded**: clients strip it before upload, and the server rejects a wrapped key that
  contains one. The hint stays on the device only (shown on that device's unlock screen); a new
  device joining the account has no hint.
- A strong encryption password still matters most; clients should show a strength indicator
  when it is set.

Both change [CRYPTO.md](CRYPTO.md) (new `kdf` value, hint rule) and are done with the
`spec-change` skill once decided.

### Encrypted envelope

Everything the server stores for a record is an envelope:

```
{ id, type, kind, revision, baseRevision, serverSeq, deleted, ciphertext }
```

- `kind` is `snapshot` (the whole record) or `delta` (changes to a note, see below).
- `ciphertext` = AES-256-GCM(accountKey, payload) with **`id`, `type`, `kind` and `revision` bound
  as associated data**, so the server cannot swap envelopes between records, kinds or revisions.
- The payload starts with a one-byte **encoding**: `0` = JSON, `1` = zstd-compressed JSON (see
  [Compression](#compression-optional)). Unknown encodings: keep the envelope, don't apply it,
  ask the user to update.
- `serverSeq` is a per-account counter assigned by the server; clients pull "everything after
  seq N".
- Attachment blobs are uploaded once (immutable), encrypted like local attachments
  ([CRYPTO.md](CRYPTO.md#encryption-at-rest)) and referenced by attachment id. They are not part of the real-time path:
  the record arrives first, the blob follows in the background, and clients show a placeholder
  until it is there.

### Exchanging changes instead of whole notes

Folders, attachments metadata and smart folders are small: they always travel as snapshots. Note
documents can also travel as **deltas**: a list of block operations against a known revision.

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

- `put` inserts or replaces a whole block (a paragraph, a table, an attachment reference). The
  smallest unit is a block: typing sends the changed paragraph (typically 50–500 bytes), not the
  note. `after` is the id of the preceding block (`null` = first); for a replaced block it is
  omitted and the position is kept.
- `delete` removes a block, `move` changes its position, `meta` changes note-level fields
  (folder, pinned, tombstone, …).
- A client builds a delta by comparing the last synced document with the current one by block id
  (the core provides `diff(old, new) → ops` and `apply(document, ops)`; both are covered by test
  vectors).
- **Compaction**: the server cannot merge deltas (it only sees ciphertext). After about 50 deltas
  or 64 KB of deltas on a note, the next client that writes uploads a `snapshot` instead; the
  server then drops the deltas up to that revision. A new device downloads the latest snapshot plus
  the deltas after it.
- A client may always send a snapshot instead of a delta (e.g. after a large paste); deltas are an
  optimization, never required.

### Writes and conflict detection

- Every write carries `baseRevision`, the revision the client changed. The server accepts it only
  if that is still the current revision (**compare-and-swap**), stores it with
  `revision = baseRevision + 1` and the next `serverSeq`, and acknowledges with both.
- If another device was faster, the server answers **conflict** with the envelopes the client is
  missing. The client merges (below) and retries. No timestamps are compared, so wrong device
  clocks cannot lose data.
- Writes are batched: one request may carry several envelopes (e.g. a note and its new
  attachment record); each is checked on its own.

### Conflict handling

- **Block-level merge** for notes: both sides' changes since the common revision are applied by
  block id. Edits to different blocks merge cleanly (typing on the laptop in one paragraph while
  the phone checks a checklist item). If both sides changed the **same block**, the later write
  wins for that block, and the losing version is kept as a copy right below it (or in the note's
  history), so no typed text disappears silently.
- Other records: last writer wins per record (by server order), same as today's backup import.
- Later, for live collaboration on shared notes: a text CRDT (e.g. Automerge or Yrs) inside text
  blocks, so concurrent typing in the same paragraph merges character by character. That changes
  the document format (an edit history instead of a snapshot) and needs its own decision.

### Real-time delivery

- **Notification channel**: every online client keeps a WebSocket to the server. When an
  account's `serverSeq` advances, the server sends only `{ "seq": 1234 }` to the account's other
  connections – no content, no record ids. The client then pulls everything after its last seq
  (usually one small delta) over the same connection or HTTPS.
- **Push on save**: clients upload right after their local autosave (debounce about 300–500 ms
  after the last keystroke), not on a timer. While offline they queue changes and send them in
  one batch when back.
- **Rust server**: one broadcast channel per account (tokio + axum); with SQLite for small
  self-hosted installs and PostgreSQL (LISTEN/NOTIFY across server instances) for larger ones.
  Idle WebSockets cost little, so thousands of connections fit on a small machine.
- Expected latency on a normal connection: encrypt < 1 ms, upload 30–150 ms, server write and
  notification < 10 ms, notified device fetches and decrypts 30–150 ms → roughly 0.1–0.3 s
  network time.
- Fallbacks: if the WebSocket cannot be kept (proxies), long polling on the pull endpoint; on
  reconnect a client always pulls everything after its last seq, so missed notifications never
  lose data.

### Compression (optional)

- Payloads may be compressed with **zstd** before encryption (encoding byte `1`). Writers compress
  only payloads larger than about 1 KB and only if the result is smaller; deltas of a single
  paragraph are sent uncompressed. Readers must support it once the feature exists.
- Helps mostly for snapshots of long notes and for the initial sync of a new device (JSON
  typically shrinks 3–5×). Attachment blobs (images, PDFs) are usually compressed already and are
  sent as they are.
- Compression happens in the core (pure Rust zstd, so it also works in the Wasm build).
- **Caveat**: compressing before encrypting lets ciphertext sizes reveal something about the
  content if an attacker can inject text and watch sizes (CRIME-style attacks). For a single
  user's own notes this is not a realistic threat; for shared notes, revisit (e.g. disable
  compression or pad sizes).

### Platform notes

- **Android without Google Play services** ([decision 0003](decisions/0003-no-proprietary-platform-services.md)):
  no Firebase push. Real-time works while the app is open (WebSocket); in the background Android
  only allows periodic sync (WorkManager, at least every 15 minutes). For instant background sync
  the option that fits decision 0003 is **UnifiedPush** (e.g. a self-hosted ntfy server) carrying
  the same content-free `{ seq }` notification.
- Desktop and web keep the WebSocket while running.

### Metadata the server sees

Record ids and types, envelope sizes, kinds (snapshot/delta) and the timing of writes, plus the
Argon2id-wrapped account key (without hint, see above). Real-time
sync makes the timing fine-grained (the server can tell when someone is typing in some note,
not what). Padding sizes or batching on a timer would hide more at the cost of latency – see the
open questions.

### Deployment and scaling

The same server binary and Docker image serve a single person on a small VPS and a large hosted
platform; only the configuration (storage backends, number of instances) differs. Because the
server only stores and forwards ciphertext (no indexing, no previews, no processing), it needs
little CPU per user and scales mostly with storage and connections.

#### Packaging

- One statically linked Rust binary (`opennotes-server`, musl) in a minimal image (distroless or
  `scratch`), about 20 MB, for **amd64 and arm64** (Raspberry Pi and ARM VPS included), published
  to a container registry (e.g. `ghcr.io/nicop111/open-notes-server`) with version tags.
- Configured by environment variables (or a config file), e.g. `OPENNOTES_PUBLIC_URL`,
  `OPENNOTES_DATABASE_URL` (`sqlite:///data/opennotes.db` or `postgres://…`),
  `OPENNOTES_BLOB_STORE` (`file:///data/blobs` or `s3://bucket`), `OPENNOTES_REGISTRATION`
  (`open`, `invite`, `closed`).
- Database migrations run automatically at startup; updating is pulling the new image and
  restarting. Endpoints for operations: `/healthz` (liveness/readiness) and `/metrics`
  (Prometheus).
- Clients let the user enter a server URL, so any self-hosted instance works with the official
  apps.

#### Small setup: one VPS

A `docker-compose.yml` in `server/` with the server and Caddy as reverse proxy (automatic HTTPS
via Let's Encrypt, WebSocket support out of the box):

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

- Setup: point a domain at the VPS, set it in the file, `docker compose up -d`. The first account
  can create invites (admin); `opennotes-server invite` does the same from the command line.
- Storage: SQLite and blob files on one volume – no separate database server. A 1 vCPU / 1 GB RAM
  VPS is enough for a family or a few hundred users.
- Backups: copy `./data` (or `opennotes-server backup`, which takes a consistent SQLite snapshot).
  Everything in it is already end-to-end encrypted, so backups can go to any storage provider
  without extra encryption. Without the users' passwords nobody can read them.

#### Large setup: hosted platform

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

#### Growing from small to large

- SQLite mode runs exactly **one** instance (it cannot be shared between servers); that is the
  only limit of the small setup.
- `opennotes-server migrate --to postgres://… [--blobs s3://…]` copies an existing installation to
  PostgreSQL and object storage; clients notice nothing (same URL, same data, same `serverSeq`).
- Both backends implement one storage interface in the server and run the same protocol test
  suite, so the small setup is not a second-class variant.

### Later: shared notes

Per-note keys, wrapped for each participant with their public key; live collaboration (CRDT text
blocks, presence) and mention notifications build on that.

## Open questions

1. Authentication scheme (password-derived auth key, OPAQUE, passkeys…).
2. Re-encrypt on join vs. keep a local data key per installation.
3. Argon2id parameters (64 MiB / 3 passes proposed) – lower for old phones, or higher?
4. Same-block conflicts: keep the losing version as a copy below, or in a per-note history?
5. When to introduce a CRDT for text blocks (with shared notes, or earlier?).
6. How much metadata the server may see (record types? sizes? write timing?) – padding and
   batching vs. latency.
7. Compaction thresholds for deltas (count/size), and whether the server may ask a client to
   compact.
8. Key rotation and password change across devices.
9. Background sync on Android: periodic only, or UnifiedPush as an optional add-on?
10. Registration and administration: invite-only by default for self-hosting? Admin web UI or
    command line only? An official hosted instance (and who runs/pays for it)?
11. Default quotas (storage, attachment size) and whether self-hosters can change them per user.
