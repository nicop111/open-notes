//! Application layer of the Open Notes desktop client, independent of the UI toolkit so other
//! frontends (e.g. a native Windows or macOS one) can reuse it.
//!
//! Encryption follows spec/CRYPTO.md and decision 0002: a random data key encrypts the database
//! and attachments. On the desktop the device copy of the key lives in the system keyring
//! (Secret Service / GNOME Keyring, macOS Keychain, Windows Credential Manager), so the app opens
//! without a password. The optional encryption password wraps the same key in
//! `encryption.json`; it is needed for encrypted backups and when the keyring entry is lost.

use std::path::{Path, PathBuf};

use opennotes_core::crypto::{self, PasswordWrappedKey};
use opennotes_store::{ImportResult, Store, StoreError};
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

pub use opennotes_core;
pub use opennotes_store;
pub use opennotes_sync_client;

pub mod sync;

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

    fn key_file(&self) -> PathBuf {
        self.data_dir.join("encryption.json")
    }

    fn database_exists(&self) -> bool {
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

/// `encryption.json`: the password-wrapped copy of the data key (same object as on Android).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct KeyFile {
    #[serde(default = "one")]
    version: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<PasswordWrappedKey>,
}

fn one() -> i32 {
    1
}

fn read_key_file(paths: &AppPaths) -> Result<KeyFile> {
    match std::fs::read_to_string(paths.key_file()) {
        Ok(json) => Ok(serde_json::from_str(&json)
            .map_err(|e| AppError::Io(format!("encryption.json: {e}")))?),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(KeyFile::default()),
        Err(e) => Err(e.into()),
    }
}

fn write_key_file(paths: &AppPaths, file: &KeyFile) -> Result<()> {
    std::fs::create_dir_all(&paths.data_dir)?;
    let temp = paths.key_file().with_extension("json.tmp");
    std::fs::write(
        &temp,
        serde_json::to_string_pretty(file).map_err(|e| AppError::Io(e.to_string()))?,
    )?;
    std::fs::rename(temp, paths.key_file())?;
    Ok(())
}

fn write_password(paths: &AppPaths, key: &[u8], password: &str, hint: Option<&str>) -> Result<()> {
    let wrapped = crypto::wrap_key_with_password(key, password, crypto::DEFAULT_ITERATIONS, hint)?;
    let mut file = read_key_file(paths)?;
    file.password = Some(wrapped);
    write_key_file(paths, &file)
}

/// Sets the encryption password keeping the current hint (used when joining a sync account,
/// whose password becomes the device's password too).
pub(crate) fn store_password(paths: &AppPaths, key: &[u8], password: &str) -> Result<()> {
    let hint = read_key_file(paths)?.password.and_then(|p| p.hint);
    write_password(paths, key, password, hint.as_deref())
}

/// Preferences of the desktop app (not secret, plain JSON in the data directory).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesktopSettings {
    /// Text size of notes: 1.0 (small), 1.25 (normal), 1.5 or 1.75.
    #[serde(default = "default_zoom")]
    pub zoom: f64,
    /// Order of the note list.
    #[serde(default)]
    pub sort: NoteSort,
    /// Group the note list by the sort field (dates, or first letters for titles).
    #[serde(default = "yes")]
    pub group: bool,
    /// A folder also lists (and counts) the notes of its subfolders.
    #[serde(default = "yes")]
    pub show_subfolder_notes: bool,
}

/// Order of the note list (pinned notes always come first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum NoteSort {
    #[default]
    DateEdited,
    DateCreated,
    Title,
}

fn default_zoom() -> f64 {
    1.25
}

fn yes() -> bool {
    true
}

impl Default for DesktopSettings {
    fn default() -> Self {
        DesktopSettings {
            zoom: default_zoom(),
            sort: NoteSort::default(),
            group: true,
            show_subfolder_notes: true,
        }
    }
}

/// Result of starting the app.
pub enum Startup {
    Ready(Session),
    /// The data exists but the keyring has no key (e.g. a restored home directory): the
    /// encryption password recovers it, see [`recover_with_password`].
    NeedsPassword {
        hint: Option<String>,
    },
    /// The data exists, the keyring has no key and no password was ever set: it cannot be opened.
    Unrecoverable,
}

