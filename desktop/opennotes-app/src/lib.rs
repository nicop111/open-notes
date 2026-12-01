//! Application layer of the Open Notes desktop client, independent of the UI toolkit so other
//! frontends (e.g. a native Windows or macOS one) can reuse it.
//!
//! Encryption follows spec/CRYPTO.md and decision 0002: a random data key encrypts the database
//! and attachments. On the desktop the device copy of the key lives in the system keyring
//! (Secret Service / GNOME Keyring, macOS Keychain, Windows Credential Manager), so the app opens
//! without a password. There is no stored encryption password (decision 0011): encrypted backups
//! get a password chosen for each export, and if the keyring entry is lost the data can't be
//! opened – the user starts over and gets the notes back through sync or a backup.

use std::path::{Path, PathBuf};

use opennotes_core::crypto;
use opennotes_store::{ImportResult, Store, StoreError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub use opennotes_core;
pub use opennotes_store;
pub use opennotes_sync_client;

#[cfg(target_os = "linux")]
pub mod auth;
#[cfg(windows)]
#[path = "auth_windows.rs"]
pub mod auth;
pub mod sync;
pub mod updates;

/// Value of the `app` field in exported backups.
pub const APP_NAME: &str = "open-notes-desktop";

#[derive(Debug)]
pub enum AppError {
    Store(StoreError),
    /// The system keyring is not available or refused access.
    Keyring(String),
    WrongPassword,
    Io(String),
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            AppError::Store(e) => write!(f, "{e}"),
            AppError::Keyring(e) => write!(f, "keyring: {e}"),
            AppError::WrongPassword => write!(f, "wrong password"),
            AppError::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for AppError {}

impl From<StoreError> for AppError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::Core(opennotes_core::Error::WrongKeyOrCorrupted) => AppError::WrongPassword,
            other => AppError::Store(other),
        }
    }
}

impl From<opennotes_core::Error> for AppError {
    fn from(e: opennotes_core::Error) -> Self {
        AppError::from(StoreError::Core(e))
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        AppError::Io(e.to_string())
    }
}

pub type Result<T> = std::result::Result<T, AppError>;

/// Where the app keeps its data.
#[derive(Clone, Debug)]
pub struct AppPaths {
    /// Database, attachments and `encryption.json`.
    pub data_dir: PathBuf,
    /// Temporary files (decrypted backups during import, exports before they are moved).
    pub cache_dir: PathBuf,
}

impl AppPaths {
    /// The platform's standard locations (`~/.local/share/opennotes` on Linux), or
    /// `$OPENNOTES_DATA_DIR` if set (for development and testing).
    pub fn system() -> Result<AppPaths> {
        if let Some(dir) = std::env::var_os("OPENNOTES_DATA_DIR") {
            return Ok(AppPaths::in_dir(Path::new(&dir)));
        }
        let dirs = directories::ProjectDirs::from("com", "example", "OpenNotes")
            .ok_or_else(|| AppError::Io("no home directory".into()))?;
        Ok(AppPaths {
            data_dir: dirs.data_dir().to_owned(),
            cache_dir: dirs.cache_dir().to_owned(),
        })
    }

    pub fn in_dir(dir: &Path) -> AppPaths {
        AppPaths {
            data_dir: dir.join("data"),
            cache_dir: dir.join("cache"),
        }
    }

    pub fn database_exists(&self) -> bool {
        self.data_dir.join("notes.db").exists()
    }
}

/// Where the device copy of the data key is kept.
pub trait KeyStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>>;
    fn save(&self, key: &[u8]) -> Result<()>;
}

/// The operating system's keyring.
pub struct SystemKeyStore {
    service: String,
}

impl SystemKeyStore {
    pub fn new() -> SystemKeyStore {
        SystemKeyStore {
            service: "Open Notes".into(),
        }
    }

    fn entry(&self) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, "data-key").map_err(|e| AppError::Keyring(e.to_string()))
    }
}

impl Default for SystemKeyStore {
    fn default() -> Self {
        Self::new()
    }
}

impl KeyStore for SystemKeyStore {
    fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
        match self.entry()?.get_secret() {
            Ok(secret) => Ok(Some(Zeroizing::new(secret))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(AppError::Keyring(e.to_string())),
        }
    }

