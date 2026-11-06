//! A device's presence on the LAN (spec/SYNC.md, "Connection"): listens for peers, connects to
//! peers that discovery found, checks them against the group, exchanges `hello` and runs the
//! role the keys give: host ([`serve`] on a thread) or client ([`PeerClient`], passes run by
//! the app's sync worker through [`LanNode::sync_hosts`]).

use std::collections::HashMap;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_sync::group::GroupState;
use opennotes_sync::keys::Keyring;
use opennotes_sync::lan::{self, LAN_PROTOCOL, LanMessage, lan_error};
use opennotes_sync::storage::SyncStorage;
use zeroize::Zeroizing;

use serde_json::Value;

use super::peer::{PeerClient, serve};
use super::transport::{Connection, Incoming};
use crate::engine::{SyncReport, sync_with_peer};
use crate::group::{self, GroupUpdate};
use crate::{Result, SyncError};

/// Opens a storage connection for a thread of the node (host sessions, notifications).
pub type StoreFactory = dyn Fn() -> Result<Box<dyn SyncStorage + Send>> + Send + Sync;

/// What the node tells the app (called on the node's threads).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LanEvent {
    /// A host has (new) changes: run [`LanNode::sync_hosts`] soon.
    HostChanged { peer: String },
    /// A client wrote these records here: refresh the UI; this device's server and hosts get
    /// them with the next passes.
    Written { records: Vec<(String, String)> },
    /// A peer connected or left (for the device list on screen).
    PeersChanged,
    /// The group state changed (decision 0021): a device joined, the key or the administrator
    /// changed, a server was connected or left. Restart the node and discovery when the key
    /// changed or the device moved between server and local group.
    GroupChanged(GroupUpdate),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// The peer is this device's host (this device pulls and pushes).
    Host,
    /// The peer is this device's client.
    Client,
}

/// A connected peer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PeerInfo {
    /// Public key, Base64.
    pub key: String,
    pub name: String,
    pub role: Role,
    pub addr: Option<SocketAddr>,
}

/// How the node checks a peer: is this public key a device of the group?
pub type Authorize = dyn Fn(&[u8; 32]) -> bool + Send + Sync;

pub struct LanConfig {
    /// Shown to the other devices (`hello.name`).
    pub device_name: String,
    pub authorize: Box<Authorize>,
    pub events: Box<dyn Fn(LanEvent) + Send + Sync>,
}

struct Link {
    conn: Arc<Connection>,
    name: String,
    /// Opened by the device that is the client (preferred when both sides connect).
    by_client: bool,
    client: Option<Arc<PeerClient>>,
}

struct Inner {
    factory: Box<StoreFactory>,
    private_key: Zeroizing<[u8; 32]>,
    public_key: [u8; 32],
    config: LanConfig,
    links: Mutex<HashMap<String, Link>>,
    /// Addresses this node connected to, by the peer's key (to skip them while connected).
    dialed: Mutex<HashMap<SocketAddr, String>>,
    /// Peers this node is dialing right now (discovery reports a peer under several
    /// addresses: one connection per peer, never a second from the same side).
    dialing: Mutex<std::collections::HashSet<String>>,
    /// A storage connection for notifications.
    notify_store: Mutex<Option<Box<dyn SyncStorage + Send>>>,
    stop: AtomicBool,
    port: u16,
}

/// A running LAN node. Dropping it stops listening and closes every connection.
pub struct LanNode {
    inner: Arc<Inner>,
}

fn keyring(store: &dyn SyncStorage) -> Result<Keyring> {
    Ok(store
        .account()?
        .ok_or(SyncError::NotConfigured)?
        .keyring()?)
}

