//! Update check against the GitHub releases of Open Notes (decision 0023).
//!
//! Releases are tagged with the build version `v<commit date>-<hash>` (decision 0020) and carry
//! one file per platform, named `open-notes-<version>-<platform>.<ext>`. The apps ask
//! [`check`] at most once a day; it fetches the latest release and answers whether it is newer
//! than the running build and which file to download. Nothing about the user is sent – only
//! GitHub's usual request data (IP address, a generic user agent).

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

/// The repository's latest published release (drafts and pre-releases are left out by GitHub).
pub const LATEST_RELEASE_URL: &str =
    "https://api.github.com/repos/nicop111/open-notes/releases/latest";
/// All releases, for a link when no release page is known.
pub const RELEASES_PAGE: &str = "https://github.com/nicop111/open-notes/releases";

#[derive(Debug)]
pub enum Error {
    Network(String),
    /// GitHub answered with something that isn't a release.
    InvalidResponse(String),
    Io(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Network(e) => write!(f, "cannot reach GitHub: {e}"),
            Error::InvalidResponse(e) => write!(f, "unexpected answer from GitHub: {e}"),
            Error::Io(e) => write!(f, "i/o error: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Where a build runs; picks the release file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Platform {
    Android,
    LinuxDebian,
    Windows,
}

impl Platform {
    /// The platform's part of release file names (`open-notes-<version>-android.apk`).
    pub fn file_tag(self) -> &'static str {
        match self {
            Platform::Android => "android",
            Platform::LinuxDebian => "linux-debian",
            Platform::Windows => "windows",
        }
    }

    /// Extensions of the platform's files; releases before decision 0023 have only these.
    fn extensions(self) -> &'static [&'static str] {
        match self {
            Platform::Android => &[".apk"],
            Platform::LinuxDebian => &[".deb"],
            Platform::Windows => &[".exe", ".msi", ".zip"],
        }
    }

    /// `android`, `linux-debian`, `windows`.
    pub fn from_name(name: &str) -> Option<Platform> {
        [Platform::Android, Platform::LinuxDebian, Platform::Windows]
            .into_iter()
            .find(|p| p.file_tag() == name)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// The version, e.g. `v20261111-eee4a84`.
    pub tag: String,
    /// The release page on GitHub.
    pub page_url: String,
    /// Its description (Markdown).
    pub notes: String,
    /// When it was published, in minutes since 1970 (UTC).
    pub published_minutes: Option<i64>,
    pub assets: Vec<Asset>,
}

/// A newer release than the running build.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Update {
    pub version: String,
    pub page_url: String,
    pub notes: String,
    /// The file for this platform, if the release has one.
    pub asset: Option<Asset>,
}

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GithubAsset>,
}

#[derive(Deserialize)]
struct GithubAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Reads GitHub's release JSON (`GET /repos/{owner}/{repo}/releases/latest`).
pub fn parse_release(json: &str) -> Result<Release> {
    let r: GithubRelease =
        serde_json::from_str(json).map_err(|e| Error::InvalidResponse(e.to_string()))?;
    if r.draft || r.prerelease {
        return Err(Error::InvalidResponse("not a published release".into()));
    }
    Ok(Release {
        tag: r.tag_name,
        page_url: r.html_url,
        notes: r.body.unwrap_or_default(),
        published_minutes: r.published_at.as_deref().and_then(rfc3339_minutes),
        assets: r
            .assets
            .into_iter()
            .map(|a| Asset {
                name: a.name,
                download_url: a.browser_download_url,
                size: a.size,
            })
            .collect(),
    })
}

/// `v<YYYYMMDD>-<7 hex>` → (date, hash). Builds with changes (`-dirty`), `unknown` and other
/// strings are not release versions.
fn parse_version(version: &str) -> Option<(u32, &str)> {
    let rest = version.strip_prefix('v')?;
    let (date, hash) = rest.split_once('-')?;
    let valid = date.len() == 8
        && date.bytes().all(|b| b.is_ascii_digit())
        && hash.len() == 7
        && hash.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid {
        return None;
    }
    Some((date.parse().ok()?, hash))
}

