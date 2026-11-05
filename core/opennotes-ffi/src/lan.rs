//! LAN sync and local groups for Kotlin/Swift clients (decision 0021, spec/SYNC.md "LAN sync and
//! local groups"). The client discovers peers with its platform's mDNS (Android: `NsdManager`)
//! and hands their addresses to [`LanSession::connect`]; everything else – handshake, roles,
//! passes, group state, pairing – runs in Rust. Blocking calls: run them off the main thread.

use std::collections::HashSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use opennotes_sync::keys::{KdfParams, public_key_bytes};
use opennotes_sync::lan as proto;
use opennotes_sync::pairing::LanInvite;
use opennotes_sync::storage::SyncStorage;
use opennotes_sync_client as client;
use opennotes_sync_client::group::GroupUpdate;
use opennotes_sync_client::lan::pairing::{self as lan_pairing, Listening};
use opennotes_sync_client::lan::{LanConfig, LanEvent, LanNode, Role};
use opennotes_sync_client::pairing::Cancel;
use zeroize::Zeroizing;

use crate::sync::{
    Adapter, ChangedRecord, PairingCode, SyncDevice, SyncError, SyncReport, SyncStore,
};

type SyncResult<T> = std::result::Result<T, SyncError>;

/// mDNS service type of LAN sync (`_opennotes._tcp`; Android's `NsdManager` wants it without
/// the `.local.` suffix).
#[uniffi::export]
pub fn lan_service_type() -> String {
    "_opennotes._tcp".into()
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn keyring(store: &Arc<dyn SyncStore>) -> SyncResult<opennotes_sync::keys::Keyring> {
    let account = Adapter(store.clone())
        .account()
        .map_err(client::SyncError::from)?
        .ok_or(SyncError::NotConfigured)?;
    Ok(account.keyring().map_err(client::SyncError::from)?)
}

/// Today's discovery tag (TXT `g`) to announce.
#[uniffi::export]
pub fn lan_discovery_tag(store: Arc<dyn SyncStore>) -> SyncResult<String> {
    let keyring = keyring(&store)?;
    Ok(proto::accepted_tags(&keyring, now_ms())[0].clone())
}

/// Whether an announced tag belongs to this device's group (today's or yesterday's).
#[uniffi::export]
pub fn lan_tag_matches(store: Arc<dyn SyncStore>, tag: String) -> bool {
    keyring(&store).is_ok_and(|k| {
        proto::accepted_tags(&k, now_ms())
            .iter()
            .any(|t| t.eq_ignore_ascii_case(&tag))
    })
}

/// How the group state changed.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum GroupChange {
    /// `new_key`: restart the session (and discovery: the tag follows the key).
    Changed {
        new_key: bool,
    },
    /// This device was removed: its sync data is gone, the notes stay.
    Removed,
    JoinedServer,
    LeftServer,
}

fn group_change(update: GroupUpdate) -> Option<GroupChange> {
    {
        match update {
            GroupUpdate::Unchanged => None,
            GroupUpdate::Changed { new_key } => Some(GroupChange::Changed { new_key }),
            GroupUpdate::Removed => Some(GroupChange::Removed),
            GroupUpdate::JoinedServer => Some(GroupChange::JoinedServer),
            GroupUpdate::LeftServer => Some(GroupChange::LeftServer),
        }
    }
}

