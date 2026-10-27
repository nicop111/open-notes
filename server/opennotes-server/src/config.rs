//! Server configuration from environment variables (spec/SYNC.md, "Packaging").

use std::net::SocketAddr;
use std::path::PathBuf;

use opennotes_sync::keys::KdfParams;
use opennotes_sync::protocol::registration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Registration {
    Open,
    Invite,
    Closed,
}

impl Registration {
    pub fn parse(value: &str) -> Result<Registration, String> {
        match value.trim().to_ascii_lowercase().as_str() {
            registration::OPEN => Ok(Registration::Open),
            registration::INVITE => Ok(Registration::Invite),
            registration::CLOSED => Ok(Registration::Closed),
            other => Err(format!(
                "OPENNOTES_REGISTRATION must be open, invite or closed, not '{other}'"
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Registration::Open => registration::OPEN,
            Registration::Invite => registration::INVITE,
            Registration::Closed => registration::CLOSED,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Config {
    pub listen: SocketAddr,
    pub database_path: PathBuf,
    pub blob_dir: PathBuf,
    pub public_url: Option<String>,
    pub registration: Registration,
    pub max_blob_bytes: u64,
    /// Weakest Argon2id parameters accepted for uploaded account keys.
    pub min_kdf: KdfParams,
    /// Argon2id cost of the server-side hash of auth keys.
    pub auth_hash: KdfParams,
    /// Storage limit of accounts without their own (`opennotes-server quota`); `None` = none.
    pub default_quota: Option<u64>,
}

pub const DEFAULT_MAX_BLOB_BYTES: u64 = 100 * 1024 * 1024;

/// Server-side hash of auth keys. The auth key is already the output of a slow KDF, so this only
/// has to make a stolen database useless for logging in; kept moderate for small servers.
pub const AUTH_HASH_PARAMS: KdfParams = KdfParams {
    memory_kib: 19 * 1024,
    passes: 2,
    parallelism: 1,
};

impl Config {
    /// Everything below `data_dir` with the defaults (used by tests and as the base for env).
    pub fn with_data_dir(data_dir: impl Into<PathBuf>) -> Config {
        let data_dir = data_dir.into();
        Config {
            listen: "0.0.0.0:8080".parse().unwrap(),
            database_path: data_dir.join("opennotes.db"),
            blob_dir: data_dir.join("blobs"),
            public_url: None,
            registration: Registration::Invite,
            max_blob_bytes: DEFAULT_MAX_BLOB_BYTES,
            min_kdf: KdfParams::MINIMUM,
            auth_hash: AUTH_HASH_PARAMS,
            default_quota: None,
        }
    }

    /// Reads `OPENNOTES_*` variables.
    pub fn from_env() -> Result<Config, String> {
        Self::from_lookup(|name| std::env::var(name).ok())
    }

    pub fn from_lookup(get: impl Fn(&str) -> Option<String>) -> Result<Config, String> {
        let get = |name: &str| get(name).filter(|v| !v.trim().is_empty());
        let data_dir = get("OPENNOTES_DATA_DIR").unwrap_or_else(|| "/data".into());
        let mut config = Config::with_data_dir(&data_dir);
        if let Some(listen) = get("OPENNOTES_LISTEN") {
            config.listen = listen.parse().map_err(|_| {
                format!("OPENNOTES_LISTEN '{listen}' is not an address like 0.0.0.0:8080")
            })?;
        }
        if let Some(url) = get("OPENNOTES_DATABASE_URL") {
            config.database_path = parse_url(&url, "sqlite", "OPENNOTES_DATABASE_URL")?;
        }
        if let Some(url) = get("OPENNOTES_BLOB_STORE") {
            config.blob_dir = parse_url(&url, "file", "OPENNOTES_BLOB_STORE")?;
        }
        config.public_url = get("OPENNOTES_PUBLIC_URL").map(|u| u.trim_end_matches('/').to_owned());
        if let Some(mode) = get("OPENNOTES_REGISTRATION") {
            config.registration = Registration::parse(&mode)?;
        }
        if let Some(max) = get("OPENNOTES_MAX_BLOB_BYTES") {
            config.max_blob_bytes = max
                .trim()
                .parse()
                .map_err(|_| format!("OPENNOTES_MAX_BLOB_BYTES '{max}' is not a number"))?;
        }
        if let Some(quota) = get("OPENNOTES_DEFAULT_QUOTA") {
            config.default_quota = parse_size(&quota)
                .map_err(|e| format!("OPENNOTES_DEFAULT_QUOTA: {e}"))?;
        }
        Ok(config)
    }
}

/// A storage size like `500M`, `5G`, `1.5GiB` or `1048576` (binary units: K = 1024 bytes);
/// `none` or `unlimited` = no limit.
pub fn parse_size(text: &str) -> Result<Option<u64>, String> {
    let text = text.trim().to_ascii_lowercase();
    if text == "none" || text == "unlimited" {
        return Ok(None);
    }
    let digits = text
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(digits);
    let factor: u64 = match unit.trim().trim_end_matches("ib").trim_end_matches('b') {
        "" => 1,
        "k" => 1 << 10,
        "m" => 1 << 20,
        "g" => 1 << 30,
        "t" => 1 << 40,
        _ => return Err(format!("'{text}' is not a size like 500M or 5G")),
    };
    let number: f64 = number
        .parse()
        .map_err(|_| format!("'{text}' is not a size like 500M or 5G"))?;
    Ok(Some((number * factor as f64) as u64))
}

/// `sqlite:///abs/path`, `sqlite://relative/path` or a plain path.
fn parse_url(url: &str, scheme: &str, variable: &str) -> Result<PathBuf, String> {
    let url = url.trim();
    match url.split_once("://") {
        Some((s, path)) if s == scheme && !path.is_empty() => Ok(PathBuf::from(path)),
        Some((s, _)) => Err(format!(
            "{variable}: '{s}://' is not supported yet (only {scheme}://)"
        )),
        None => Ok(PathBuf::from(url)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    #[test]
    fn reads_environment() {
        let env: HashMap<&str, &str> = [
            ("OPENNOTES_DATA_DIR", "/srv/notes"),
            ("OPENNOTES_LISTEN", "127.0.0.1:9000"),
            ("OPENNOTES_REGISTRATION", "Open"),
            ("OPENNOTES_PUBLIC_URL", "https://notes.example.org/"),
            ("OPENNOTES_BLOB_STORE", "file:///mnt/blobs"),
        ]
        .into();
        let config = Config::from_lookup(|k| env.get(k).map(|v| v.to_string())).unwrap();
        assert_eq!(config.listen.to_string(), "127.0.0.1:9000");
        assert_eq!(config.registration, Registration::Open);
        assert_eq!(
            config.database_path,
            PathBuf::from("/srv/notes/opennotes.db")
        );
        assert_eq!(config.blob_dir, PathBuf::from("/mnt/blobs"));
        assert_eq!(
            config.public_url.as_deref(),
            Some("https://notes.example.org")
        );
    }

    #[test]
    fn parses_sizes() {
        assert_eq!(parse_size("1048576"), Ok(Some(1 << 20)));
        assert_eq!(parse_size("500M"), Ok(Some(500 << 20)));
        assert_eq!(parse_size("5 GB"), Ok(Some(5 << 30)));
        assert_eq!(parse_size("1.5GiB"), Ok(Some(3 << 29)));
        assert_eq!(parse_size("none"), Ok(None));
        assert!(parse_size("lots").is_err());
    }

    #[test]
    fn rejects_unsupported_backends() {
        let err = Config::from_lookup(|k| {
            (k == "OPENNOTES_DATABASE_URL").then(|| "postgres://db/notes".to_string())
        })
        .unwrap_err();
        assert!(err.contains("postgres"));
        assert_eq!(
            Config::from_lookup(
                |k| (k == "OPENNOTES_DATABASE_URL").then(|| "sqlite:///d/x.db".into())
            )
            .unwrap()
            .database_path,
            PathBuf::from("/d/x.db")
        );
    }
}
