use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    /// Input is not valid JSON or does not match the format.
    #[error("invalid data: {0}")]
    InvalidData(String),
    /// Decryption failed: wrong password or key, or the data was modified.
    #[error("wrong password or corrupted data")]
    WrongKeyOrCorrupted,
    /// The data is encrypted and a password (or key) is needed to open it.
    #[error("a password is required")]
    PasswordRequired,
    /// Valid data this version cannot handle (newer format, unknown algorithm …).
    #[error("unsupported: {0}")]
    Unsupported(String),
    #[error("i/o error: {0}")]
    Io(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<serde_json::Error> for Error {
    fn from(e: serde_json::Error) -> Self {
        Error::InvalidData(e.to_string())
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

impl From<zip::result::ZipError> for Error {
    fn from(e: zip::result::ZipError) -> Self {
        match e {
            zip::result::ZipError::Io(io) => Error::Io(io.to_string()),
            other => Error::InvalidData(other.to_string()),
        }
    }
}