/// Events of a [`LanSession`], called on its threads.
#[uniffi::export(with_foreign)]
pub trait LanListener: Send + Sync {
    /// A host has changes: run [`LanSession::sync_hosts`] soon.
    fn host_changed(&self);
    /// A client wrote these records here (refresh the UI; push them on).
    fn written(&self, records: Vec<ChangedRecord>);
    /// A peer connected or left.
    fn peers_changed(&self);
    fn group_changed(&self, change: GroupChange);
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LanPeer {
    /// Public key, Base64.
    pub key: String,
    pub name: String,
    /// The peer is this device's host.
    pub is_host: bool,
    pub address: Option<String>,
}

/// This device on the LAN: listens, connects to peers, answers as host, syncs with its hosts.
#[derive(uniffi::Object)]
pub struct LanSession {
    node: LanNode,
    /// Server groups: public keys of the account's devices (`None` until known).
    allowed: Arc<Mutex<Option<HashSet<[u8; 32]>>>>,
}

#[uniffi::export]
impl LanSession {
    /// Starts listening on a random port; announce [`LanSession::port`] with
    /// [`lan_discovery_tag`].
    #[uniffi::constructor]
    pub fn start(
        store: Arc<dyn SyncStore>,
        device_name: String,
        listener: Arc<dyn LanListener>,
    ) -> SyncResult<Arc<Self>> {
        let allowed: Arc<Mutex<Option<HashSet<[u8; 32]>>>> = Arc::default();
        let check = allowed.clone();
        let factory_store = store.clone();
        let node = LanNode::start(
            Box::new(move || {
                Ok(Box::new(Adapter(factory_store.clone())) as Box<dyn SyncStorage + Send>)
            }),
            LanConfig {
                device_name,
                authorize: Box::new(move |peer| {
                    check
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .as_ref()
                        .is_none_or(|keys| keys.contains(peer))
                }),
                events: Box::new(move |event| match event {
                    LanEvent::HostChanged { .. } => listener.host_changed(),
                    LanEvent::Written { records } => listener.written(
                        records
                            .into_iter()
                            .map(|(record_type, id)| ChangedRecord { record_type, id })
                            .collect(),
                    ),
                    LanEvent::PeersChanged => listener.peers_changed(),
                    LanEvent::GroupChanged(update) => {
                        if let Some(change) = group_change(update) {
                            listener.group_changed(change);
                        }
                    }
                }),
            },
        )?;
        Ok(Arc::new(LanSession { node, allowed }))
    }

    pub fn port(&self) -> u16 {
        self.node.port()
    }

    pub fn public_key(&self) -> String {
        self.node.public_key()
    }

    /// Connects to a peer discovery found (in the background).
    pub fn connect(&self, host: String, port: u16) {
        if let Ok(ip) = host.parse::<IpAddr>() {
            self.node.connect(SocketAddr::new(ip, port));
        }
    }

    pub fn peers(&self) -> Vec<LanPeer> {
        self.node
            .peers()
            .into_iter()
            .map(|p| LanPeer {
                key: p.key,
                name: p.name,
                is_host: p.role == Role::Host,
                address: p.addr.map(|a| a.to_string()),
            })
            .collect()
    }

    pub fn has_peers(&self) -> bool {
        self.node.has_peers()
    }

    /// One pass against every connected host; failures end up in `problems`.
    pub fn sync_hosts(&self, store: Arc<dyn SyncStore>) -> Vec<SyncReport> {
        let mut adapter = Adapter(store);
        self.node
            .sync_hosts(&mut adapter)
            .into_iter()
            .map(|(peer, result)| match result {
                Ok(report) => report.into(),
                Err(e) => {
                    let mut report: SyncReport = client::SyncReport::default().into();
                    report.problems.push(format!("{peer}: {e}"));
                    report
                }
            })
            .collect()
    }

    /// Something was written here: the clients pull at once.
    pub fn notify_changed(&self) {
        self.node.notify_changed();
    }

    /// The group state changed here (paired, removed, regenerated): tell the peers.
    pub fn share_group(&self) {
        self.node.share_group();
    }

    /// Downloads a file from a host that has it.
    pub fn download_file(
        &self,
        store: Arc<dyn SyncStore>,
        record_type: String,
        id: String,
    ) -> SyncResult<bool> {
        Ok(self
            .node
            .download_blob(&mut Adapter(store), &record_type, &id)?)
    }

