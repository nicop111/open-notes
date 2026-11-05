//! LAN sync (spec/SYNC.md, "LAN sync and local groups", decision 0021): devices of a group sync
//! directly on the local network. In every pair the device with the higher public key is the
//! host and answers the same requests as the server ([`host`]); the other runs the normal
//! engine against it ([`crate::sync_with_peer`]).

#[cfg(feature = "mdns")]
pub mod discovery;
pub mod host;
pub mod node;
pub mod pairing;
pub mod peer;
pub mod transport;

pub use node::{LanConfig, LanEvent, LanNode, PeerInfo, Role, StoreFactory};
