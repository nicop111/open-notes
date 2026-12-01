//! UniFFI bindings of `opennotes-core` for Kotlin and Swift.
//!
//! The types mirror the core model with the same names; conversions happen at the boundary so
//! the core crate stays free of FFI concerns (the Rust server uses it directly). Calls are
//! coarse – load, save, encrypt, export – never per keystroke.

mod backup;
mod clips;
mod crypto;
mod document;
mod files;
mod lan;
mod links;
mod math;
mod records;
mod search;
mod slash;
mod sync;
mod updates;

uniffi::setup_scaffolding!();

use opennotes_core as core;

#[derive(Debug, thiserror::Error, uniffi::Error)]
pub enum CoreError {
    #[error("invalid data: {details}")]
    InvalidData { details: String },
    #[error("wrong password or corrupted data")]
    WrongKeyOrCorrupted,
    #[error("a password is required")]
    PasswordRequired,
    #[error("unsupported: {details}")]
    Unsupported { details: String },
    #[error("i/o error: {details}")]
    Io { details: String },
    /// A callback implemented in Kotlin/Swift failed.
    #[error("callback failed: {details}")]
    Callback { details: String },
}

impl From<core::Error> for CoreError {
    fn from(e: core::Error) -> Self {
        match e {
            core::Error::InvalidData(message) => CoreError::InvalidData { details: message },
            core::Error::WrongKeyOrCorrupted => CoreError::WrongKeyOrCorrupted,
            core::Error::PasswordRequired => CoreError::PasswordRequired,
            core::Error::Unsupported(message) => CoreError::Unsupported { details: message },
            core::Error::Io(message) => CoreError::Io { details: message },
        }
    }
}

impl From<CoreError> for core::Error {
    fn from(e: CoreError) -> Self {
        match e {
            CoreError::InvalidData { details: message } => core::Error::InvalidData(message),
            CoreError::WrongKeyOrCorrupted => core::Error::WrongKeyOrCorrupted,
            CoreError::PasswordRequired => core::Error::PasswordRequired,
            CoreError::Unsupported { details: message } => core::Error::Unsupported(message),
            CoreError::Io { details: message } => core::Error::Io(message),
            CoreError::Callback { details: message } => {
                core::Error::Io(format!("callback failed: {message}"))
            }
        }
    }
}

impl From<uniffi::UnexpectedUniFFICallbackError> for CoreError {
    fn from(e: uniffi::UnexpectedUniFFICallbackError) -> Self {
        CoreError::Callback { details: e.reason }
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(e: serde_json::Error) -> Self {
        CoreError::InvalidData {
            details: e.to_string(),
        }
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// A new random UUIDv4 string.
#[uniffi::export]
pub fn new_id() -> String {
    core::new_id()
}