    /// Server groups: the public keys of the account's devices (from `sync_devices`); only they
    /// may connect.
    pub fn set_allowed_keys(&self, keys: Vec<String>) {
        let keys = keys
            .iter()
            .filter_map(|k| public_key_bytes(k).ok())
            .collect();
        *self.allowed.lock().unwrap_or_else(|p| p.into_inner()) = Some(keys);
    }

    pub fn stop(&self) {
        self.node.stop();
    }
}

fn words(passphrase: &opennotes_sync::keys::Passphrase) -> Vec<String> {
    passphrase.words().into_iter().map(str::to_owned).collect()
}

/// Creates a local group with this device (no server). Returns the passphrase to show once.
#[uniffi::export]
pub fn local_group_create(
    store: Arc<dyn SyncStore>,
    device_name: String,
) -> SyncResult<Vec<String>> {
    let passphrase = client::group::create(&mut Adapter(store), &device_name, &KdfParams::DEFAULT)?;
    Ok(words(&passphrase))
}

/// The local group's devices (`id` = public key).
#[uniffi::export]
pub fn local_group_devices(store: Arc<dyn SyncStore>) -> SyncResult<Vec<SyncDevice>> {
    let adapter = Adapter(store);
    let account = adapter
        .account()
        .map_err(client::SyncError::from)?
        .ok_or(SyncError::NotConfigured)?;
    let own = account
        .device_key()
        .map_err(client::SyncError::from)?
        .public_base64();
    let Some(state) = account.group().map_err(client::SyncError::from)? else {
        return Ok(Vec::new());
    };
    Ok(state
        .devices()
        .into_iter()
        .map(|d| SyncDevice {
            current: d.peer_key == own,
            admin: d.peer_key == state.epoch.admin_device,
            id: d.peer_key.clone(),
            public_key: d.peer_key,
            name: d.name,
            created_at: 0,
            last_seen_at: 0,
        })
        .collect())
}

/// Removes a device (administrator device): new key and passphrase, returned to show once.
#[uniffi::export]
pub fn local_group_remove_device(
    store: Arc<dyn SyncStore>,
    peer_key: String,
) -> SyncResult<Vec<String>> {
    let passphrase =
        client::group::remove_device(&mut Adapter(store), &peer_key, &KdfParams::DEFAULT)?;
    Ok(words(&passphrase))
}

/// New key and passphrase (administrator device).
#[uniffi::export]
pub fn local_group_regenerate(store: Arc<dyn SyncStore>) -> SyncResult<Vec<String>> {
    let passphrase = client::group::regenerate(&mut Adapter(store), &[], &KdfParams::DEFAULT)?;
    Ok(words(&passphrase))
}

/// Becomes the administrator device with the passphrase.
#[uniffi::export]
pub fn local_group_take_over(store: Arc<dyn SyncStore>, passphrase: String) -> SyncResult<()> {
    let passphrase = Zeroizing::new(passphrase);
    Ok(client::group::take_over(&mut Adapter(store), &passphrase)?)
}

/// Leaves the local group (notes stay).
#[uniffi::export]
pub fn local_group_leave(store: Arc<dyn SyncStore>) -> SyncResult<()> {
    Ok(client::group::leave(&mut Adapter(store))?)
}

#[uniffi::export]
pub fn local_group_is_admin(store: Arc<dyn SyncStore>) -> bool {
    client::group::is_admin(&Adapter(store)).unwrap_or(false)
}

/// A local group connects a server (administrator device, decision 0021).
#[uniffi::export]
pub fn sync_connect_server(
    store: Arc<dyn SyncStore>,
    server_url: String,
    username: String,
    invite_code: Option<String>,
    passphrase: String,
    device_name: String,
) -> SyncResult<()> {
    let passphrase = Zeroizing::new(passphrase);
    Ok(client::server_link::connect(
        &mut Adapter(store),
        &client::normalize_server_url(&server_url),
        &username,
        invite_code.as_deref(),
        &passphrase,
        &device_name,
    )?)
}

/// The group stops using its server (administrator device).
#[uniffi::export]
pub fn sync_leave_server(
    store: Arc<dyn SyncStore>,
    passphrase: Option<String>,
    device_name: String,
) -> SyncResult<()> {
    let passphrase = passphrase.map(Zeroizing::new);
    Ok(client::server_link::leave(
        &mut Adapter(store),
        passphrase.as_deref().map(|p| p.as_str()),
        &device_name,
    )?)
}

/// A scanned LAN pairing QR code.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LanPairingInvite {
    pub host: String,
    pub port: u16,
    pub pairing_id: String,
    pub code: String,
}

