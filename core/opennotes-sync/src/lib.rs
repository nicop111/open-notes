//! The sync protocol of Open Notes (spec/SYNC.md, decision 0008), shared by the server
//! (`opennotes-server`) and every client. Pure logic without I/O, so it also builds for Wasm.
//!
//! - [`protocol`] – request/response types of the HTTP and WebSocket API.
//! - [`group`] – local groups: the signed epoch, additions, the administrator key.
//! - [`keys`] – recovery passphrase, keyring, device keys and key boxes (protocol 2).
//! - [`pairing`] – one-time codes, SPAKE2 and the sealed pairing messages.
//! - [`envelope`] – sealing/opening record envelopes and attachment blobs with the account key.
//! - [`lan`] – LAN sync: PSK, discovery tag, preamble, host/client roles, peer messages.
//! - [`merge`] – three-way merge of note documents (by block id) and of records (by field).
//! - [`names`] – validation of record types/ids and usernames.
//! - [`records`] – normalizing record JSON from other devices.
//! - [`storage`] – the `SyncStorage` trait clients implement for the engine (decision 0009).
//!
//! Conformance is checked against spec/test-vectors/sync (tests/vectors.rs).

pub mod envelope;
pub mod group;
pub mod keys;
pub mod lan;
pub mod merge;
pub mod names;
pub mod pairing;
pub mod protocol;
pub mod records;
pub mod storage;

pub use opennotes_core::{Error, Result};

/// Protocol version announced in `/v1/info`.
pub const PROTOCOL_VERSION: u32 = 2;
