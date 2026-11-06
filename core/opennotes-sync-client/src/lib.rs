//! The sync engine of Open Notes clients (spec/SYNC.md, "Client sync engine") on any
//! `opennotes_sync::storage::SyncStorage` (decision 0009): `opennotes-store` on the desktop, Room
//! on Android (through `opennotes-ffi`).
//!
//! - [`account`] – register (with a new recovery passphrase), passphrase login, log out, devices,
//!   the admin device, regenerating passphrase and key.
//! - [`group`] – local groups without a server: create, join, merge states, remove devices,
//!   regenerate, take over the administrator role (decision 0021).
//! - [`pairing`] – adding a device with a one-time code (spec/SYNC.md, "Pairing").
//! - [`server_link`] – a local group connects a server, a server group leaves it (decision
//!   0021).
//! - [`engine::sync_once`] – one pass: pull + merge, push dirty records (blobs first), download
//!   missing images; [`engine::download_blob`] fetches any other file on demand (decision 0018).
//! - [`http::HttpClient`] – the HTTPS API (ureq, rustls).
//! - [`lan`] – LAN sync: the host side, the encrypted transport and peer connections
//!   (decision 0021); [`engine::sync_with_peer`] runs a pass against a LAN host.
//! - [`events::listen`] – the `/v1/events` WebSocket; calls back on every new seq.
//!
//! All calls block; clients run them on a worker thread (with their own store connection).

pub mod account;
pub mod engine;
pub mod events;
pub mod group;
pub mod http;
pub mod lan;
pub mod pairing;
pub mod server_link;
pub mod upload_wait;

pub use engine::{
    Remote, SyncReport, Track, download_all_blobs, download_blob, download_blob_from_peer,
    sync_once, sync_with_peer,
};
pub use http::HttpClient;
pub use opennotes_sync;

#[derive(Debug)]
pub enum SyncError {
    /// No connection to the server (offline, DNS, TLS, timeout).
    Network(String),
    /// LAN pairing: the other device can't be reached or isn't found (shown as it is).
    Lan(String),
    /// The token is invalid or was revoked: log in again.
    Unauthorized,
    /// Wrong username or passphrase (login, admin takeover).
    WrongCredentials,
    /// Only the admin device may do this, or the admin device can't be removed or leave.
    AdminDevice(String),
    /// This device was removed from the account; its sync data was deleted, notes stay.
    Removed,
    /// Pairing: the code didn't match on both devices (the pairing has ended).
    WrongCode,
    /// Pairing: cancelled by the other device, expired, or no open pairing was found.
    PairingGone,
    /// Cancelled on this device.
    Cancelled,
    /// Another error answered by the server (`code` from the error body).
    Server {
        status: u16,
        code: String,
        message: String,
    },
    /// This device does not sync (no account).
    NotConfigured,
    /// The group stopped using the server (`410`, decision 0021), with the group state the
    /// administrator device left behind.
    GroupLeft(Option<opennotes_sync::protocol::Envelope>),
    /// Local storage or data errors.
    Core(opennotes_core::Error),
}

impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SyncError::Network(e) => write!(f, "cannot reach the server: {e}"),
            SyncError::Lan(e) => write!(f, "{e}"),
            SyncError::Unauthorized => write!(f, "this device was logged out, please log in again"),
            SyncError::WrongCredentials => write!(f, "wrong username or passphrase"),
            SyncError::AdminDevice(message) if message.is_empty() => {
                write!(f, "only the admin device can do this")
            }
            SyncError::AdminDevice(message) => write!(f, "{message}"),
            SyncError::Removed => write!(
                f,
                "this device was removed from the sync account; your notes stay on it"
            ),
            SyncError::WrongCode => write!(f, "the code did not match, please start again"),
            SyncError::PairingGone => write!(f, "the code was cancelled or has expired"),
            SyncError::Cancelled => write!(f, "cancelled"),
            SyncError::Server { message, code, .. } if message.is_empty() => {
                write!(f, "server error: {code}")
            }
            SyncError::Server { message, .. } => write!(f, "{message}"),
            SyncError::NotConfigured => write!(f, "sync is not set up on this device"),
            SyncError::GroupLeft(_) => write!(f, "the group stopped using the server"),
            SyncError::Core(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for SyncError {}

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
