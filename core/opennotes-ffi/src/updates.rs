//! Update check against the GitHub releases (core `opennotes-updates`, decision 0023).

use opennotes_updates as updates;

use crate::CoreError;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct UpdateInfo {
    /// The new version, e.g. `v20261201-d07e5ab`.
    pub version: String,
    /// The release page on GitHub.
    pub page_url: String,
    /// The release description (Markdown).
    pub notes: String,
    /// The platform's file, if the release has one.
    pub file_name: Option<String>,
    pub download_url: Option<String>,
    pub size: u64,
}

fn error(e: updates::Error) -> CoreError {
    match e {
        updates::Error::Io(details) => CoreError::Io { details },
        other => CoreError::Unsupported {
            details: other.to_string(),
        },
    }
}

/// Asks GitHub for the latest release; `Some` if it is newer than the running build
/// (`version`, and the commit time in minutes since 1970 – Android's versionCode – or 0).
/// `platform`: `android`, `linux-debian` or `windows`. Blocking network call.
#[uniffi::export]
pub fn update_check(
    platform: String,
    version: String,
    commit_minutes: i64,
) -> Result<Option<UpdateInfo>, CoreError> {
    let platform =
        updates::Platform::from_name(&platform).ok_or_else(|| CoreError::InvalidData {
            details: format!("unknown platform {platform}"),
        })?;
    let commit = (commit_minutes > 0).then_some(commit_minutes);
    let update = updates::check(platform, &version, commit).map_err(error)?;
    Ok(update.map(|u| UpdateInfo {
        version: u.version,
        page_url: u.page_url,
        notes: u.notes,
        size: u.asset.as_ref().map_or(0, |a| a.size),
        file_name: u.asset.as_ref().map(|a| a.name.clone()),
        download_url: u.asset.map(|a| a.download_url),
    }))
}

/// Downloads a release file from GitHub to `path`. Blocking network call.
#[uniffi::export]
pub fn update_download(url: String, path: String) -> Result<(), CoreError> {
    updates::download(&url, std::path::Path::new(&path)).map_err(error)
}
