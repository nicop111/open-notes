# 0005 – Self-hostable sync server in Rust

- Status: decided (language and goal); the sync design itself is still open (`SYNC.md`)
- Date: 2026-10-18

## Context

Self-hosting is a priority. With end-to-end encryption the server only stores ciphertext,
orders records and authenticates users, so it needs none of the note logic.

## Decision

The sync server (`server/`) is written in Rust: a single small binary with low memory use that
is easy to run on a cheap VPS or a home server. It joins the root Cargo workspace and can share
the protocol types with the core.

## Consequences

- The protocol must be specified in `spec/` (API schema and sync test vectors) before server
  code is written; client and server both run those vectors.
- No server code until the owner has decided the open questions in `SYNC.md`.
