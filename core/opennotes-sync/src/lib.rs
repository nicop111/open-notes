//! The sync protocol of Open Notes (spec/SYNC.md, decision 0008), shared by the server
//! (`opennotes-server`) and every client. Pure logic without I/O, so it also builds for Wasm.
//!
//! - [`protocol`] – request/response types of the HTTP and WebSocket API.
//! - [`keys`] – Argon2id + HKDF: wrapping key, auth key and the wrapped account key.
//! - [`envelope`] – sealing/opening record envelopes and attachment blobs with the account key.
//! - [`merge`] – three-way merge of note documents (by block id) and of records (by field).
//! - [`names`] – validation of record types/ids and usernames.
//!
//! Conformance is checked against spec/test-vectors/sync (tests/vectors.rs).

pub mod envelope;
pub mod keys;
pub mod merge;
pub mod names;
pub mod protocol;

pub use opennotes_core::{Error, Result};

/// Protocol version announced in `/v1/info`.
pub const PROTOCOL_VERSION: u32 = 1;
