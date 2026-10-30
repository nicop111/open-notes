//! The Open Notes sync server (spec/SYNC.md, decisions 0005, 0008 and 0011): stores end-to-end encrypted
//! envelopes and blobs per account, orders them with compare-and-swap and notifies devices over
//! WebSockets. It never sees note content.
//!
//! - [`config`] – `OPENNOTES_*` environment variables.
//! - [`storage`] – the `Storage` trait and its SQLite implementation.
//! - [`blobs`] – attachment blobs as files.
//! - [`api`] – HTTP routes, authentication, the `/v1/events` WebSocket.
//! - [`events`] – per-account broadcast of new sequence numbers.

pub mod api;
pub mod auth;
pub mod blobs;
pub mod config;
pub mod error;
pub mod events;
pub mod metrics;
pub mod storage;

use std::future::Future;
use std::sync::Arc;

use tokio::sync::watch;

use crate::config::{Config, Registration};
use crate::storage::{SqliteStorage, Storage};

pub struct AppState {
    pub config: Config,
    pub storage: Box<dyn Storage>,
    pub blobs: blobs::FileBlobStore,
    pub hub: events::Hub,
    pub metrics: metrics::Metrics,
    pub limiter: auth::LoginLimiter,
    /// Server secret for prelogin salts of unknown users.
    pub secret: Vec<u8>,
    /// Verified against for unknown usernames so they take as long as wrong passwords.
    pub dummy_hash: String,
    /// Changes to `true` when the server shuts down (closes WebSockets).
    pub shutdown: watch::Receiver<bool>,
}

impl AppState {
    /// Opens the database and blob store. The returned sender shuts WebSockets down.
    pub fn open(config: Config) -> Result<(Arc<AppState>, watch::Sender<bool>), String> {
        let storage = SqliteStorage::open(&config.database_path).map_err(|e| {
            format!(
                "cannot open {}: {e} (is the data directory writable by this user, e.g. uid 10001 in Docker?)",
                config.database_path.display()
            )
        })?;
        let blobs = blobs::FileBlobStore::new(&config.blob_dir)
            .map_err(|e| format!("cannot open {}: {e}", config.blob_dir.display()))?;
        if storage.was_reset() {
            // Protocol 1 data can't be read with protocol 2 keys (decision 0011).
            tracing::warn!(
                "the database held protocol 1 accounts; they were removed, devices have to set up sync again"
            );
            blobs
                .delete_all()
                .map_err(|e| format!("cannot delete old blobs: {e}"))?;
        }
        let secret = storage.server_secret().map_err(|e| e.to_string())?;
        let (sender, receiver) = watch::channel(false);
        let dummy_hash = auth::hash_auth_key(&[0; 32], &config.auth_hash);
        Ok((
            Arc::new(AppState {
                config,
                storage: Box::new(storage),
                blobs,
                hub: events::Hub::default(),
                metrics: metrics::Metrics::default(),
                limiter: auth::LoginLimiter::default(),
                secret,
                dummy_hash,
                shutdown: receiver,
            }),
            sender,
        ))
    }
}

/// In invite mode without any account: creates an invite for the first (admin) account and logs
/// it, so a fresh installation can be claimed without the command line.
pub fn bootstrap_invite(state: &AppState) -> Option<String> {
    if state.config.registration != Registration::Invite || state.storage.account_count().ok()? > 0
    {
        return None;
    }
    let invite = api::create_invite_code(state.storage.as_ref(), None, 1).ok()?;
    tracing::warn!(
        "No accounts yet. Invite code for the first (admin) account, valid for 24 hours: {}",
        invite.code
    );
    Some(invite.code)
}

/// How often expired records (clips) are deleted for good.
const SWEEP_INTERVAL: std::time::Duration = std::time::Duration::from_secs(30);

/// Deletes expired records and their blobs periodically (pulls already hide them in between).
async fn sweep_expired(state: Arc<AppState>) {
    let mut tick = tokio::time::interval(SWEEP_INTERVAL);
    let mut shutdown = state.shutdown.clone();
    loop {
        tokio::select! {
            _ = tick.tick() => {}
            _ = shutdown.changed() => return,
        }
        let st = state.clone();
        let now = auth::now_ms();
        match tokio::task::spawn_blocking(move || st.storage.sweep_expired(now)).await {
            Ok(Ok(swept)) => {
                for (account_id, id) in &swept.blobs {
                    if let Err(e) = state.blobs.delete(account_id, id).await {
                        tracing::warn!("deleting the blob of an expired record: {e}");
                    }
                }
                if swept.records > 0 {
                    tracing::debug!(
                        "deleted {} expired records, {} blobs",
                        swept.records,
                        swept.blobs.len()
                    );
                }
            }
            Ok(Err(e)) => tracing::warn!("sweeping expired records: {e}"),
            Err(e) => tracing::warn!("sweeping expired records: {e}"),
        }
    }
}

/// Serves until `shutdown` completes.
pub async fn serve(
    config: Config,
    listener: tokio::net::TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), String> {
    let (state, stop) = AppState::open(config)?;
    bootstrap_invite(&state);
    if let Some(url) = &state.config.public_url {
        tracing::info!("public URL: {url}");
    }
    tracing::info!(
        "listening on {} (registration: {})",
        listener.local_addr().map_err(|e| e.to_string())?,
        state.config.registration.as_str()
    );
    tokio::spawn(sweep_expired(state.clone()));
    let app = api::router(state);
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            shutdown.await;
            let _ = stop.send(true);
        })
        .await
        .map_err(|e| e.to_string())
}

/// A server on a random local port in a background thread, for tests of the server and of the
/// clients. Stops when dropped.
#[doc(hidden)]
pub mod testing {
    use super::*;

    pub struct TestServer {
        pub url: String,
        stop: Option<tokio::sync::oneshot::Sender<()>>,
        thread: Option<std::thread::JoinHandle<()>>,
    }

    /// Cheap Argon2id parameters so tests stay fast.
    pub const FAST_KDF: opennotes_sync::keys::KdfParams = opennotes_sync::keys::KdfParams {
        memory_kib: 64,
        passes: 1,
        parallelism: 1,
    };

    /// A test configuration in `dir` with cheap hashes and open registration.
    pub fn config(dir: &std::path::Path) -> Config {
        Config {
            registration: Registration::Open,
            min_kdf: FAST_KDF,
            auth_hash: FAST_KDF,
            ..Config::with_data_dir(dir)
        }
    }

    impl TestServer {
        pub fn start(config: Config) -> TestServer {
            Self::start_at(config, "127.0.0.1:0")
        }

        /// On a given address, e.g. to restart a server on the same port.
        pub fn start_at(config: Config, address: &str) -> TestServer {
            let address = address.to_owned();
            let (url_tx, url_rx) = std::sync::mpsc::channel();
            let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
            let thread = std::thread::spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .unwrap();
                runtime.block_on(async move {
                    let listener = tokio::net::TcpListener::bind(address.as_str())
                        .await
                        .unwrap();
                    url_tx
                        .send(format!("http://{}", listener.local_addr().unwrap()))
                        .unwrap();
                    serve(config, listener, async {
                        let _ = stopped.await;
                    })
                    .await
                    .unwrap();
                });
            });
            TestServer {
                url: url_rx.recv().unwrap(),
                stop: Some(stop),
                thread: Some(thread),
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            if let Some(stop) = self.stop.take() {
                let _ = stop.send(());
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}
