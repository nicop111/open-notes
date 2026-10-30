//! Sync for the desktop (spec/SYNC.md): a worker thread with its own store connection runs
//! account actions and sync passes from `opennotes-sync-client`; a second thread keeps the
//! notification WebSocket open, and pairing a device runs on a third one (it waits for the other
//! device and for the user's approval). The UI sends commands and receives [`SyncEvent`]s through
//! a callback (called on those threads – forward it to the UI thread).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use opennotes_store::Store;
use opennotes_sync_client::opennotes_sync::protocol::StorageResponse;
use opennotes_sync_client::pairing::{Cancel, Guest, Host, Shown};
use opennotes_sync_client::{SyncError, SyncReport, account, events, sync_once};

pub use opennotes_sync_client::opennotes_sync::pairing::PairingInvite;
pub use opennotes_sync_client::opennotes_sync::protocol::DeviceInfo;
use zeroize::Zeroizing;

use crate::AppPaths;

/// Fallback pass when no notification arrives (proxies dropping WebSockets, missed events).
const PERIODIC: Duration = Duration::from_secs(5 * 60);
/// Commands arriving within this time are handled by one pass.
const COALESCE: Duration = Duration::from_millis(150);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountInfo {
    pub server_url: String,
    pub username: String,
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
        self.pair(
            "opennotes-pairing",
            move |store, cancel, answers, on_event| {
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
                (self.on_event)(SyncEvent::Account(Some(AccountInfo {
                    server_url: account.server_url,
                    username: account.username,
                })));
                self.start_listener();
                self.sync();
            }
            _ => (self.on_event)(SyncEvent::Status(SyncStatus::Off)),
        }
        loop {
            let command = match self.receiver.recv_timeout(PERIODIC) {
                Ok(c) => c,
                Err(mpsc::RecvTimeoutError::Timeout) => Command::SyncNow,
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            };
            match command {
                Command::SyncNow => {
                    // Coalesce a burst of requests into one pass; keep other commands.
                    std::thread::sleep(COALESCE);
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
                Command::Logout => match account::logout(&mut self.store) {
                    Err(e @ SyncError::AdminDevice(_)) => {
                        (self.on_event)(SyncEvent::ActionFailed(e.to_string()))
                    }
                    result => {
                        self.stop_listener();
                        if let Err(e) = result {
                            (self.on_event)(SyncEvent::Status(SyncStatus::Error(e.to_string())));
                        }
                        (self.on_event)(SyncEvent::Account(None));
                        (self.on_event)(SyncEvent::Status(SyncStatus::Off));
                    }
                },
                Command::ListDevices => self.send_devices(),
                Command::Storage => {
                    let usage = account::storage_usage(&self.store).map_err(|e| e.to_string());
                    (self.on_event)(SyncEvent::Storage(usage));
                }
                Command::RemoveDevice(id) => {
                    self.then_devices(account::remove_device(&self.store, &id));
                }
                Command::SetAdmin(id) => {
                    self.then_devices(account::set_admin_device(&self.store, &id));
                }
                Command::TakeOverAdmin(passphrase) => {
                    self.then_devices(account::take_over_admin(&self.store, &passphrase));
                }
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
                Command::Stop => break,
            }
        }
        self.stop_listener();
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
                    (self.on_event)(SyncEvent::Account(Some(AccountInfo {
                        server_url: account.server_url,
                        username: account.username,
                    })));
                }
                self.stop_listener();
                self.start_listener();
                self.sync();
            }
            Err(e) => (self.on_event)(SyncEvent::AccountFailed(e.to_string())),
        }
    }

    fn send_devices(&self) {
        let devices = account::devices(&self.store).map_err(|e| e.to_string());
        (self.on_event)(SyncEvent::Devices(devices));
    }

    fn sync(&mut self) {
        if !matches!(self.store.sync_account(), Ok(Some(_))) {
            return;
        }
        (self.on_event)(SyncEvent::Status(SyncStatus::Syncing));
        let status = match sync_once(&mut self.store) {
            Ok(report) => {
                for problem in &report.problems {
                    log::warn!("sync: {problem}");
                }
                let full = report.storage_full;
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
