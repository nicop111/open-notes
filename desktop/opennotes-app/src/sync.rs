//! Sync for the desktop (spec/SYNC.md): a worker thread with its own store connection runs
//! account actions and sync passes from `opennotes-sync-client`; a second thread keeps the
//! notification WebSocket open, and pairing a device runs on a third one (it waits for the other
//! device and for the user's approval). The UI sends commands and receives [`SyncEvent`]s through
//! a callback (called on those threads – forward it to the UI thread).
//!
//! LAN sync (spec/SYNC.md, "LAN sync and local groups", decision 0021): while the device has an
//! account, a [`LanNode`] listens and mDNS discovery finds the group's other devices. Passes
//! against LAN hosts run on the worker before the server pass; a save notifies this device's
//! LAN clients at once.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use opennotes_store::Store;
use opennotes_sync_client::group::{self, GroupUpdate};
use opennotes_sync_client::lan::discovery::Discovery;
use opennotes_sync_client::lan::discovery::{PairingAnnouncement, find_pairings};
use opennotes_sync_client::lan::pairing::{self as lan_pairing, Listening};
use opennotes_sync_client::lan::{LanConfig, LanEvent, LanNode};
use opennotes_sync_client::opennotes_sync::keys::KdfParams;
use opennotes_sync_client::opennotes_sync::keys::public_key_bytes;
use opennotes_sync_client::opennotes_sync::pairing::LanInvite;
use opennotes_sync_client::opennotes_sync::protocol::StorageResponse;
use opennotes_sync_client::opennotes_sync::storage::SyncStorage;
use opennotes_sync_client::pairing::{Cancel, Guest, Host, Shown};
use opennotes_sync_client::{SyncError, SyncReport, account, events, sync_once};

pub use opennotes_sync_client::lan::{PeerInfo, Role as PeerRole};

pub use opennotes_sync_client::opennotes_sync::pairing::PairingInvite;
pub use opennotes_sync_client::opennotes_sync::protocol::DeviceInfo;
use zeroize::Zeroizing;

use crate::AppPaths;

/// Fallback pass when no notification arrives (proxies dropping WebSockets, missed events).
const PERIODIC: Duration = Duration::from_secs(5 * 60);
/// Commands arriving within this time are handled by one pass.
const COALESCE: Duration = Duration::from_millis(150);
/// The same while a LAN peer is connected (spec/SYNC.md, "Latency").
const COALESCE_LAN: Duration = Duration::from_millis(20);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountInfo {
    /// Empty for a local group (decision 0021).
    pub server_url: String,
    pub username: String,
}

impl AccountInfo {
    fn of(account: &opennotes_sync_client::opennotes_sync::storage::SyncAccount) -> AccountInfo {
        AccountInfo {
            server_url: account.server_url.clone(),
            username: account.username.clone(),
        }
    }

