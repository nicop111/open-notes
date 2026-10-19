# 0009 – One sync engine for all clients, storage behind a trait

- Status: decided
- Date: 2026-10-19

## Context

Sync v1 (decision 0008) put the engine in `core/opennotes-sync-client` on top of
`opennotes-store`. Android still stores its data in Room (+SQLCipher), and its UI is built on
Room's observable queries; moving it to the Rust store first would rewrite its whole data layer.

## Decision

- The engine (pull, merge decision, push with compare-and-swap, blobs, WebSocket, accounts) works
  on a small storage trait, `opennotes_sync::storage::SyncStorage`: account, record JSON with its
  local revision, a conditional write (only if the local revision is unchanged – a local
  compare-and-swap, so a concurrent edit is never overwritten), per-record server state, the dirty
  list and attachment bytes.
- `opennotes-store` implements it for the desktop. Android implements it in Kotlin on Room through
  a UniFFI callback interface (`opennotes-ffi`); network, crypto and merging stay in Rust.
- Moving Android to `opennotes-store` stays possible later; it would then use the same trait
  implementation as the desktop.

## Consequences

- Room gets the same sync tables as the store (account, record state, unreadable envelopes).
- Every implementation of the trait must pass the same engine tests; the Rust tests run against
  `opennotes-store` and an in-memory implementation.