/// Whether `release` is newer than the running build `current` (its version string and the
/// time of its commit in minutes since 1970, if known). Builds that are not release versions
/// (`-dirty`, `unknown`) never are offered an update. Two releases on the same day: the later
/// one is newer if it was published after the running build's commit.
pub fn is_newer(current: &str, current_commit_minutes: Option<i64>, release: &Release) -> bool {
    let (Some((current_date, current_hash)), Some((date, hash))) =
        (parse_version(current), parse_version(&release.tag))
    else {
        return false;
    };
    if hash == current_hash {
        return false;
    }
    match date.cmp(&current_date) {
        std::cmp::Ordering::Greater => true,
        std::cmp::Ordering::Less => false,
        std::cmp::Ordering::Equal => match (release.published_minutes, current_commit_minutes) {
            (Some(published), Some(commit)) if commit > 0 => published > commit,
            _ => false,
        },
    }
}

/// The release's file for `platform`: `…-<platform>.<ext>` first, else (older releases) the
/// only file with the platform's extension.
pub fn asset_for(release: &Release, platform: Platform) -> Option<&Asset> {
    let exts = platform.extensions();
    let has_ext = |a: &&Asset| exts.iter().any(|e| a.name.ends_with(e));
    let tag = format!("-{}", platform.file_tag());
    // In the order of the platform's extensions (the Windows installer before the zip).
    exts.iter()
        .find_map(|ext| {
            release
                .assets
                .iter()
                .find(|a| a.name.ends_with(ext) && a.name.contains(&tag))
        })
        .or_else(|| {
            let mut candidates = release.assets.iter().filter(has_ext);
            match (candidates.next(), candidates.next()) {
                (Some(only), None) => Some(only),
                _ => None,
            }
        })
}

/// The update `release` offers the running build, if it is newer.
pub fn update_from(
    release: Release,
    platform: Platform,
    current: &str,
    current_commit_minutes: Option<i64>,
) -> Option<Update> {
    if !is_newer(current, current_commit_minutes, &release) {
        return None;
    }
    let asset = asset_for(&release, platform).cloned();
    Some(Update {
        version: release.tag,
        page_url: release.page_url,
        notes: release.notes,
        asset,
    })
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(timeout))
        // GitHub requires a user agent; a generic one, nothing about the device.
        .user_agent("open-notes-update-check")
        .build()
        .into()
}

/// Fetches the latest release from GitHub.
pub fn fetch_latest() -> Result<Release> {
    let mut response = agent(Duration::from_secs(30))
        .get(LATEST_RELEASE_URL)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| Error::Network(e.to_string()))?;
    let json = response
        .body_mut()
        .read_to_string()
        .map_err(|e| Error::Network(e.to_string()))?;
    parse_release(&json)
}

/// Fetches the latest release and returns it if it is newer than the running build.
pub fn check(
    platform: Platform,
    current: &str,
    current_commit_minutes: Option<i64>,
) -> Result<Option<Update>> {
    Ok(update_from(
        fetch_latest()?,
        platform,
        current,
        current_commit_minutes,
    ))
}

/// Downloads a release file to `dest` (written to a temporary file next to it first, so a
/// broken download never looks complete).
pub fn download(url: &str, dest: &Path) -> Result<()> {
    if !url.starts_with("https://github.com/")
        && !url.starts_with("https://objects.githubusercontent.com/")
    {
        return Err(Error::InvalidResponse(format!(
            "not a GitHub download: {url}"
        )));
    }
    let mut response = agent(Duration::from_secs(600))
        .get(url)
        .call()
        .map_err(|e| Error::Network(e.to_string()))?;
    let partial = dest.with_extension("part");
    let io = |e: std::io::Error| Error::Io(e.to_string());
    let mut file = std::fs::File::create(&partial).map_err(io)?;
    let mut reader = response.body_mut().with_config().limit(1 << 30).reader();
    std::io::copy(&mut reader, &mut file).map_err(|e| Error::Network(e.to_string()))?;
    file.flush().map_err(io)?;
    file.sync_all().map_err(io)?;
    std::fs::rename(&partial, dest).map_err(io)?;
    Ok(())
}