    /// A local group: devices sync over the LAN only.
    pub fn is_local(&self) -> bool {
        self.server_url.is_empty()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SyncStatus {
    /// Sync is not set up.
    Off,
    Syncing,
    /// Last pass succeeded at this time (ms since the epoch).
    UpToDate(i64),
    /// The server cannot be reached; changes stay local and go out later.
    Offline(String),
    /// The last pass ran (at this time), but the account's cloud storage is full: some changes
    /// stay on this device until there is space (spec/SYNC.md, "Storage and quotas").
    StorageFull(i64),
    /// The server refused this device (token revoked): log in again.
    LoggedOut,
    /// This device was removed from the account; its sync data is gone, the notes stay.
    Removed,
    Error(String),
}

/// What a device shows while the other one scans or types its code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingCode {
    /// `XXXX-XXXX`.
    pub code: String,
    pub qr_payload: String,
    /// Unix ms, for the countdown.
    pub expires_at: i64,
}

impl From<&Shown> for PairingCode {
    fn from(s: &Shown) -> Self {
        PairingCode {
            code: s.code.clone(),
            qr_payload: s.qr_payload.clone(),
            expires_at: s.expires_at,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PairingEvent {
    /// Show this code.
    Code(PairingCode),
    /// A new device asks to join; answer with [`SyncWorker::answer_pairing`].
    Request(String),
    /// The device was added (signed-in side) or this device joined (new side).
    Done,
    Failed(String),
}

#[derive(Debug)]
pub enum SyncEvent {
    Status(SyncStatus),
    /// A pass finished; refresh what `report.changed` lists.
    Finished(SyncReport),
    /// Logged in, registered (`Some`) or logged out (`None`).
    Account(Option<AccountInfo>),
    /// Registering or logging in failed.
    AccountFailed(String),
    /// The account's devices (answer to [`SyncWorker::list_devices`] and after changing them).
    Devices(Result<Vec<DeviceInfo>, String>),
    /// A new account: show its recovery passphrase (12 words) once.
    Registered(Vec<String>),
    Pairing(PairingEvent),
    /// Regenerating: the new passphrase to show once, or why it failed.
    Regenerated(Result<Vec<String>, String>),
    /// An account action (admin role, removing a device, logging out) failed.
    ActionFailed(String),
    /// What the account stores on the server (answer to [`SyncWorker::load_storage`]).
    Storage(Result<StorageResponse, String>),
    /// Answer to [`SyncWorker::download_file`]: `Ok(false)` = the server does not have it (yet).
    FileDownloaded {
        id: String,
        result: Result<bool, String>,
    },
    /// Answer to [`SyncWorker::download_all_files`]: how many files were downloaded.
    AllFilesDownloaded(Result<usize, String>),
    /// The devices connected over the local network changed (empty: none, or LAN sync off).
    Peers(Vec<PeerInfo>),
}

fn words(passphrase: &opennotes_sync_client::opennotes_sync::keys::Passphrase) -> Vec<String> {
    passphrase.words().into_iter().map(str::to_owned).collect()
}

enum Command {
    SyncNow,
    Register {
        server_url: String,
        username: String,
        invite: Option<String>,
    },
    Login {
        server_url: String,
        username: String,
        passphrase: Zeroizing<String>,
        claim_admin: bool,
    },
    /// A pairing thread joined this device to an account.
    Joined,
    Logout,
    ListDevices,
    Storage,
    RemoveDevice(String),
    SetAdmin(String),
    TakeOverAdmin(Zeroizing<String>),
    Regenerate,
    DownloadFile {
        record_type: String,
        id: String,
    },
    DownloadAllFiles,
    /// A LAN host has changes.
    LanSync,
    /// Report the connected LAN peers.
    ListPeers,
    /// Creates a local group with this device (no server).
    CreateLocalGroup,
    /// The group state changed (from a peer).
    GroupChanged(GroupUpdate),
    /// This device changed the group state: pass it on.
    ShareGroup,
    /// A local group connects a server (administrator device).
    ConnectServer {
        server_url: String,
        username: String,
        invite: Option<String>,
        passphrase: Zeroizing<String>,
    },
    /// The group stops using its server (administrator device).
    LeaveServer(Option<Zeroizing<String>>),
    /// Turns LAN sync on or off on this device.
    SetLan(bool),
    Stop,
}

type EventSink = Arc<dyn Fn(SyncEvent) + Send + Sync>;

/// The running pairing: stops it, and carries the user's answer to a request.
struct PairingControl {
    cancel: Cancel,
    answer: Option<mpsc::Sender<bool>>,
}

/// Handle to the sync worker; dropping it stops the worker.
pub struct SyncWorker {
    commands: mpsc::Sender<Command>,
    paths: AppPaths,
    key: Zeroizing<Vec<u8>>,
    on_event: EventSink,
    pairing: Arc<Mutex<Option<PairingControl>>>,
    device_name: String,
}

impl SyncWorker {
    pub(crate) fn start(
        paths: &AppPaths,
        key: &[u8],
        on_event: impl Fn(SyncEvent) + Send + Sync + 'static,
    ) -> crate::Result<SyncWorker> {
        let store = Store::open(&paths.data_dir, key)?;
        let (commands, receiver) = mpsc::channel();
        let on_event: EventSink = Arc::new(on_event);
        let worker = Worker {
            store,
            commands: commands.clone(),
            receiver,
            on_event: on_event.clone(),
            listener: None,
            device_name: device_name(),
            paths: paths.clone(),
            key: Zeroizing::new(key.to_vec()),
            lan: None,
            // The window sends the device preference right after starting the worker.
            lan_enabled: false,
            retry_at: None,
        };
        std::thread::Builder::new()
            .name("opennotes-sync".into())
            .spawn(move || worker.run())
            .map_err(|e| crate::AppError::Io(e.to_string()))?;
        Ok(SyncWorker {
            commands,
            paths: paths.clone(),
            key: Zeroizing::new(key.to_vec()),
            on_event,
            pairing: Arc::default(),
            device_name: device_name(),
        })
    }

    /// Runs a pass soon (e.g. after a local change).
    pub fn sync_now(&self) {
        let _ = self.commands.send(Command::SyncNow);
    }

    /// Turns sync over the local network on or off for server accounts (off by default; a
    /// device preference). Local groups always sync over the network.
    pub fn set_lan_enabled(&self, enabled: bool) {
        let _ = self.commands.send(Command::SetLan(enabled));
    }

    /// Creates an account on `server_url` (this device becomes its admin device) and syncs with
    /// it; answered with [`SyncEvent::Registered`] (the passphrase) and [`SyncEvent::Account`].
    pub fn register(&self, server_url: &str, username: &str, invite: Option<&str>) {
        let _ = self.commands.send(Command::Register {
            server_url: opennotes_sync_client::normalize_server_url(server_url),
            username: username.into(),
            invite: invite.map(str::to_owned),
        });
    }

    /// Joins an existing account with its recovery passphrase; with `claim_admin` this device
    /// also becomes the administrator device.
    pub fn login(&self, server_url: &str, username: &str, passphrase: &str, claim_admin: bool) {
        let _ = self.commands.send(Command::Login {
            server_url: opennotes_sync_client::normalize_server_url(server_url),
            username: username.into(),
            passphrase: Zeroizing::new(passphrase.into()),
            claim_admin,
        });
    }

    /// Hands the admin role to another device (admin device only).
    pub fn set_admin(&self, device_id: &str) {
        let _ = self.commands.send(Command::SetAdmin(device_id.to_owned()));
    }

    /// Makes this device the admin device with the passphrase.
    pub fn take_over_admin(&self, passphrase: &str) {
        let _ = self
            .commands
            .send(Command::TakeOverAdmin(Zeroizing::new(passphrase.into())));
    }

    /// New passphrase and account key (admin device only); answered with
    /// [`SyncEvent::Regenerated`].
    pub fn regenerate(&self) {
        let _ = self.commands.send(Command::Regenerate);
    }

    /// Creates a local group with this device (no server, decision 0021); answered with
    /// [`SyncEvent::Registered`] (the passphrase to show once) and [`SyncEvent::Account`].
    pub fn create_local_group(&self) {
        let _ = self.commands.send(Command::CreateLocalGroup);
    }

    /// New device: join a local group nearby by its code – the text of a scanned QR code or
    /// the typed 8 characters (the device showing it is found on the network).
    pub fn lan_join(&self, code_or_qr: &str) {
        let input = code_or_qr.to_owned();
        let device_name = self.device_name.clone();
        self.pair("opennotes-lan-pairing", move |store, cancel, _, _| {
            let (stream, code, id) = match LanInvite::parse(&input) {
                Some(invite) => {
                    let addr = invite.addr.parse().map_err(|_| {
                        SyncError::Network("the QR code has a wrong address".into())
                    })?;
                    (lan_pairing::connect(addr)?, invite.code, invite.pairing_id)
                }
                None => {
                    let found = only_pairing()?;
                    (
                        lan_pairing::connect(found.addr)?,
                        input.clone(),
                        found.pairing_id,
                    )
                }
            };
            lan_pairing::new_device(stream, store, &code, &id, &device_name, cancel)?;
            Ok(true)
        });
    }

    /// Local group, administrator device: connects a server with the group's passphrase
    /// (decision 0021); answered with [`SyncEvent::Account`] or [`SyncEvent::AccountFailed`].
    pub fn connect_server(
        &self,
        server_url: &str,
        username: &str,
        invite: Option<&str>,
        passphrase: &str,
    ) {
        let _ = self.commands.send(Command::ConnectServer {
            server_url: opennotes_sync_client::normalize_server_url(server_url),
            username: username.into(),
            invite: invite.map(str::to_owned),
            passphrase: Zeroizing::new(passphrase.into()),
        });
    }

    /// Server group, administrator device: the group stops using the server; the passphrase is
    /// needed if this device doesn't hold the administrator key. Answered with
    /// [`SyncEvent::Account`] or [`SyncEvent::ActionFailed`].
    pub fn leave_server(&self, passphrase: Option<&str>) {
        let _ = self.commands.send(Command::LeaveServer(
            passphrase.map(|p| Zeroizing::new(p.to_owned())),
        ));
    }

    /// New device: show a code for a member of a local group to enter.
    pub fn lan_show_code(&self) {
        let device_name = self.device_name.clone();
        self.pair(
            "opennotes-lan-pairing",
            move |store, cancel, _, on_event| {
                let listening = Listening::open()?;
                let _announce = PairingAnnouncement::start(
                    listening.port(),
                    &listening.pairing_id,
                    &device_name,
                )
                .map_err(|e| log::warn!("pairing announcement: {e}"))
                .ok();
                on_event(SyncEvent::Pairing(PairingEvent::Code(
                    (&listening.shown()).into(),
                )));
                let stream = listening.accept(cancel)?;
                lan_pairing::new_device(
                    stream,
                    store,
                    &listening.code,
                    &listening.pairing_id,
                    &device_name,
                    cancel,
                )?;
                Ok(true)
            },
        );
    }

    /// Signed-in: show a code for a new device.
    pub fn pair_offer(&self) {
        self.pair_host(None);
    }

    /// Signed-in: the code a new device shows.
    pub fn pair_accept(&self, code: &str) {
        self.pair_host(Some(code.to_owned()));
    }

    /// New device: type or scan the code a signed-in device shows.
    pub fn pair_join(&self, server_url: &str, username: &str, code: &str) {
        self.pair_guest(server_url, username, Some(code.to_owned()));
    }

    /// New device: show a code for a signed-in device to type.
    pub fn pair_show_code(&self, server_url: &str, username: &str) {
        self.pair_guest(server_url, username, None);
    }

    /// The user's answer to [`PairingEvent::Request`].
    pub fn answer_pairing(&self, approve: bool) {
        let mut pairing = self.pairing.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(answer) = pairing.as_mut().and_then(|p| p.answer.take()) {
            let _ = answer.send(approve);
        }
    }

    /// Stops a running pairing.
    pub fn cancel_pairing(&self) {
        let mut pairing = self.pairing.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(control) = pairing.take() {
            control.cancel.cancel();
            if let Some(answer) = control.answer {
                let _ = answer.send(false);
            }
        }
    }

    /// Starts a pairing thread with its own store connection.
    fn pair(
        &self,
        name: &str,
        run: impl FnOnce(
            &mut Store,
            &Cancel,
            mpsc::Receiver<bool>,
            &EventSink,
        ) -> opennotes_sync_client::Result<bool>
        + Send
        + 'static,
    ) {
        self.cancel_pairing();
        let cancel = Cancel::default();
        let (answer, answers) = mpsc::channel();
        *self.pairing.lock().unwrap_or_else(|p| p.into_inner()) = Some(PairingControl {
            cancel: cancel.clone(),
            answer: Some(answer),
        });
        let (paths, key, on_event) = (self.paths.clone(), self.key.clone(), self.on_event.clone());
        let (commands, pairing) = (self.commands.clone(), self.pairing.clone());
        let spawned = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                let result = Store::open(&paths.data_dir, &key)
                    .map_err(|e| SyncError::Core(opennotes_core::Error::Io(e.to_string())))
                    .and_then(|mut store| run(&mut store, &cancel, answers, &on_event));
                pairing.lock().unwrap_or_else(|p| p.into_inner()).take();
                match result {
                    Ok(joined) => {
                        on_event(SyncEvent::Pairing(PairingEvent::Done));
                        if !joined {
                            // A local group's new member: tell the connected peers.
                            let _ = commands.send(Command::ShareGroup);
                        }
                        let _ = commands.send(if joined {
                            Command::Joined
                        } else {
                            Command::ListDevices
                        });
                    }
                    Err(SyncError::Cancelled) => {}
                    Err(e) => on_event(SyncEvent::Pairing(PairingEvent::Failed(e.to_string()))),
                }
            });
        if let Err(e) = spawned {
            (self.on_event)(SyncEvent::Pairing(PairingEvent::Failed(e.to_string())));
        }
    }

    fn pair_host(&self, code: Option<String>) {
        let device_name = self.device_name.clone();
        self.pair(
            "opennotes-pairing",
            move |store, cancel, answers, on_event| {
                if matches!(store.sync_account(), Ok(Some(a)) if a.is_local()) {
                    // A local group: over a direct connection (spec/SYNC.md, "Pairing on the LAN").
                    let confirm = |name: &str| {
                        on_event(SyncEvent::Pairing(PairingEvent::Request(name.to_owned())));
                        answers.recv().unwrap_or(false)
                    };
                    match &code {
                        None => {
                            let listening = Listening::open()?;
                            let _announce = PairingAnnouncement::start(
                                listening.port(),
                                &listening.pairing_id,
                                &device_name,
                            )
                            .map_err(|e| log::warn!("pairing announcement: {e}"))
                            .ok();
                            on_event(SyncEvent::Pairing(PairingEvent::Code(
                                (&listening.shown()).into(),
                            )));
                            let stream = listening.accept(cancel)?;
                            lan_pairing::member(
                                stream,
                                store,
                                &listening.code,
                                &listening.pairing_id,
                                cancel,
                                confirm,
                            )?;
                        }
                        Some(code) => {
                            let (stream, code, id) = match LanInvite::parse(code) {
                                Some(invite) => {
                                    let addr = invite.addr.parse().map_err(|_| {
                                        SyncError::Network("the QR code has a wrong address".into())
                                    })?;
                                    (lan_pairing::connect(addr)?, invite.code, invite.pairing_id)
                                }
                                None => {
                                    let found = only_pairing()?;
                                    (
                                        lan_pairing::connect(found.addr)?,
                                        code.clone(),
                                        found.pairing_id,
                                    )
                                }
                            };
                            lan_pairing::member(stream, store, &code, &id, cancel, confirm)?;
                        }
                    }
                    return Ok(false);
                }
                let mut host = match &code {
                    Some(code) => Host::accept(store, code)?,
                    None => Host::offer(store)?,
                };
                if let Some(shown) = host.shown() {
                    on_event(SyncEvent::Pairing(PairingEvent::Code(shown.into())));
                }
                let device = host.wait_for_device(cancel)?;
                on_event(SyncEvent::Pairing(PairingEvent::Request(device.name)));
                if answers.recv().unwrap_or(false) {
                    host.approve(store)?;
                    Ok(false)
                } else {
                    host.cancel();
                    Err(SyncError::Cancelled)
                }
            },
        );
    }

    fn pair_guest(&self, server_url: &str, username: &str, code: Option<String>) {
        let server_url = opennotes_sync_client::normalize_server_url(server_url);
        let (username, device_name) = (username.to_owned(), self.device_name.clone());
        self.pair("opennotes-pairing", move |store, cancel, _, on_event| {
            let guest = match &code {
                Some(code) => Guest::join(&server_url, &username, code)?,
                None => Guest::offer(&server_url, &username)?,
            };
            if let Some(shown) = guest.shown() {
                on_event(SyncEvent::Pairing(PairingEvent::Code(shown.into())));
            }
            guest.complete(store, &device_name, cancel)?;
            Ok(true)
        });
    }

    /// Loads the account's devices; answered with [`SyncEvent::Devices`].
    pub fn list_devices(&self) {
        let _ = self.commands.send(Command::ListDevices);
    }

    /// Loads the account's storage usage and limit; answered with [`SyncEvent::Storage`].
    pub fn load_storage(&self) {
        let _ = self.commands.send(Command::Storage);
    }

    /// Removes another device (admin device only), then answers with [`SyncEvent::Devices`].
    pub fn remove_device(&self, device_id: &str) {
        let _ = self
            .commands
            .send(Command::RemoveDevice(device_id.to_owned()));
    }

    /// Stops syncing on this device (local notes stay).
    pub fn logout(&self) {
        let _ = self.commands.send(Command::Logout);
    }

    /// Downloads a file that is not on this device (decision 0018: only images come with a
    /// pass); `record_type` is `attachment` or `clip`. Answered with
    /// [`SyncEvent::FileDownloaded`].
    pub fn download_file(&self, record_type: &str, id: &str) {
        let _ = self.commands.send(Command::DownloadFile {
            record_type: record_type.to_owned(),
            id: id.to_owned(),
        });
    }

    /// Downloads every missing file (before a backup, so it is complete). Answered with
    /// [`SyncEvent::AllFilesDownloaded`].
    pub fn download_all_files(&self) {
        let _ = self.commands.send(Command::DownloadAllFiles);
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
        self.cancel_pairing();
        let _ = self.commands.send(Command::Stop);
    }
}

/// A local group's devices in the form of the server's list (`id` = public key).
fn local_devices(store: &Store) -> Result<Vec<DeviceInfo>, String> {
    let account = store
        .sync_account()
        .map_err(|e| e.to_string())?
        .ok_or("sync is not set up")?;
    let own = account
        .device_key()
        .map_err(|e| e.to_string())?
        .public_base64();
    let state = account
        .group()
        .map_err(|e| e.to_string())?
        .ok_or("no group state")?;
    Ok(state
        .devices()
        .into_iter()
        .map(|d| DeviceInfo {
            current: d.peer_key == own,
            admin: d.peer_key == state.epoch.admin_device,
            id: d.peer_key.clone(),
            name: d.name,
            created_at: 0,
            last_seen_at: 0,
            public_key: d.peer_key,
        })
        .collect())
}

/// The one device nearby that shows a pairing code (typed codes carry no address).
fn only_pairing()
-> opennotes_sync_client::Result<opennotes_sync_client::lan::discovery::FoundPairing> {
    let mut found = find_pairings(Duration::from_secs(3))?;
    match found.len() {
        0 => Err(SyncError::Lan(
            "no device nearby shows a code – are both on the same network?".into(),
        )),
        1 => Ok(found.remove(0)),
        _ => Err(SyncError::Lan(
            "several devices nearby show a code – scan the QR code instead".into(),
        )),
    }
}

fn device_name() -> String {
    let host = std::fs::read_to_string("/etc/hostname")
        .ok()
        .map(|h| h.trim().to_owned())
        .filter(|h| !h.is_empty())
        .or_else(|| std::env::var("HOSTNAME").ok())
        .or_else(|| std::env::var("COMPUTERNAME").ok());
    match host {
        Some(host) => format!("Open Notes on {host}"),
        None => "Open Notes desktop".into(),
    }
}

struct Worker {
    store: Store,
    commands: mpsc::Sender<Command>,
    receiver: mpsc::Receiver<Command>,
    on_event: EventSink,
    listener: Option<(Arc<AtomicBool>, JoinHandle<()>)>,
    device_name: String,
    paths: AppPaths,
    key: Zeroizing<Vec<u8>>,
    lan: Option<Lan>,
    lan_enabled: bool,
    /// Changes from nearby devices wait before going to the server: a pass at this time.
    retry_at: Option<std::time::Instant>,
}

/// The running LAN node and discovery.
struct Lan {
    node: Arc<LanNode>,
    _discovery: Option<Discovery>,
    /// Public keys of the account's devices (from the server); `None` until known.
    devices: Arc<Mutex<Option<HashSet<[u8; 32]>>>>,
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl Worker {
    fn run(mut self) {
        match self.store.sync_account() {
            Ok(Some(account)) => {
                (self.on_event)(SyncEvent::Account(Some(AccountInfo::of(&account))));
                self.start_listener();
                self.start_lan();
                self.sync();
            }
            _ => (self.on_event)(SyncEvent::Status(SyncStatus::Off)),
        }
        loop {
            let timeout = self.retry_at.map_or(PERIODIC, |at| {
                at.saturating_duration_since(std::time::Instant::now())
                    .min(PERIODIC)
            });
            let command = match self.receiver.recv_timeout(timeout) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    // The pass sets a new retry time if changes still wait.
                    self.retry_at = None;
                    Command::SyncNow
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match command {
                Command::SyncNow => {
                    // Something changed here: LAN clients pull at once.
                    if let Some(lan) = &self.lan {
                        lan.node.notify_changed();
                    }
                    // Coalesce a burst of requests into one pass; keep other commands.
                    let lan_peers = self.lan.as_ref().is_some_and(|l| l.node.has_peers());
                    std::thread::sleep(if lan_peers { COALESCE_LAN } else { COALESCE });
                    let mut later = Vec::new();
                    while let Ok(next) = self.receiver.try_recv() {
                        if !matches!(next, Command::SyncNow) {
                            later.push(next);
                        }
                    }
                    self.sync();
                    for command in later {
                        let _ = self.commands.send(command);
                    }
                }
                Command::Register {
                    server_url,
                    username,
                    invite,
                } => {
                    let result = account::register(
                        &mut self.store,
                        &server_url,
                        &username,
                        invite.as_deref(),
                        &self.device_name,
                    );
                    let result = result.map(|(_, passphrase)| {
                        (self.on_event)(SyncEvent::Registered(words(&passphrase)));
                    });
                    self.joined(result);
                }
                Command::Login {
                    server_url,
                    username,
                    passphrase,
                    claim_admin,
                } => {
                    let result = account::login(
                        &mut self.store,
                        &server_url,
                        &username,
                        &passphrase,
                        &self.device_name,
                        claim_admin,
                    );
                    self.joined(result.map(|_| ()));
                }
                Command::Joined => self.joined(Ok(())),
                Command::Logout => match if self.is_local() {
                    group::leave(&mut self.store)
                } else {
                    account::logout(&mut self.store)
                } {
                    Err(e @ SyncError::AdminDevice(_)) => {
                        (self.on_event)(SyncEvent::ActionFailed(e.to_string()))
                    }
                    result => {
                        self.stop_listener();
                        self.stop_lan();
                        if let Err(e) = result {
                            (self.on_event)(SyncEvent::Status(SyncStatus::Error(e.to_string())));
                        }
                        (self.on_event)(SyncEvent::Account(None));
                        (self.on_event)(SyncEvent::Status(SyncStatus::Off));
                    }
                },
                Command::ListDevices => self.send_devices(),
                Command::ListPeers => {
                    let peers = self
                        .lan
                        .as_ref()
                        .map(|l| l.node.peers())
                        .unwrap_or_default();
                    (self.on_event)(SyncEvent::Peers(peers));
                }
                Command::Storage => {
                    let usage = if self.is_local() {
                        Err("A local group stores nothing on a server.".to_owned())
                    } else {
                        account::storage_usage(&self.store).map_err(|e| e.to_string())
                    };
                    (self.on_event)(SyncEvent::Storage(usage));
                }
                Command::RemoveDevice(id) if self.is_local() => {
                    // A new key and passphrase without the device (decision 0021).
                    self.local_regenerate(&[id]);
                }
                Command::RemoveDevice(id) => {
                    self.then_devices(account::remove_device(&self.store, &id));
                }
                Command::SetAdmin(_) if self.is_local() => {
                    (self.on_event)(SyncEvent::ActionFailed(
                        "In a local group, the other device takes the role over with the passphrase.".into(),
                    ));
                }
                Command::SetAdmin(id) => {
                    self.then_devices(account::set_admin_device(&self.store, &id));
                }
                Command::TakeOverAdmin(passphrase) if self.is_local() => {
                    let result = group::take_over(&mut self.store, &passphrase);
                    self.share_group();
                    self.then_devices(result);
                }
                Command::TakeOverAdmin(passphrase) => {
                    self.then_devices(account::take_over_admin(&self.store, &passphrase));
                }
                Command::Regenerate if self.is_local() => self.local_regenerate(&[]),
                Command::CreateLocalGroup => {
                    let result =
                        group::create(&mut self.store, &self.device_name, &KdfParams::DEFAULT);
                    let result = result.map(|passphrase| {
                        (self.on_event)(SyncEvent::Registered(words(&passphrase)));
                    });
                    self.joined(result);
                }
                Command::ShareGroup => self.share_group(),
                Command::ConnectServer {
                    server_url,
                    username,
                    invite,
                    passphrase,
                } => {
                    let result = opennotes_sync_client::server_link::connect(
                        &mut self.store,
                        &server_url,
                        &username,
                        invite.as_deref(),
                        &passphrase,
                        &self.device_name,
                    );
                    if result.is_ok() {
                        // The members learn of the server from the new epoch.
                        self.share_group();
                    }
                    self.joined(result);
                }
                Command::LeaveServer(passphrase) => {
                    let result = opennotes_sync_client::server_link::leave(
                        &mut self.store,
                        passphrase.as_deref().map(|p| p.as_str()),
                        &self.device_name,
                    );
                    match result {
                        Ok(()) => self.joined(Ok(())),
                        Err(e) => (self.on_event)(SyncEvent::ActionFailed(e.to_string())),
                    }
                }
                Command::GroupChanged(update) => self.group_changed(update),
                Command::Regenerate => {
                    // Everything this device knows first, so the rotation starts from the newest key.
                    self.sync();
                    let result = account::regenerate(&mut self.store, &[]);
                    (self.on_event)(SyncEvent::Regenerated(
                        result.as_ref().map(words).map_err(|e| e.to_string()),
                    ));
                    if result.is_ok() {
                        self.sync();
                        self.send_devices();
                    }
                }
                Command::DownloadFile { record_type, id } => {
                    let result =
                        opennotes_sync_client::download_blob(&mut self.store, &record_type, &id)
                            .map_err(|e| e.to_string());
                    (self.on_event)(SyncEvent::FileDownloaded { id, result });
                }
                Command::DownloadAllFiles => {
                    let result = match self.store.sync_account() {
                        Ok(Some(_)) => opennotes_sync_client::download_all_blobs(&mut self.store)
                            .map_err(|e| e.to_string()),
                        _ => Ok(0),
                    };
                    (self.on_event)(SyncEvent::AllFilesDownloaded(result));
                }
                Command::LanSync => {
                    let mut later = Vec::new();
                    while let Ok(next) = self.receiver.try_recv() {
                        if !matches!(next, Command::LanSync) {
                            later.push(next);
                        }
                    }
                    self.lan_sync();
                    for command in later {
                        let _ = self.commands.send(command);
                    }
                }
                Command::SetLan(enabled) => {
                    self.lan_enabled = enabled;
                    self.stop_lan();
                    self.start_lan();
                }
                Command::Stop => break,
            }
        }
        self.stop_listener();
        self.stop_lan();
    }

    fn is_local(&self) -> bool {
        matches!(self.store.sync_account(), Ok(Some(a)) if a.is_local())
    }

    fn share_group(&self) {
        if let Some(lan) = &self.lan {
            lan.node.share_group();
        }
    }

    /// Local group: new key and passphrase, without `remove` (administrator device).
    fn local_regenerate(&mut self, remove: &[String]) {
        let result = group::regenerate(&mut self.store, remove, &KdfParams::DEFAULT);
        (self.on_event)(SyncEvent::Regenerated(
            result.as_ref().map(words).map_err(|e| e.to_string()),
        ));
        if result.is_ok() {
            // Peers get the new epoch on the old connections; new ones use the new key.
            self.share_group();
            self.stop_lan();
            self.start_lan();
        }
        self.send_devices();
    }

    /// Acts on a group state from a peer.
    fn group_changed(&mut self, update: GroupUpdate) {
        match update {
            GroupUpdate::Unchanged => {}
            GroupUpdate::Removed => {
                self.stop_listener();
                self.stop_lan();
                (self.on_event)(SyncEvent::Status(SyncStatus::Removed));
                (self.on_event)(SyncEvent::Account(None));
            }
            GroupUpdate::JoinedServer | GroupUpdate::LeftServer => self.joined(Ok(())),
            GroupUpdate::Changed { new_key } => {
                if new_key {
                    self.stop_lan();
                    self.start_lan();
                }
                self.send_devices();
            }
        }
    }

    /// Answers an account action with the devices, or with why it failed.
    fn then_devices(&self, result: opennotes_sync_client::Result<()>) {
        if let Err(e) = result {
            (self.on_event)(SyncEvent::ActionFailed(e.to_string()));
        }
        self.send_devices();
    }

    fn joined(&mut self, result: opennotes_sync_client::Result<()>) {
        match result {
            Ok(()) => {
                if let Ok(Some(account)) = self.store.sync_account() {
                    (self.on_event)(SyncEvent::Account(Some(AccountInfo::of(&account))));
                }
                self.stop_listener();
                self.start_listener();
                self.stop_lan();
                self.start_lan();
                self.sync();
            }
            Err(e) => (self.on_event)(SyncEvent::AccountFailed(e.to_string())),
        }
    }

    fn send_devices(&self) {
        let devices = if self.is_local() {
            local_devices(&self.store)
        } else {
            account::devices(&self.store).map_err(|e| e.to_string())
        };
        if let (Ok(list), Some(lan)) = (&devices, &self.lan) {
            *lan.devices.lock().unwrap_or_else(|p| p.into_inner()) = Some(
                list.iter()
                    .filter_map(|d| public_key_bytes(&d.public_key).ok())
                    .collect(),
            );
        }
        (self.on_event)(SyncEvent::Devices(devices));
    }

    /// Starts the LAN node and discovery (if the device has an account and either LAN sync is on
    /// or the account is a local group, which has no other way to sync).
    fn start_lan(&mut self) {
        if self.lan.is_some() || (!self.lan_enabled && !self.is_local()) {
            return;
        }
        let Ok(Some(account)) = self.store.sync_account() else {
            return;
        };
        let Ok(keyring) = account.keyring() else {
            return;
        };
        let devices: Arc<Mutex<Option<HashSet<[u8; 32]>>>> = Arc::default();
        let allowed = devices.clone();
        let (dir, key) = (self.paths.data_dir.clone(), self.key.clone());
        let commands = Mutex::new(self.commands.clone());
        let on_event = self.on_event.clone();
        let started = LanNode::start(
            Box::new(move || {
                Store::open(&dir, &key)
                    .map(|s| Box::new(s) as Box<dyn SyncStorage + Send>)
                    .map_err(|e| SyncError::Core(opennotes_core::Error::Io(e.to_string())))
            }),
            LanConfig {
                device_name: self.device_name.clone(),
                // Server accounts: the server's device list (a removed device still knows the
                // key until it is regenerated). Until the list is known, the key alone decides.
                authorize: Box::new(move |peer| {
                    allowed
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .as_ref()
                        .is_none_or(|keys| keys.contains(peer))
                }),
                events: Box::new(move |event| {
                    let commands = commands.lock().unwrap_or_else(|p| p.into_inner());
                    match event {
                        LanEvent::HostChanged { .. } => {
                            let _ = commands.send(Command::LanSync);
                        }
                        LanEvent::Written { records } => {
                            on_event(SyncEvent::Finished(SyncReport {
                                changed: records,
                                ..SyncReport::default()
                            }));
                            // On to the server (and this device's own hosts).
                            let _ = commands.send(Command::SyncNow);
                        }
                        LanEvent::PeersChanged => {
                            let _ = commands.send(Command::ListPeers);
                        }
                        LanEvent::GroupChanged(update) => {
                            let _ = commands.send(Command::GroupChanged(update));
                        }
                    }
                }),
            },
        );
        let node = match started {
            Ok(node) => Arc::new(node),
            Err(e) => {
                log::warn!("LAN sync could not start: {e}");
                return;
            }
        };
        let weak: Weak<LanNode> = Arc::downgrade(&node);
        let discovery = Discovery::start(keyring, node.port(), move |addr| {
            if let Some(node) = weak.upgrade() {
                node.connect(addr);
            }
        })
        .map_err(|e| log::warn!("LAN discovery could not start: {e}"))
        .ok();
        self.lan = Some(Lan {
            node,
            _discovery: discovery,
            devices,
        });
        if !account.server_url.is_empty() {
            // Fills the list of allowed devices.
            let _ = self.commands.send(Command::ListDevices);
        }
    }

    fn stop_lan(&mut self) {
        if let Some(lan) = self.lan.take() {
            lan.node.stop();
            (self.on_event)(SyncEvent::Peers(Vec::new()));
        }
    }

    /// Runs passes against the LAN hosts.
    fn lan_sync(&mut self) {
        let Some(lan) = &self.lan else {
            return;
        };
        let node = lan.node.clone();
        for (peer, result) in node.sync_hosts(&mut self.store) {
            match result {
                Ok(report) => {
                    for problem in &report.problems {
                        log::warn!("LAN sync with {peer}: {problem}");
                    }
                    if !report.changed.is_empty() {
                        (self.on_event)(SyncEvent::Finished(report));
                    }
                }
                Err(e) => log::warn!("LAN sync with {peer}: {e}"),
            }
        }
    }

    fn sync(&mut self) {
        if !matches!(self.store.sync_account(), Ok(Some(_))) {
            return;
        }
        // The LAN first: it is the fast path (spec/SYNC.md, "Latency").
        self.lan_sync();
        if self.is_local() {
            (self.on_event)(SyncEvent::Status(SyncStatus::UpToDate(now_ms())));
            return;
        }
        (self.on_event)(SyncEvent::Status(SyncStatus::Syncing));
        let status = match sync_once(&mut self.store) {
            Ok(report) => {
                // Changes from nearby devices that wait for their own device's upload.
                self.retry_at = report.retry_in_ms.map(|ms| {
                    std::time::Instant::now()
                        + std::time::Duration::from_millis(ms.max(0) as u64 + 50)
                });
                for problem in &report.problems {
                    log::warn!("sync: {problem}");
                }
                if !report.changed.is_empty()
                    && let Some(lan) = &self.lan
                {
                    // Changes from the server: LAN clients pull them from here at once.
                    lan.node.notify_changed();
                }
                let full = report.storage_full;
                if report.left_server {
                    // The group stopped using the server: a local group now.
                    (self.on_event)(SyncEvent::Finished(report));
                    self.joined(Ok(()));
                    return;
                }
                (self.on_event)(SyncEvent::Finished(report));
                if full {
                    SyncStatus::StorageFull(now_ms())
                } else {
                    SyncStatus::UpToDate(now_ms())
                }
            }
            Err(SyncError::Unauthorized) => {
                self.stop_listener();
                SyncStatus::LoggedOut
            }
            Err(SyncError::Removed) => {
                self.stop_listener();
                self.stop_lan();
                (self.on_event)(SyncEvent::Status(SyncStatus::Removed));
                (self.on_event)(SyncEvent::Account(None));
                SyncStatus::Removed
            }
            Err(SyncError::Network(e)) => SyncStatus::Offline(e),
            Err(e) => SyncStatus::Error(e.to_string()),
        };
        (self.on_event)(SyncEvent::Status(status));
    }

    fn start_listener(&mut self) {
        let Ok(Some(account)) = self.store.sync_account() else {
            return;
        };
        let stop = Arc::new(AtomicBool::new(false));
        let commands = self.commands.clone();
        let flag = stop.clone();
        let handle = std::thread::Builder::new()
            .name("opennotes-sync-events".into())
            .spawn(move || {
                let mut last_seq = account.last_seq;
                events::listen(
                    &account.server_url,
                    &account.token,
                    &flag,
                    |event| match event {
                        events::Event::Connected | events::Event::Unauthorized => {
                            let _ = commands.send(Command::SyncNow);
                        }
                        events::Event::Seq(seq) if seq > last_seq => {
                            last_seq = seq;
                            let _ = commands.send(Command::SyncNow);
                        }
                        // Another device changed devices or roles: refresh the list (a pass
                        // also notices if this device was removed).
                        events::Event::Account => {
                            let _ = commands.send(Command::ListDevices);
                            let _ = commands.send(Command::SyncNow);
                        }
                        _ => {}
                    },
                );
            });
        if let Ok(handle) = handle {
            self.listener = Some((stop, handle));
        }
    }

    fn stop_listener(&mut self) {
        if let Some((stop, handle)) = self.listener.take() {
            stop.store(true, Ordering::Relaxed);
            // The listener notices within half a second; don't wait for it.
            drop(handle);
        }
    }
}
