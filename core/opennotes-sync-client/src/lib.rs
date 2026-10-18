//! The sync engine of Open Notes clients (spec/SYNC.md, "Client sync engine"), on top of
//! `opennotes-store` and the protocol crate `opennotes-sync`.
//!
//! - [`account`] – register, log in (join), log out.
//! - [`engine::sync_once`] – one pass: pull + merge, push dirty records (blobs first), download
//!   missing blobs.
//! - [`http::HttpClient`] – the HTTPS API (ureq, rustls).
//! - [`events::listen`] – the `/v1/events` WebSocket; calls back on every new seq.
//!
//! All calls block; clients run them on a worker thread with their own `Store` connection.

pub mod account;
pub mod engine;
pub mod events;
pub mod http;

pub use engine::{SyncReport, sync_once};
pub use http::HttpClient;

use opennotes_store::StoreError;

#[derive(Debug)]
pub enum SyncError {
    /// No connection to the server (offline, DNS, TLS, timeout).
    Network(String),
    /// The token is invalid or was revoked: log in again.
    Unauthorized,
    /// Wrong username or password (login or registration).
    WrongCredentials,
    /// Another error answered by the server (`code` from the error body).
    Server {
        status: u16,
        code: String,
        message: String,
    },
    /// This device does not sync (no account).
    NotConfigured,
    Store(StoreError),
    Core(opennotes_core::Error),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Network(e) => write!(f, "cannot reach the server: {e}"),
            SyncError::Unauthorized => write!(f, "this device was logged out, please log in again"),
            SyncError::WrongCredentials => write!(f, "wrong username or password"),
            SyncError::Server { message, code, .. } if message.is_empty() => {
                write!(f, "server error: {code}")
            }
            SyncError::Server { message, .. } => write!(f, "{message}"),
            SyncError::NotConfigured => write!(f, "sync is not set up on this device"),
            SyncError::Store(e) => write!(f, "{e}"),
            SyncError::Core(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SyncError {}

impl From<StoreError> for SyncError {
    fn from(e: StoreError) -> Self {
        SyncError::Store(e)
    }
}

impl From<opennotes_core::Error> for SyncError {
    fn from(e: opennotes_core::Error) -> Self {
        SyncError::Core(e)
    }
}

pub type Result<T> = std::result::Result<T, SyncError>;

/// Normalizes a server URL typed by a user: trims, adds `https://` if no scheme is given and
/// drops trailing slashes.
pub fn normalize_server_url(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches('/');
    if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_owned()
    } else {
        format!("https://{trimmed}")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn server_urls() {
        assert_eq!(
            super::normalize_server_url(" notes.example.org/ "),
            "https://notes.example.org"
        );
        assert_eq!(
            super::normalize_server_url("http://localhost:8080"),
            "http://localhost:8080"
        );
    }
}
