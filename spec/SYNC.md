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
- Clients on different versions can sync together (same forward-compatibility rules as the format).

## What the data model already provides

- Client-generated UUIDs, `revision` per record (locally also `syncedRevision`), `deletedAt`
  tombstones, implicit default folder (`folderId: null`) – see [FORMAT.md](FORMAT.md).
- A per-installation 256 bit **data key** and a password-wrapped copy of it
  ([CRYPTO.md](CRYPTO.md#encryption-at-rest)).
- Per-block ids in note documents, so merging can later move below note level.

## Proposed model

### Accounts and keys

- An account has an **account key** (256 bit). For the first device it is that installation's
  current data key; its password-wrapped copy is uploaded to the server.
- **Joining** a second device: log in, download the wrapped account key, unwrap it with the
  encryption password. That device already has its own data key, so it re-encrypts its local
  data with the account key (or keeps its local key and stores the account key next to it –
  open question).
- Consider **Argon2id** instead of PBKDF2 for the password KDF before the wrapped key ever leaves
  the device.
- Login authentication must not reveal the encryption password to the server (e.g. a separate
  value derived from the password, or OPAQUE/SRP – open question).

### Records on the server

```
{ id, type, revision, serverSeq, deleted, ciphertext }
```

- `ciphertext` = AES-256-GCM(accountKey, record JSON) with **`type` and `id` bound as associated
  data**, so the server cannot swap records between ids or types.
- `serverSeq` is a per-account counter assigned by the server; clients pull "everything after
  seq N".
- Attachment blobs are uploaded once (immutable) and encrypted the same way, referenced by
  attachment id.

### Conflict handling

- Start with **last-writer-wins per record** (newer `updatedAt`, then higher `revision`), the same
  rule as backup import.
- Later: block-level merge for note documents using the block ids, or a CRDT.

### Later: shared notes

Per-note keys, wrapped for each participant with their public key; live collaboration and mention
notifications build on that.

## Open questions

1. Server language/stack and hosting (self-hostable?).
2. Authentication scheme (password-derived auth key, OPAQUE, passkeys…).
3. Re-encrypt on join vs. keep a local data key per installation.
4. KDF: keep PBKDF2 or move to Argon2id (needs a library on every platform).
5. Conflict resolution beyond last-writer-wins.
6. How much metadata the server may see (record type? sizes? timestamps?).
7. Key rotation and password change across devices.
