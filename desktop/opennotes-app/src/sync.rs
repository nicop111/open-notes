//! Sync for the desktop (spec/SYNC.md): a worker thread with its own store connection runs
//! account actions and sync passes from `opennotes-sync-client`; a second thread keeps the
//! notification WebSocket open. The UI sends commands and receives [`SyncEvent`]s through a
//! callback (called on the worker thread – forward it to the UI thread).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::Duration;

use opennotes_store::Store;
use opennotes_sync_client::{SyncError, SyncReport, account, events, sync_once};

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
    /// The server refused this device (token revoked): log in again.
    LoggedOut,
    Error(String),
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
    /// The account's devices (answer to [`SyncWorker::list_devices`] and after removing one).
    Devices(Result<Vec<DeviceInfo>, String>),
}

enum Command {
    SyncNow,
    Register {
        server_url: String,
        username: String,
        password: Zeroizing<String>,
        invite: Option<String>,
    },
    Login {
        server_url: String,
        username: String,
        password: Zeroizing<String>,
    },
    Logout,
    ListDevices,
    RemoveDevice(String),
    Stop,
}

/// Handle to the sync worker; dropping it stops the worker.
pub struct SyncWorker {
    commands: mpsc::Sender<Command>,
}

impl SyncWorker {
    pub(crate) fn start(
        paths: &AppPaths,
        key: &[u8],
        on_event: impl Fn(SyncEvent) + Send + 'static,
    ) -> crate::Result<SyncWorker> {
        let store = Store::open(&paths.data_dir, key)?;
        let (commands, receiver) = mpsc::channel();
        let worker = Worker {
            store,
            paths: paths.clone(),
            key: Zeroizing::new(key.to_vec()),
            commands: commands.clone(),
            receiver,
            on_event: Box::new(on_event),
            listener: None,
            device_name: device_name(),
        };
        std::thread::Builder::new()
            .name("opennotes-sync".into())
            .spawn(move || worker.run())
            .map_err(|e| crate::AppError::Io(e.to_string()))?;
        Ok(SyncWorker { commands })
    }

    /// Runs a pass soon (e.g. after a local change).
    pub fn sync_now(&self) {
        let _ = self.commands.send(Command::SyncNow);
    }

    /// Creates an account on `server_url` and syncs this device with it. The password also
    /// becomes this device's encryption password.
    pub fn register(&self, server_url: &str, username: &str, password: &str, invite: Option<&str>) {
        let _ = self.commands.send(Command::Register {
            server_url: opennotes_sync_client::normalize_server_url(server_url),
            username: username.into(),
            password: Zeroizing::new(password.into()),
            invite: invite.map(str::to_owned),
        });
    }

    /// Joins an existing account. The password also becomes this device's encryption password.
    pub fn login(&self, server_url: &str, username: &str, password: &str) {
        let _ = self.commands.send(Command::Login {
            server_url: opennotes_sync_client::normalize_server_url(server_url),
            username: username.into(),
            password: Zeroizing::new(password.into()),
        });
    }

    /// Loads the account's devices; answered with [`SyncEvent::Devices`].
    pub fn list_devices(&self) {
        let _ = self.commands.send(Command::ListDevices);
    }

    /// Logs another device out of the account, then answers with [`SyncEvent::Devices`].
    pub fn remove_device(&self, device_id: &str) {
        let _ = self
            .commands
            .send(Command::RemoveDevice(device_id.to_owned()));
    }

    /// Stops syncing on this device (local notes stay).
    pub fn logout(&self) {
        let _ = self.commands.send(Command::Logout);
    }
}

impl Drop for SyncWorker {
    fn drop(&mut self) {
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
    paths: AppPaths,
    key: Zeroizing<Vec<u8>>,
    commands: mpsc::Sender<Command>,
    receiver: mpsc::Receiver<Command>,
    on_event: Box<dyn Fn(SyncEvent) + Send>,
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
                    password,
                    invite,
                } => {
                    let result = account::register(
                        &mut self.store,
                        &server_url,
                        &username,
                        &password,
                        invite.as_deref(),
                        &self.device_name,
                    );
                    self.joined(result.map(|_| ()), &password);
                }
                Command::Login {
                    server_url,
                    username,
                    password,
                } => {
                    let result = account::login(
                        &mut self.store,
                        &server_url,
                        &username,
                        &password,
                        &self.device_name,
                    );
                    self.joined(result.map(|_| ()), &password);
                }
                Command::Logout => {
                    self.stop_listener();
                    if let Err(e) = account::logout(&mut self.store) {
                        (self.on_event)(SyncEvent::Status(SyncStatus::Error(e.to_string())));
                    }
                    (self.on_event)(SyncEvent::Account(None));
                    (self.on_event)(SyncEvent::Status(SyncStatus::Off));
                }
                Command::ListDevices => self.send_devices(),
                Command::RemoveDevice(id) => {
                    if let Err(e) = account::remove_device(&self.store, &id) {
                        (self.on_event)(SyncEvent::Devices(Err(e.to_string())));
                    } else {
                        self.send_devices();
                    }
                }
                Command::Stop => break,
            }
        }
        self.stop_listener();
    }

    fn joined(&mut self, result: opennotes_sync_client::Result<()>, password: &str) {
        match result {
            Ok(()) => {
                // One password for the account and this device's local key (decision 0008).
                if let Err(e) = crate::store_password(&self.paths, &self.key, password) {
                    log::warn!("could not update the local encryption password: {e}");
                }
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
                (self.on_event)(SyncEvent::Finished(report));
                SyncStatus::UpToDate(now_ms())
            }
            Err(SyncError::Unauthorized) => {
                self.stop_listener();
                SyncStatus::LoggedOut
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