    fn save(&self, key: &[u8]) -> Result<()> {
        self.entry()?
            .set_secret(key)
            .map_err(|e| AppError::Keyring(e.to_string()))
    }
}

/// Preferences of this desktop installation only (plain JSON in the data directory). Settings
/// that follow the user to every device (sorting, grouping, clip lifetime …) are the synced
/// settings record in the store (`Store::settings`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    /// Text size of notes: 1.0 (small), 1.25 (normal), 1.5 or 1.75.
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    /// Color scheme: "system", "light" or "dark" (unknown values follow the system).
    #[serde(default = "default_theme")]
    pub theme: String,
    /// Color theme: an id from design/palette.json ("amber", "ocean", …); empty or unknown ids
    /// get the palette's default theme.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color_theme: String,
    /// Folders whose subfolders the sidebar shows (folded by default, like on Android).
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub expanded_folders: std::collections::BTreeSet<String>,
    /// Sync directly with the account's devices on the same network (decision 0021). Off by
    /// default: firewalls and many networks block it. Local groups always use the network.
    #[serde(default)]
    pub lan_sync: bool,
    /// Ask GitHub once a day whether there is a newer release (decision 0023, on by default).
    #[serde(default = "default_true")]
    pub update_check: bool,
    /// When GitHub last answered the update check, in seconds since 1970 (0: never).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub last_update_check: u64,
    /// The newer release that check found, kept until the running version changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub known_update: Option<updates::KnownUpdate>,
}