impl LanNode {
    /// Starts listening on a random port (all IPv4 interfaces). The device key comes from the
    /// stored account.
    pub fn start(factory: Box<StoreFactory>, config: LanConfig) -> Result<LanNode> {
        let store = factory()?;
        let account = store.account()?.ok_or(SyncError::NotConfigured)?;
        let device = account.device_key()?;
        let listener =
            TcpListener::bind("0.0.0.0:0").map_err(|e| SyncError::Network(e.to_string()))?;
        listener
            .set_nonblocking(true)
            .map_err(|e| SyncError::Network(e.to_string()))?;
        let port = listener
            .local_addr()
            .map_err(|e| SyncError::Network(e.to_string()))?
            .port();
        let inner = Arc::new(Inner {
            factory,
            private_key: device.secret_bytes(),
            public_key: device.public_bytes(),
            config,
            links: Mutex::new(HashMap::new()),
            dialed: Mutex::new(HashMap::new()),
            dialing: Mutex::default(),
            notify_store: Mutex::new(Some(store)),
            stop: AtomicBool::new(false),
            port,
        });
        let weak = Arc::downgrade(&inner);
        std::thread::Builder::new()
            .name("lan-listener".into())
            .spawn(move || accept_loop(&listener, &weak))
            .expect("thread starts");
        Ok(LanNode { inner })
    }

    /// The port to announce via mDNS.
    pub fn port(&self) -> u16 {
        self.inner.port
    }

    /// This device's public key, Base64.
    pub fn public_key(&self) -> String {
        BASE64.encode(self.inner.public_key)
    }

    /// Connects to a peer at `addr` in the background (discovery found it, or the user typed
    /// it). Addresses of peers that are connected already are skipped.
    pub fn connect(&self, addr: SocketAddr) {
        if let Some(key) = self.inner.dialed.lock().expect("not poisoned").get(&addr)
            && self
                .inner
                .links
                .lock()
                .expect("not poisoned")
                .contains_key(key)
        {
            return;
        }
        let weak = Arc::downgrade(&self.inner);
        std::thread::Builder::new()
            .name("lan-connect".into())
            .spawn(move || {
                if let Some(inner) = weak.upgrade()
                    && let Err(e) = dial(&inner, addr)
                {
                    log::debug!("LAN: connecting to {addr} failed: {e}");
                }
            })
            .expect("thread starts");
    }

    /// The connected peers.
    pub fn peers(&self) -> Vec<PeerInfo> {
        let links = self.inner.links.lock().expect("not poisoned");
        let mut peers: Vec<_> = links
            .iter()
            .map(|(key, link)| PeerInfo {
                key: key.clone(),
                name: link.name.clone(),
                role: if link.client.is_some() {
                    Role::Host
                } else {
                    Role::Client
                },
                addr: link.conn.peer_addr(),
            })
            .collect();
        peers.sort_by(|a, b| a.name.cmp(&b.name));
        peers
    }