#[uniffi::export]
pub fn parse_lan_pairing_qr(payload: String) -> Option<LanPairingInvite> {
    let invite = LanInvite::parse(&payload)?;
    let addr: SocketAddr = invite.addr.parse().ok()?;
    Some(LanPairingInvite {
        host: addr.ip().to_string(),
        port: addr.port(),
        pairing_id: invite.pairing_id,
        code: invite.code,
    })
}

fn addr(host: &str, port: u16) -> SyncResult<SocketAddr> {
    let ip: IpAddr = host.parse().map_err(|_| SyncError::Network {
        details: format!("not an address: {host}"),
    })?;
    Ok(SocketAddr::new(ip, port))
}

/// The member's side of a LAN pairing: shows a code ([`LanPairingMember::show`]) or enters the
/// new device's ([`LanPairingMember::enter`]). The session runs on its own thread:
/// [`LanPairingMember::wait_for_device`] gives the new device's name, [`LanPairingMember::answer`]
/// says yes or no, [`LanPairingMember::finish`] waits for the end.
#[derive(uniffi::Object)]
pub struct LanPairingMember {
    shown: Option<PairingCode>,
    port: u16,
    pairing_id: String,
    names: Mutex<mpsc::Receiver<SyncResult<String>>>,
    answers: Mutex<Option<mpsc::Sender<bool>>>,
    done: Mutex<Option<std::thread::JoinHandle<SyncResult<()>>>>,
    cancel: Cancel,
}

impl LanPairingMember {
    fn run(
        store: Arc<dyn SyncStore>,
        shown: Option<PairingCode>,
        port: u16,
        pairing_id: String,
        connect: impl FnOnce(&Cancel) -> SyncResult<(std::net::TcpStream, String, String)>
        + Send
        + 'static,
    ) -> Arc<Self> {
        let (name_tx, name_rx) = mpsc::channel();
        let (answer_tx, answer_rx) = mpsc::channel::<bool>();
        let cancel = Cancel::default();
        let thread_cancel = cancel.clone();
        let done = std::thread::spawn(move || {
            let result = (|| {
                let (stream, code, id) = connect(&thread_cancel)?;
                let mut adapter = Adapter(store);
                let names = name_tx.clone();
                lan_pairing::member(stream, &mut adapter, &code, &id, &thread_cancel, |name| {
                    let _ = names.send(Ok(name.to_owned()));
                    answer_rx.recv().unwrap_or(false)
                })?;
                Ok(())
            })();
            if let Err(e) = &result {
                let _ = name_tx.send(Err(clone_error(e)));
            }
            result
        });
        Arc::new(LanPairingMember {
            shown,
            port,
            pairing_id,
            names: Mutex::new(name_rx),
            answers: Mutex::new(Some(answer_tx)),
            done: Mutex::new(Some(done)),
            cancel,
        })
    }
}

fn clone_error(e: &SyncError) -> SyncError {
    match e {
        SyncError::WrongCode => SyncError::WrongCode,
        SyncError::PairingGone => SyncError::PairingGone,
        SyncError::Cancelled => SyncError::Cancelled,
        other => SyncError::Network {
            details: other.to_string(),
        },
    }
}

