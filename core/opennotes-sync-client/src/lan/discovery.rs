//! mDNS / DNS-SD discovery (spec/SYNC.md, "Connection"; feature `mdns`, used by the desktop):
//! announces `_opennotes._tcp` with a random instance name, the LAN protocol version and
//! today's discovery tag, and reports the addresses of instances whose tag belongs to the group
//! (today's or yesterday's). Re-announces when the UTC date changes.
//!
//! Android uses its own `NsdManager` and calls [`super::LanNode::connect`] with what it finds;
//! [`tag_matches`] is the check for that path too.

use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use mdns_sd::{ServiceDaemon, ServiceEvent, ServiceInfo};
use opennotes_core::crypto;
use opennotes_sync::keys::Keyring;
use opennotes_sync::lan::{self, LAN_PROTOCOL, SERVICE_TYPE};

use crate::{Result, SyncError};

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn net(e: impl std::fmt::Display) -> SyncError {
    SyncError::Network(format!("discovery: {e}"))
}

/// Whether an announced tag belongs to the group (today's or yesterday's, UTC).
pub fn tag_matches(keyring: &Keyring, tag: &str, now_ms: i64) -> bool {
    lan::accepted_tags(keyring, now_ms)
        .iter()
        .any(|t| t.eq_ignore_ascii_case(tag))
}

fn random_hex(bytes: usize) -> String {
    crypto::random_bytes(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Announces this device and looks for the group's other devices until dropped.
pub struct Discovery {
    daemon: ServiceDaemon,
    stop: Arc<AtomicBool>,
}

impl Discovery {
    /// `port` is the [`super::LanNode`]'s; `on_found` runs (on the discovery thread) for every
    /// address of a matching instance – usually `node.connect(addr)`.
    pub fn start(
        keyring: Keyring,
        port: u16,
        on_found: impl Fn(SocketAddr) + Send + 'static,
    ) -> Result<Discovery> {
        let daemon = ServiceDaemon::new().map_err(net)?;
        let instance = random_hex(8);
        let host = format!("opennotes-{}.local.", random_hex(4));
        let announce = |day: i64| -> Result<String> {
            let tag = lan::discovery_tag(keyring.current_key(), &lan::utc_date(day));
            let version = LAN_PROTOCOL.to_string();
            let info = ServiceInfo::new(
                SERVICE_TYPE,
                &instance,
                &host,
                "",
                port,
                &[("v", version.as_str()), ("g", tag.as_str())][..],
            )
            .map_err(net)?
            .enable_addr_auto();
            let fullname = info.get_fullname().to_owned();
            daemon.register(info).map_err(net)?;
            Ok(fullname)
        };
        let mut day = now_ms().div_euclid(86_400_000);
        let mut own = announce(day)?;
        let events = daemon.browse(SERVICE_TYPE).map_err(net)?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let thread_daemon = daemon.clone();
        std::thread::Builder::new()
            .name("lan-discovery".into())
            .spawn(move || {
                while !stopped.load(Ordering::SeqCst) {
                    let today = now_ms().div_euclid(86_400_000);
                    if today != day {
                        // A new tag for the new day.
                        let _ = thread_daemon.unregister(&own);
                        day = today;
                        let tag = lan::discovery_tag(keyring.current_key(), &lan::utc_date(day));
                        let version = LAN_PROTOCOL.to_string();
                        if let Ok(info) = ServiceInfo::new(
                            SERVICE_TYPE,
                            &instance,
                            &host,
                            "",
                            port,
                            &[("v", version.as_str()), ("g", tag.as_str())][..],
                        ) {
                            let info = info.enable_addr_auto();
                            own = info.get_fullname().to_owned();
                            let _ = thread_daemon.register(info);
                        }
                    }
                    let Ok(event) = events.recv_timeout(Duration::from_secs(1)) else {
                        continue;
                    };
                    let ServiceEvent::ServiceResolved(service) = event else {
                        continue;
                    };
                    if service.fullname == own {
                        continue;
                    }
                    let Some(tag) = service.txt_properties.get_property_val_str("g") else {
                        continue;
                    };
                    if !tag_matches(&keyring, tag, now_ms()) {
                        continue;
                    }
                    // LAN addresses first; the node skips addresses of peers it is connected to.
                    let mut addresses: Vec<_> = service.get_addresses_v4().into_iter().collect();
                    addresses.sort_by_key(|ip| ip.is_loopback());
                    for ip in addresses {
                        on_found(SocketAddr::new(IpAddr::V4(ip), service.port));
                    }
                }
            })
            .expect("thread starts");
        Ok(Discovery { daemon, stop })
    }
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.daemon.shutdown();
    }
}

/// A device with an open LAN pairing (spec/SYNC.md, "Pairing on the LAN").
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FoundPairing {
    pub name: String,
    pub pairing_id: String,
    pub addr: SocketAddr,
}

/// Announces an open pairing (TXT `p` = pairing id, `n` = device name) until dropped.
pub struct PairingAnnouncement {
    daemon: ServiceDaemon,
}

impl PairingAnnouncement {
    pub fn start(port: u16, pairing_id: &str, device_name: &str) -> Result<PairingAnnouncement> {
        let daemon = ServiceDaemon::new().map_err(net)?;
        let version = LAN_PROTOCOL.to_string();
        let info = ServiceInfo::new(
            SERVICE_TYPE,
            &random_hex(8),
            &format!("opennotes-{}.local.", random_hex(4)),
            "",
            port,
            &[
                ("v", version.as_str()),
                ("p", pairing_id),
                ("n", device_name),
            ][..],
        )
        .map_err(net)?
        .enable_addr_auto();
        daemon.register(info).map_err(net)?;
        Ok(PairingAnnouncement { daemon })
    }
}

impl Drop for PairingAnnouncement {
    fn drop(&mut self) {
        let _ = self.daemon.shutdown();
    }
}

/// Looks for open pairings on the network for `wait`.
pub fn find_pairings(wait: Duration) -> Result<Vec<FoundPairing>> {
    let daemon = ServiceDaemon::new().map_err(net)?;
    let events = daemon.browse(SERVICE_TYPE).map_err(net)?;
    let deadline = std::time::Instant::now() + wait;
    let mut found: Vec<FoundPairing> = Vec::new();
    while let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) {
        let Ok(event) = events.recv_timeout(left) else {
            break;
        };
        let ServiceEvent::ServiceResolved(service) = event else {
            continue;
        };
        let (Some(id), Some(name)) = (
            service.txt_properties.get_property_val_str("p"),
            service.txt_properties.get_property_val_str("n"),
        ) else {
            continue;
        };
        // A LAN address first: loopback only reaches a device on this very machine. Later
        // resolutions may bring more addresses.
        let mut addresses: Vec<_> = service.get_addresses_v4().into_iter().collect();
        addresses.sort_by_key(|ip| ip.is_loopback());
        let Some(ip) = addresses.into_iter().next() else {
            continue;
        };
        let addr = SocketAddr::new(IpAddr::V4(ip), service.port);
        match found.iter_mut().find(|f| f.pairing_id == id) {
            Some(known) if known.addr.ip().is_loopback() && !ip.is_loopback() => known.addr = addr,
            Some(_) => {}
            None => found.push(FoundPairing {
                name: name.to_owned(),
                pairing_id: id.to_owned(),
                addr,
            }),
        }
    }
    let _ = daemon.shutdown();
    Ok(found)
}
