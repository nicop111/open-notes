# 0014 – Storage usage and quotas per account

- Status: decided (requested by the owner, structure chosen by Claude)
- Date: 2026-10-27

## Context

The owner asked for a "Cloud storage" section in the sync settings that shows how much the
account uses on the server, split into text and images, and its limit if there is one – and for
the server to support a storage limit per user. The server can't read anything (end-to-end
encryption), so the split must come from what it already sees.

## Decision

- `GET /v1/account/storage` reports bytes and counts of **records** (envelope ciphertexts) and
  **blobs** (attachment bytes), plus the account's `limit` (`null` = none). Clients label them
  "Text" and "Images and files". No new metadata reaches the server: it always knew envelope and
  blob sizes.
- `count.notes` (added 2026-10-28): how many records are live notes, so clients can show "N
  notes · M other entries" – the record count alone includes folders, attachment records,
  settings and tombstones and looked wrong to the owner. The server already knows record types
  and tombstone flags; optional, older servers leave it out.
- Limits are set by the server operator: a server default (`OPENNOTES_DEFAULT_QUOTA`, unset =
  no limit) and a per-account override (`opennotes-server quota <user> <size|none|default>`),
  stored in `accounts.quota_bytes` (schema v4; `NULL` = default, `-1` = no limit).
- Writes that would make usage grow beyond the limit are refused (`quota_exceeded`: rejected
  push result, `507` for blobs); shrinking writes, tombstones and blob replacement for key
  rotation always pass. Lowering a limit never deletes data.
- The client engine keeps refused records and attachments and retries them on later passes;
  the pass report says `storage_full`, and the apps show that the cloud storage is full.

## Consequences

- Usage is summed on demand (SQL over `records` and `blobs`); fine for the one-VPS setup, the
  large setup may keep counters.
- Tombstones and old record versions count while they exist (tombstones are kept forever for
  now, see "Open questions" in SYNC.md).