    /// Runs a pass against every connected host. Afterwards this device's clients are
    /// notified if something was written here.
    pub fn sync_hosts(&self, store: &mut dyn SyncStorage) -> Vec<(String, Result<SyncReport>)> {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis() as i64)
            .unwrap_or(0);
        if matches!(group::expire_orphaned(store, now), Ok(true)) {
            (self.inner.config.events)(LanEvent::GroupChanged(GroupUpdate::Removed));
            self.stop();
            return Vec::new();
        }
        let hosts: Vec<(String, Arc<PeerClient>)> = self
            .inner
            .links
            .lock()
            .expect("not poisoned")
            .iter()
            .filter_map(|(key, link)| link.client.clone().map(|c| (key.clone(), c)))
            .collect();
        let mut out = Vec::new();
        let mut wrote = false;
        for (key, client) in hosts {
            let result = sync_with_peer(store, &mut &*client, &key);
            if let Ok(report) = &result {
                wrote |= !report.changed.is_empty();
            }
            out.push((key, result));
        }
        if wrote {
            self.notify_changed();
        }
        out
    }

    /// Downloads one file from the first host that has it (preview → "Download").
    pub fn download_blob(
        &self,
        store: &mut dyn SyncStorage,
        record_type: &str,
        id: &str,
    ) -> Result<bool> {
        let hosts: Vec<Arc<PeerClient>> = self
            .inner
            .links
            .lock()
            .expect("not poisoned")
            .values()
            .filter_map(|link| link.client.clone())
            .collect();
        for client in hosts {
            if crate::engine::download_blob_from_peer(store, &mut &*client, record_type, id)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Something was written on this device (a save, a server pass): tell the clients, so they
    /// pull at once.
    pub fn notify_changed(&self) {
        notify(&self.inner, None);
    }

    /// Whether at least one peer is connected (editors save faster then, spec/SYNC.md
    /// "Latency").
    pub fn has_peers(&self) -> bool {
        !self.inner.links.lock().expect("not poisoned").is_empty()
    }

    /// The group state changed on this device (paired a device, removed one, regenerated):
    /// send it to the connected peers.
    pub fn share_group(&self) {
        share_group(&self.inner, None);
    }

    pub fn stop(&self) {
        self.inner.stop.store(true, Ordering::SeqCst);
        for link in self.inner.links.lock().expect("not poisoned").values() {
            link.conn.close();
        }
    }
}

impl Drop for LanNode {
    fn drop(&mut self) {
        self.stop();
    }
}

fn notify(inner: &Inner, except: Option<&str>) {
    let seq = {
        let mut store = inner.notify_store.lock().expect("not poisoned");
        if store.is_none() {
            *store = (inner.factory)().ok();
        }
        match store.as_ref().map(|s| s.local_seq()) {
            Some(Ok(seq)) => seq,
            _ => {
                *store = None;
                return;
            }
        }
    };
    let clients: Vec<Arc<Connection>> = inner
        .links
        .lock()
        .expect("not poisoned")
        .iter()
        .filter(|(key, link)| link.client.is_none() && Some(key.as_str()) != except)
        .map(|(_, link)| link.conn.clone())
        .collect();
    for conn in clients {
        if conn.send(&LanMessage::Seq { seq }, None).is_err() {
            conn.close();
        }
    }
}

fn accept_loop(listener: &TcpListener, inner: &Weak<Inner>) {
    loop {
        let Some(node) = inner.upgrade() else {
            return;
        };
        if node.stop.load(Ordering::SeqCst) {
            return;
        }
        match listener.accept() {
            Ok((stream, _)) => {
                let weak = inner.clone();
                std::thread::Builder::new()
                    .name("lan-session".into())
                    .spawn(move || {
                        if let Some(inner) = weak.upgrade() {
                            let _ = stream.set_nonblocking(false);
                            if let Err(e) = answer(&inner, stream) {
                                log::debug!("LAN: incoming connection failed: {e}");
                            }
                        }
                    })
                    .expect("thread starts");
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                drop(node);
                std::thread::sleep(Duration::from_millis(200));
            }
            Err(_) => {
                drop(node);
                std::thread::sleep(Duration::from_millis(500));
            }
        }
    }
}

fn dial(inner: &Arc<Inner>, addr: SocketAddr) -> Result<()> {
    let key = keyring(&*(inner.factory)()?)?;
    let version = key.current_version();
    let psk = lan::psk(&key, version)?;
    let conn = Connection::connect(addr, &inner.private_key, version, &psk)?;
    let peer = BASE64.encode(conn.remote_key());
    inner
        .dialed
        .lock()
        .expect("not poisoned")
        .insert(addr, peer.clone());
    {
        // Already connected or connecting to this peer (another of its addresses): drop this
        // one before `hello`, so the other side never takes it.
        let links = inner.links.lock().expect("not poisoned");
        let mut dialing = inner.dialing.lock().expect("not poisoned");
        if links.contains_key(&peer) || !dialing.insert(peer.clone()) {
            conn.close();
            return Ok(());
        }
    }
    let result = established(inner, conn, true);
    inner.dialing.lock().expect("not poisoned").remove(&peer);
    result
}

fn answer(inner: &Arc<Inner>, stream: TcpStream) -> Result<()> {
    let key = keyring(&*(inner.factory)()?)?;
    let current = key.current_version();
    let conn = Connection::accept(stream, &inner.private_key, |version| {
        // The current key, or the one before (a device that hasn't seen a new key yet).
        (version == current || version + 1 == current)
            .then(|| lan::psk(&key, version).ok())
            .flatten()
    })?;
    established(inner, conn, false)
}

/// After the handshake: check the peer, exchange `hello`, take the role.
fn established(inner: &Arc<Inner>, conn: Connection, outgoing: bool) -> Result<()> {
    let remote = *conn.remote_key();
    if remote == inner.public_key {
        conn.close();
        return Err(SyncError::Network("connected to itself".into()));
    }
    let key_version = conn.key_version();
    let (own_group, server_group) = {
        let store = (inner.factory)()?;
        let account = store.account()?;
        (
            account
                .as_ref()
                .and_then(|a| a.group().ok().flatten())
                .map(|g| serde_json::to_value(g).expect("serializable")),
            account.as_ref().is_some_and(|a| !a.is_local()),
        )
    };
    // Server groups: the server's device list decides before anything is exchanged; a key the
    // account doesn't know is told so (it may be a device waiting after a 401).
    if server_group && !(inner.config.authorize)(&remote) {
        let _ = conn.send(
            &LanMessage::Error {
                id: None,
                error: lan_error::REMOVED.into(),
                message: "this device is not in the account".into(),
            },
            None,
        );
        conn.close();
        return Err(SyncError::Network("not a device of this account".into()));
    }
    // Both sides know the account key (the handshake proved it); the group state goes first,
    // so a device that was removed learns it from the signed epoch.
    conn.send(
        &LanMessage::Hello {
            protocol: LAN_PROTOCOL,
            name: inner.config.device_name.clone(),
            key_version,
            group: own_group,
        },
        None,
    )?;
    let (name, their_group) = loop {
        match conn.recv()? {
            Incoming::Message(LanMessage::Hello { name, group, .. }) => break (name, group),
            Incoming::Message(LanMessage::Error { error, message, .. }) => {
                conn.close();
                // A device waiting after the server refused it learns that the group doesn't
                // take it back either (spec/SYNC.md, "Removed or left?").
                if error == lan_error::REMOVED
                    && let Ok(mut store) = (inner.factory)()
                    && store
                        .account()?
                        .is_some_and(|a| a.orphaned_at().ok().flatten().is_some())
                {
                    crate::account::forget(&mut *store)?;
                    (inner.config.events)(LanEvent::GroupChanged(GroupUpdate::Removed));
                }
                return Err(SyncError::Server {
                    status: 0,
                    code: error,
                    message,
                });
            }
            _ => continue,
        }
    };
    let peer = BASE64.encode(remote);
    if let Some(group) = their_group {
        receive_group(inner, group, Some(&peer));
    }
    // Members: local groups by the signed group state, server groups as the app says.
    let (member, removed) = {
        let store = (inner.factory)()?;
        match store.account()? {
            Some(account) if account.is_local() => match account.group()? {
                Some(state) => (state.is_member(&peer), state.is_removed(&peer)),
                None => (false, false),
            },
            Some(_) => ((inner.config.authorize)(&remote), false),
            None => (false, false),
        }
    };
    if !member {
        if removed {
            let _ = conn.send(
                &LanMessage::Error {
                    id: None,
                    error: lan_error::REMOVED.into(),
                    message: "this device was removed from the group".into(),
                },
                None,
            );
        }
        conn.close();
        return Err(SyncError::Network("not a device of this group".into()));
    }
    // A peer of the group accepted this device (it may have been waiting after a 401).
    if let Ok(mut store) = (inner.factory)() {
        let _ = group::accepted(&mut *store);
    }
    let is_host = lan::is_host(&inner.public_key, &remote);
    // The client is the one that is not the host; prefer the connection it opened.
    let by_client = outgoing != is_host;
    let conn = Arc::new(conn);
    {
        let mut links = inner.links.lock().expect("not poisoned");
        if let Some(existing) = links.get(&peer) {
            if existing.by_client && !by_client {
                conn.close();
                return Ok(());
            }
            existing.conn.close();
        }
        let client = (!is_host).then(|| {
            let weak = Arc::downgrade(inner);
            let seq_peer = peer.clone();
            let close_peer = peer.clone();
            let close_conn = Arc::downgrade(&conn);
            let weak_close = weak.clone();
            let weak_group = weak.clone();
            let group_peer = peer.clone();
            Arc::new(PeerClient::start(
                conn.clone(),
                move |_| {
                    if let Some(inner) = weak.upgrade() {
                        (inner.config.events)(LanEvent::HostChanged {
                            peer: seq_peer.clone(),
                        });
                    }
                },
                move |group| {
                    if let Some(inner) = weak_group.upgrade() {
                        receive_group(&inner, group, Some(&group_peer));
                    }
                },
                move || {
                    if let Some(inner) = weak_close.upgrade() {
                        remove_link(&inner, &close_peer, &close_conn);
                    }
                },
            ))
        });
        links.insert(
            peer.clone(),
            Link {
                conn: conn.clone(),
                name,
                by_client,
                client,
            },
        );
    }
    (inner.config.events)(LanEvent::PeersChanged);
    if !is_host {
        (inner.config.events)(LanEvent::HostChanged { peer });
        return Ok(());
    }
    // Host: answer on this thread until the connection ends.
    let result = (|| {
        let mut store = (inner.factory)()?;
        let weak = Arc::downgrade(inner);
        let from = peer.clone();
        serve(
            &conn,
            &mut *store,
            &|records| {
                if let Some(inner) = weak.upgrade() {
                    (inner.config.events)(LanEvent::Written {
                        records: records.to_vec(),
                    });
                    notify(&inner, Some(&from));
                }
            },
            &|group| {
                if let Some(inner) = weak.upgrade() {
                    receive_group(&inner, group, Some(&from));
                }
            },
        )
    })();
    conn.close();
    remove_link(inner, &peer, &Arc::downgrade(&conn));
    result
}

/// Merges a group state from `from` (or the app) and passes it on to the other peers if it
/// changed anything.
fn receive_group(inner: &Arc<Inner>, group: Value, from: Option<&str>) {
    let Ok(state) = serde_json::from_value::<GroupState>(group) else {
        return;
    };
    let update = (inner.factory)().and_then(|mut store| group::receive(&mut *store, &state));
    match update {
        Ok(GroupUpdate::Unchanged) => {}
        Ok(update) => {
            if update != GroupUpdate::Removed {
                share_group(inner, from);
            }
            (inner.config.events)(LanEvent::GroupChanged(update));
        }
        Err(e) => log::warn!("LAN: group state not applied: {e}"),
    }
}

/// Sends this device's group state to every connected peer except `except`.
fn share_group(inner: &Inner, except: Option<&str>) {
    let Ok(store) = (inner.factory)() else {
        return;
    };
    let Ok(Some(group)) = store
        .account()
        .map(|a| a.and_then(|a| a.group().ok().flatten()))
    else {
        return;
    };
    let message = LanMessage::Group {
        group: serde_json::to_value(group).expect("serializable"),
    };
    let links: Vec<Arc<Connection>> = inner
        .links
        .lock()
        .expect("not poisoned")
        .iter()
        .filter(|(key, _)| Some(key.as_str()) != except)
        .map(|(_, link)| link.conn.clone())
        .collect();
    for conn in links {
        let _ = conn.send(&message, None);
    }
}

/// Removes the link of `peer` if it is still this connection.
fn remove_link(inner: &Inner, peer: &str, conn: &Weak<Connection>) {
    let removed = {
        let mut links = inner.links.lock().expect("not poisoned");
        let current = links
            .get(peer)
            .is_some_and(|link| conn.upgrade().is_some_and(|c| Arc::ptr_eq(&c, &link.conn)));
        if current {
            links.remove(peer);
        }
        current
    };
    if removed {
        (inner.config.events)(LanEvent::PeersChanged);
    }
}