/// Opens the data with the key from the keyring, or creates a new key and database on the
/// first start.
pub fn start(paths: &AppPaths, keys: &dyn KeyStore) -> Result<Startup> {
    if let Some(key) = keys.load()? {
        return Ok(Startup::Ready(Session::open(paths, key)?));
    }
    if paths.database_exists() {
        return Ok(match read_key_file(paths)?.password {
            Some(wrapped) => Startup::NeedsPassword { hint: wrapped.hint },
            None => Startup::Unrecoverable,
        });
    }
    let key = crypto::generate_data_key();
    keys.save(&key)?;
    Ok(Startup::Ready(Session::open(paths, key)?))
}

/// Recovers the data key with the encryption password and stores it in the keyring again.
pub fn recover_with_password(
    paths: &AppPaths,
    keys: &dyn KeyStore,
    password: &str,
) -> Result<Session> {
    let wrapped = read_key_file(paths)?
        .password
        .ok_or(AppError::WrongPassword)?;
    let key = crypto::unwrap_key_with_password(&wrapped, password)?;
    let session = Session::open(paths, key)?;
    keys.save(&session.key)?;
    Ok(session)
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

    pub fn paths(&self) -> &AppPaths {
        &self.paths
    }

    pub fn has_password(&self) -> bool {
        read_key_file(&self.paths)
            .map(|f| f.password.is_some())
            .unwrap_or(false)
    }

    pub fn password_hint(&self) -> Option<String> {
        read_key_file(&self.paths)
            .ok()
            .and_then(|f| f.password)
            .and_then(|p| p.hint)
    }

    /// Sets or changes the encryption password (only the wrapped key changes, no data is
    /// re-encrypted).
    pub fn set_password(&self, password: &str, hint: Option<&str>) -> Result<()> {
        write_password(&self.paths, &self.key, password, hint)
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
        on_event: impl Fn(sync::SyncEvent) + Send + 'static,
    ) -> Result<sync::SyncWorker> {
        sync::SyncWorker::start(&self.paths, &self.key, on_event)
    }

    /// Exports all notes. Encrypted backups need the encryption password to be set.
    pub fn export_backup(&self, target: &Path, encrypted: bool) -> Result<u32> {
        let wrapped = if encrypted {
            Some(
                read_key_file(&self.paths)?
                    .password
                    .ok_or_else(|| AppError::Io("set an encryption password first".into()))?,
            )
        } else {
            None
        };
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
    fn first_start_keyring_loss_and_password_recovery() {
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
        drop(session);

        // Same keyring: opens directly.
        assert!(matches!(start(&paths, &keys).unwrap(), Startup::Ready(_)));

        // Keyring lost without a password: unrecoverable.
        let empty = MemoryKeys::default();
        assert!(matches!(
            start(&paths, &empty).unwrap(),
            Startup::Unrecoverable
        ));

        // With a password the key can be recovered and lands in the new keyring.
        let Startup::Ready(session) = start(&paths, &keys).unwrap() else {
            panic!()
        };
        session
            .set_password("correct-horse-1", Some(" horse "))
            .unwrap();
        assert_eq!(session.password_hint().as_deref(), Some("horse"));
        drop(session);
        let Startup::NeedsPassword { hint } = start(&paths, &empty).unwrap() else {
            panic!("needs password")
        };
        assert_eq!(hint.as_deref(), Some("horse"));
        assert!(matches!(
            recover_with_password(&paths, &empty, "nope"),
            Err(AppError::WrongPassword)
        ));
        let session = recover_with_password(&paths, &empty, "correct-horse-1").unwrap();
        assert_eq!(session.store.counts().unwrap().all, 1);
        assert!(matches!(start(&paths, &empty).unwrap(), Startup::Ready(_)));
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
        a_sync.register(&server.url, "ann", "correct-horse-1", None);
        wait(&a_events, "registration", &|e| {
            matches!(e, SyncEvent::Account(Some(_)))
        });
        // The sync password became the local encryption password.
        assert!(a.has_password());
        b_sync.login(&server.url, "ann", "correct-horse-1");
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
