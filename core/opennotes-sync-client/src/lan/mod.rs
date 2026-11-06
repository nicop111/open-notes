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

/// A non-blocking listener on `port` (all IPv4 interfaces), or on a free port if it is taken:
/// a fixed port can be allowed in a firewall once (spec/SYNC.md, "Connection").
pub(crate) fn listen(port: u16) -> crate::Result<std::net::TcpListener> {
    let net = |e: std::io::Error| crate::SyncError::Network(e.to_string());
    let listener = std::net::TcpListener::bind(("0.0.0.0", port))
        .or_else(|_| std::net::TcpListener::bind("0.0.0.0:0"))
        .map_err(net)?;
    listener.set_nonblocking(true).map_err(net)?;
    Ok(listener)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_taken_port_falls_back_to_a_free_one() {
        let first = super::listen(0).unwrap();
        let taken = first.local_addr().unwrap().port();
        let second = super::listen(taken).unwrap();
        assert_ne!(second.local_addr().unwrap().port(), taken);
    }
}