fn default_true() -> bool {
    true
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

fn default_theme() -> String {
    "system".into()
}

fn default_zoom() -> f64 {
    1.25
}

impl Default for DesktopSettings {
    fn default() -> Self {
        DesktopSettings {
            zoom: default_zoom(),
            theme: default_theme(),
            color_theme: String::new(),
            expanded_folders: Default::default(),
            lan_sync: false,
            update_check: true,
            last_update_check: 0,
            known_update: None,
        }
    }
}

/// Result of starting the app.
pub enum Startup {
    Ready(Session),
    /// The data exists but the keyring has no key (e.g. a home directory copied from another
    /// computer): it can't be opened here. Offer [`start_over`].
    KeyLost,
}

/// Opens the data with the key from the keyring, or creates a new key and database on the
/// first start.
pub fn start(paths: &AppPaths, keys: &dyn KeyStore) -> Result<Startup> {
    if let Some(key) = keys.load()? {
        return Ok(Startup::Ready(Session::open(paths, key)?));
    }
    if paths.database_exists() {
        return Ok(Startup::KeyLost);
    }
    let key = crypto::generate_data_key();
    keys.save(&key)?;
    Ok(Startup::Ready(Session::open(paths, key)?))
}

/// After [`Startup::KeyLost`]: deletes the data that can't be opened any more (the device
/// preferences in `settings.json` stay) and starts with a new key and an empty database. Sync or
/// a backup bring the notes back.
pub fn start_over(paths: &AppPaths, keys: &dyn KeyStore) -> Result<Session> {
    if paths.data_dir.exists() {
        for entry in std::fs::read_dir(&paths.data_dir)? {
            let entry = entry?;
            if entry.file_name() == "settings.json" {
                continue;
            }
            if entry.file_type()?.is_dir() {
                std::fs::remove_dir_all(entry.path())?;
            } else {
                std::fs::remove_file(entry.path())?;
            }
        }
    }
    let key = crypto::generate_data_key();
    keys.save(&key)?;
    Session::open(paths, key)
}

/// An unlocked note database.
pub struct Session {
    pub store: Store,
    key: Zeroizing<Vec<u8>>,
    paths: AppPaths,
}

impl Session {
    fn open(paths: &AppPaths, key: Zeroizing<Vec<u8>>) -> Result<Session> {
        std::fs::create_dir_all(&paths.cache_dir)?;
        let store = Store::open(&paths.data_dir, &key)?;
        Ok(Session {
            store,
            key,
            paths: paths.clone(),
        })
    }

    /// Another connection to the same notes, for work on a background thread (big files,
    /// crops, backups) so the window stays responsive; both see each other's changes.
    pub fn reopen(&self) -> Result<Session> {
        Session::open(&self.paths, self.key.clone())
    }

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    fn settings_file(&self) -> PathBuf {
        self.paths.data_dir.join("settings.json")
    }

    /// The saved preferences (defaults if there are none or they cannot be read).
    pub fn settings(&self) -> DesktopSettings {
        std::fs::read_to_string(self.settings_file())
            .ok()
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &DesktopSettings) -> Result<()> {
        let json =
            serde_json::to_string_pretty(settings).map_err(|e| AppError::Io(e.to_string()))?;
        std::fs::write(self.settings_file(), json)?;
        Ok(())
    }

    /// Starts the sync worker (spec/SYNC.md). `on_event` is called on the worker thread.
    pub fn start_sync(
        &self,
        on_event: impl Fn(sync::SyncEvent) + Send + Sync + 'static,
    ) -> Result<sync::SyncWorker> {
        sync::SyncWorker::start(&self.paths, &self.key, on_event)
    }

    /// Exports all notes; with a `password` (and optional hint, chosen for this backup) the
    /// backup is encrypted.
    pub fn export_backup(
        &self,
        target: &Path,
        password: Option<(&str, Option<&str>)>,
    ) -> Result<u32> {
        let wrapped = password
            .map(|(password, hint)| {
                crypto::wrap_key_with_password(
                    &self.key,
                    password,
                    crypto::DEFAULT_ITERATIONS,
                    hint,
                )
            })
            .transpose()?;
        Ok(self
            .store
            .export_backup(target, APP_NAME, wrapped.as_ref())?)
    }

    /// Whether a backup file is encrypted (needs a password to import).
    pub fn is_encrypted_backup(path: &Path) -> Result<bool> {
        Ok(opennotes_core::backup::is_encrypted_backup_file(path)?)
    }

    /// Merges a backup; `password` is needed for encrypted backups.
    pub fn import_backup(&mut self, source: &Path, password: Option<&str>) -> Result<ImportResult> {
        let cache = self.paths.cache_dir.clone();
        Ok(self.store.import_backup(source, password, &cache)?)
    }

    pub fn export_shared_note(&self, note_id: &str, target: &Path) -> Result<()> {
        Ok(self.store.export_shared_note(note_id, target, APP_NAME)?)
    }

    pub fn import_shared_note(&mut self, source: &Path, folder_id: Option<&str>) -> Result<String> {
        let cache = self.paths.cache_dir.clone();
        Ok(self.store.import_shared_note(source, folder_id, &cache)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct MemoryKeys(RefCell<Option<Vec<u8>>>);

    impl KeyStore for MemoryKeys {
        fn load(&self) -> Result<Option<Zeroizing<Vec<u8>>>> {
            Ok(self.0.borrow().clone().map(Zeroizing::new))
        }
        fn save(&self, key: &[u8]) -> Result<()> {
            *self.0.borrow_mut() = Some(key.to_vec());
            Ok(())
        }
    }

    fn temp(name: &str) -> AppPaths {
        let dir = std::env::temp_dir().join(format!("opennotes-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        AppPaths::in_dir(&dir)
    }

    #[test]
    fn first_start_keyring_loss_and_start_over() {
        let paths = temp("startup");
        let keys = MemoryKeys::default();
        let Startup::Ready(mut session) = start(&paths, &keys).unwrap() else {
            panic!("first start")
        };
        session
            .store
            .create_note(
                None,
                &opennotes_core::NoteDocument::from_plain_text("Hello"),
            )
            .unwrap();
        session
            .save_settings(&DesktopSettings {
                zoom: 1.5,
                ..DesktopSettings::default()
            })
            .unwrap();
        // An encrypted backup opens with its own password.
        let backup = paths.cache_dir.join("b.onbackup");
        session
            .export_backup(&backup, Some(("backup-pw", Some("hint"))))
            .unwrap();
        assert!(Session::is_encrypted_backup(&backup).unwrap());
        drop(session);

        // Same keyring: opens directly.
        assert!(matches!(start(&paths, &keys).unwrap(), Startup::Ready(_)));

        // Keyring lost: the data can't be opened; starting over keeps the preferences.
        let empty = MemoryKeys::default();
        assert!(matches!(start(&paths, &empty).unwrap(), Startup::KeyLost));
        let mut session = start_over(&paths, &empty).unwrap();
        assert_eq!(session.store.counts().unwrap().all, 0);
        assert_eq!(session.settings().zoom, 1.5);
        assert!(matches!(
            session.import_backup(&backup, Some("wrong")),
            Err(AppError::WrongPassword)
        ));
        session.import_backup(&backup, Some("backup-pw")).unwrap();
        assert_eq!(session.store.counts().unwrap().all, 1);
        assert!(matches!(start(&paths, &empty).unwrap(), Startup::Ready(_)));
    }

    #[test]
    fn reopened_session_works_on_another_thread() {
        let paths = temp("reopen");
        let Startup::Ready(session) = start(&paths, &MemoryKeys::default()).unwrap() else {
            panic!("start")
        };
        let worker = session.reopen().unwrap();
        let id = std::thread::spawn(move || {
            let mut worker = worker;
            let note = opennotes_core::NoteDocument::from_plain_text("From a thread");
            worker.store.create_note(None, &note).unwrap()
        })
        .join()
        .unwrap();
        assert_eq!(
            session.store.note_summary(&id).unwrap().title,
            "From a thread"
        );
    }

    #[test]
    fn two_desktops_sync_live() {
        use crate::sync::SyncEvent;
        use std::sync::mpsc;
        use std::time::Duration;

        let server_dir =
            std::env::temp_dir().join(format!("opennotes-app-server-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&server_dir);
        let server = opennotes_server::testing::TestServer::start(
            opennotes_server::testing::config(&server_dir),
        );

        let open = |name: &str| {
            let paths = temp(name);
            let keys = MemoryKeys::default();
            let Startup::Ready(session) = start(&paths, &keys).unwrap() else {
                panic!()
            };
            let (tx, rx) = mpsc::channel();
            let worker = session
                .start_sync(move |e| {
                    let _ = tx.send(e);
                })
                .unwrap();
            (session, worker, rx)
        };
        let wait = |rx: &mpsc::Receiver<SyncEvent>, what: &str, f: &dyn Fn(&SyncEvent) -> bool| {
            let deadline = std::time::Instant::now() + Duration::from_secs(60);
            loop {
                let left = deadline.saturating_duration_since(std::time::Instant::now());
                match rx.recv_timeout(left) {
                    Ok(SyncEvent::AccountFailed(e)) => panic!("{what}: {e}"),
                    Ok(e) if f(&e) => return,
                    Ok(_) => {}
                    Err(_) => panic!("timed out waiting for {what}"),
                }
            }
        };

        let (a, a_sync, a_events) = open("sync-a");
        let (b, b_sync, b_events) = open("sync-b");
        a_sync.register(&server.url, "ann", None);
        let passphrase = loop {
            match a_events.recv_timeout(Duration::from_secs(60)).unwrap() {
                SyncEvent::Registered(words) => break words.join(" "),
                SyncEvent::AccountFailed(e) => panic!("registration: {e}"),
                _ => {}
            }
        };
        wait(&a_events, "registration", &|e| {
            matches!(e, SyncEvent::Account(Some(_)))
        });
        b_sync.login(&server.url, "ann", &passphrase, false);
        wait(&b_events, "login", &|e| {
            matches!(e, SyncEvent::Account(Some(_)))
        });
        wait(&b_events, "first pass", &|e| {
            matches!(e, SyncEvent::Finished(_))
        });

        let mut a = a;
        let id = a
            .store
            .create_note(None, &opennotes_core::NoteDocument::from_plain_text("Live"))
            .unwrap();
        a_sync.sync_now();
        // B learns about it through the WebSocket, without asking.
        wait(
            &b_events,
            "the note on B",
            &|e| matches!(e, SyncEvent::Finished(r) if r.changed_notes().any(|n| n == id)),
        );
        assert_eq!(b.store.note_summary(&id).unwrap().title, "Live");

        b_sync.logout();
        wait(&b_events, "logout", &|e| {
            matches!(e, SyncEvent::Account(None))
        });
        assert!(b.store.sync_account().unwrap().is_none());
        drop((a_sync, b_sync));
        let _ = std::fs::remove_dir_all(&server_dir);
    }
}
