# 0010 – Expiring clipboard snippets and synced settings

- Status: decided (requested by the owner, structure chosen by Claude); lifetime range and
  default changed by 0017
- Date: 2026-10-21

## Context

The owner asked for a "clipboard": a pinboard of immutable text snippets to move links and the
like between devices, each living for a user-defined time (1 minute to 24 hours, 1 hour by
default) and then removed for good on the devices **and the server**. Settings such as that
lifetime, showing notes of subfolders, and sorting/grouping (now per folder) should be stored in
the database and synced. The owner left the structure to Claude.

## Decision

- **New record type `clip`** (FORMAT.md, "Clip"): `text`, `createdAt`, `updatedAt` (last "push to
  top"), `expiresAt`. The text never changes; "push to top" moves `updatedAt` and `expiresAt`.
  At `expiresAt` every device deletes the record completely – no tombstone, no sync base left –
  and never pushes or applies an expired version. Clips are not part of backups.
- **The server learns the expiry**: envelopes get an optional plaintext `expiresAt`. The server
  hides records from pulls once it has passed and deletes them (envelope included) for good. This
  is the only way the server can remove them without reading them; it reveals the expiry time of
  clip envelopes (and that they are clips, via the type), nothing about their content. Clients
  trust only the `expiresAt` inside the encrypted record.
- **New record type `settings`**, one per account with the fixed id `settings`. Every preference
  is optional: a missing field means the default. A device writes the record only when the user
  changes something and then only the fields it changed, so a new device joining an account does
  not overwrite the account's settings with its defaults (a merge without a base keeps local
  values only for fields that local has set).
- **Per-list views** (sort and group) live in the settings record, in `views`, keyed by list
  (`folder:<id>`, `notes`, `all`, `smart:<id>`, `tag:<tag>`, `trash`); merges combine `views`
  key by key, so changing two folders on two devices keeps both.
- Device-specific preferences (theme, text size, dynamic color, which folders are expanded,
  gallery copies) stay local.

## Consequences

- Server schema gains an `expires_at` column and a periodic sweep; old servers would keep clips
  until a client deletes them (they ignore the unknown envelope field) – acceptable during early
  development, the protocol version stays 1.
- Clients get a clip table, a settings table and timers that purge expired clips; Android also
  schedules a purge in the background.
- Older clients keep `clip` and `settings` envelopes unapplied (unknown types) and apply them
  after an update; expired ones are dropped then.