/// `2026-11-11T23:04:24Z` → minutes since 1970 (UTC). GitHub always sends UTC with `Z`.
fn rfc3339_minutes(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    if b.len() < 17 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| s.get(r)?.parse::<i64>().ok();
    let (y, m, d, h, min) = (
        num(0..4)?,
        num(5..7)?,
        num(8..10)?,
        num(11..13)?,
        num(14..16)?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || h > 23 || min > 59 {
        return None;
    }
    Some((days_from_civil(y, m, d) * 24 + h) * 60 + min)
}

/// Days since 1970-01-01 of a proleptic Gregorian date (Howard Hinnant's algorithm).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(tag: &str, published: &str, assets: &[&str]) -> Release {
        Release {
            tag: tag.into(),
            page_url: format!("https://github.com/nicop111/open-notes/releases/tag/{tag}"),
            notes: String::new(),
            published_minutes: rfc3339_minutes(published),
            assets: assets
                .iter()
                .map(|n| Asset {
                    name: (*n).into(),
                    download_url: format!(
                        "https://github.com/nicop111/open-notes/releases/download/{tag}/{n}"
                    ),
                    size: 1,
                })
                .collect(),
        }
    }

    #[test]
    fn newer_by_date_and_same_day_by_publish_time() {
        let r = release("v20261111-eee4a84", "2026-11-11T23:04:24Z", &[]);
        assert!(is_newer("v20261108-6a4e9fe", None, &r));
        assert!(!is_newer("v20261201-d07e5ab", None, &r));
        assert!(!is_newer("v20261111-eee4a84", None, &r), "same release");
        // Same day: published after this build's commit → newer; before → not; unknown → not.
        let commit = rfc3339_minutes("2026-11-11T10:00:00Z");
        assert!(is_newer("v20261111-aaaaaaa", commit, &r));
        let late = rfc3339_minutes("2026-11-11T23:30:00Z");
        assert!(!is_newer("v20261111-aaaaaaa", late, &r));
        assert!(!is_newer("v20261111-aaaaaaa", None, &r));
    }

    #[test]
    fn builds_that_are_no_release_get_no_update() {
        let r = release("v20261111-eee4a84", "2026-11-11T23:04:24Z", &[]);
        assert!(!is_newer("v20261101-adecb1a-dirty", None, &r));
        assert!(!is_newer("unknown", None, &r));
        let odd = release("nightly", "2026-11-11T23:04:24Z", &[]);
        assert!(!is_newer("v20261101-adecb1a", None, &odd));
    }

    #[test]
    fn picks_the_platform_file() {
        let v = "v20261201-1234567";
        let r = release(
            v,
            "2026-12-01T20:00:00Z",
            &[
                "open-notes-v20261201-1234567-android.apk",
                "open-notes-v20261201-1234567-linux-debian-amd64.deb",
                "open-notes-server-v20261201-1234567-docker-amd64.tar.gz",
            ],
        );
        assert_eq!(
            asset_for(&r, Platform::Android).unwrap().name,
            "open-notes-v20261201-1234567-android.apk"
        );
        assert_eq!(
            asset_for(&r, Platform::LinuxDebian).unwrap().name,
            "open-notes-v20261201-1234567-linux-debian-amd64.deb"
        );
        assert_eq!(asset_for(&r, Platform::Windows), None);
        let win = release(
            v,
            "2026-12-01T20:00:00Z",
            &["open-notes-v20261201-1234567-windows-x64.zip", "open-notes-v20261201-1234567-windows-x64-setup.exe"],
        );
        assert_eq!(asset_for(&win, Platform::Windows).unwrap().name, "open-notes-v20261201-1234567-windows-x64-setup.exe");
        // Releases before the platform names: the only file with the extension.
        let old = release(
            "v20261111-eee4a84",
            "2026-11-11T23:04:24Z",
            &["open-notes-v20261111-eee4a84-release.apk"],
        );
        assert!(asset_for(&old, Platform::Android).is_some());
    }

    #[test]
    fn parses_github_json() {
        let json = r#"{"tag_name":"v20261111-eee4a84","html_url":"https://github.com/nicop111/open-notes/releases/tag/v20261111-eee4a84",
            "body":"Notes","draft":false,"prerelease":false,"published_at":"2026-11-11T23:04:24Z",
            "assets":[{"name":"a.apk","browser_download_url":"https://github.com/x/a.apk","size":5,"extra":1}],"unknown":true}"#;
        let r = parse_release(json).unwrap();
        assert_eq!(r.tag, "v20261111-eee4a84");
        assert_eq!(r.assets.len(), 1);
        assert_eq!(r.published_minutes, Some(29_907_304));
        assert!(parse_release(r#"{"message":"Not Found"}"#).is_err());
    }

    #[test]
    fn rfc3339() {
        assert_eq!(rfc3339_minutes("1970-01-01T00:01:00Z"), Some(1));
        assert_eq!(rfc3339_minutes("2000-03-01T00:00:00Z"), Some(11_017 * 1440));
        assert_eq!(rfc3339_minutes("garbage"), None);
    }
}