#[uniffi::export]
impl LanPairingMember {
    /// Shows a code for a new device; announce [`LanPairingMember::port`] with
    /// [`LanPairingMember::pairing_id`] and the device name (TXT `p`, `n`).
    #[uniffi::constructor]
    pub fn show(store: Arc<dyn SyncStore>) -> SyncResult<Arc<Self>> {
        let listening = Listening::open()?;
        let shown = PairingCode::from(&listening.shown());
        let (port, id) = (listening.port(), listening.pairing_id.clone());
        Ok(Self::run(store, Some(shown), port, id, move |cancel| {
            let stream = listening.accept(cancel)?;
            Ok((stream, listening.code.clone(), listening.pairing_id.clone()))
        }))
    }

    /// Enters the code a new device shows (its address from the QR code or from discovery).
    #[uniffi::constructor]
    pub fn enter(
        store: Arc<dyn SyncStore>,
        host: String,
        port: u16,
        pairing_id: String,
        code: String,
    ) -> SyncResult<Arc<Self>> {
        let target = addr(&host, port)?;
        let id = pairing_id.clone();
        Ok(Self::run(store, None, port, pairing_id, move |_| {
            Ok((lan_pairing::connect(target)?, code, id))
        }))
    }

    pub fn code(&self) -> Option<PairingCode> {
        self.shown.clone()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pairing_id(&self) -> String {
        self.pairing_id.clone()
    }

    /// Blocks until the new device asked to join; its name.
    pub fn wait_for_device(&self) -> SyncResult<String> {
        self.names
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .recv()
            .unwrap_or(Err(SyncError::PairingGone))
    }

    /// "Add …?" answered.
    pub fn answer(&self, approve: bool) {
        if let Some(answers) = self
            .answers
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            let _ = answers.send(approve);
        }
    }

    /// Waits until the pairing ended.
    pub fn finish(&self) -> SyncResult<()> {
        match self.done.lock().unwrap_or_else(|p| p.into_inner()).take() {
            Some(thread) => thread.join().unwrap_or(Err(SyncError::PairingGone)),
            None => Ok(()),
        }
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        self.answer(false);
    }
}

/// The new device's side when it shows the code.
#[derive(uniffi::Object)]
pub struct LanPairingNew {
    listening: Mutex<Option<Listening>>,
    shown: PairingCode,
    port: u16,
    pairing_id: String,
    cancel: Cancel,
}

#[uniffi::export]
impl LanPairingNew {
    #[uniffi::constructor]
    pub fn show() -> SyncResult<Arc<Self>> {
        let listening = Listening::open()?;
        Ok(Arc::new(LanPairingNew {
            shown: PairingCode::from(&listening.shown()),
            port: listening.port(),
            pairing_id: listening.pairing_id.clone(),
            listening: Mutex::new(Some(listening)),
            cancel: Cancel::default(),
        }))
    }

    pub fn code(&self) -> PairingCode {
        self.shown.clone()
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn pairing_id(&self) -> String {
        self.pairing_id.clone()
    }

    /// Blocks until a member connected and let this device in.
    pub fn complete(&self, store: Arc<dyn SyncStore>, device_name: String) -> SyncResult<()> {
        let listening = self
            .listening
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
            .ok_or(SyncError::PairingGone)?;
        let stream = listening.accept(&self.cancel)?;
        Ok(lan_pairing::new_device(
            stream,
            &mut Adapter(store),
            &listening.code,
            &listening.pairing_id,
            &device_name,
            &self.cancel,
        )?)
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

/// The new device enters a member's code (address from the QR code or discovery). Blocks until
/// the member answered.
#[uniffi::export]
pub fn lan_pairing_join(
    store: Arc<dyn SyncStore>,
    host: String,
    port: u16,
    pairing_id: String,
    code: String,
    device_name: String,
) -> SyncResult<()> {
    let stream = lan_pairing::connect(addr(&host, port)?)?;
    Ok(lan_pairing::new_device(
        stream,
        &mut Adapter(store),
        &code,
        &pairing_id,
        &device_name,
        &Cancel::default(),
    )?)
}
