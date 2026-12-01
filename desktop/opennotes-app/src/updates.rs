//! The desktop's update check (decision 0023): once a day the window asks GitHub for the latest
//! release through the core (`opennotes-updates`); a newer one shows an update icon next to the
//! sync icon with a link to its release page. Installing stays with the user for now.

use std::time::{SystemTime, UNIX_EPOCH};

use opennotes_updates::Platform;
use serde::{Deserialize, Serialize};

use crate::DesktopSettings;

/// Seconds between two checks.
pub const CHECK_INTERVAL_SECS: u64 = 24 * 60 * 60;

/// A newer release, remembered in `settings.json` between starts.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownUpdate {
    /// Its version, e.g. `v20261201-d07e5ab`.
    pub version: String,
    /// The release page on GitHub.
    pub page_url: String,
    /// The version that was running when it was found; another version makes it stale.
    pub found_by: String,
}

/// This build's platform for picking release files.
pub fn platform() -> Platform {
    if cfg!(windows) {
        Platform::Windows
    } else {
        Platform::LinuxDebian
    }
}

/// Builds that are not a release (`-dirty`, `unknown`) get no updates.
pub fn is_release_build() -> bool {
    let v = opennotes_version::VERSION;
    v.len() == 17 && v.starts_with('v') && !v.ends_with("-dirty") && v != "unknown"
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Whether the daily check should run now.
pub fn check_due(prefs: &DesktopSettings) -> bool {
    prefs.update_check
        && is_release_build()
        && now().saturating_sub(prefs.last_update_check) >= CHECK_INTERVAL_SECS
}

/// The remembered update if it still applies to the running version.
pub fn known(prefs: &DesktopSettings) -> Option<&KnownUpdate> {
    prefs
        .known_update
        .as_ref()
        .filter(|u| prefs.update_check && u.found_by == opennotes_version::VERSION)
}

/// Asks GitHub (blocking; run it off the main thread).
pub fn check() -> Result<Option<KnownUpdate>, String> {
    opennotes_updates::check(
        platform(),
        opennotes_version::VERSION,
        opennotes_version::commit_minutes(),
    )
    .map(|update| {
        update.map(|u| KnownUpdate {
            version: u.version,
            page_url: u.page_url,
            found_by: opennotes_version::VERSION.to_owned(),
        })
    })
    .map_err(|e| e.to_string())
}

/// Records the answer of [`check`] in the preferences.
pub fn record(prefs: &mut DesktopSettings, found: Option<KnownUpdate>) {
    prefs.last_update_check = now();
    prefs.known_update = found;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_settings_files_check_for_updates() {
        let prefs: DesktopSettings = serde_json::from_str(r#"{"zoom":1.5,"lanSync":true}"#).unwrap();
        assert!(prefs.update_check);
        assert_eq!(prefs.last_update_check, 0);
        assert!(prefs.known_update.is_none());
        // Nothing new is written while it is unused.
        let json = serde_json::to_string(&DesktopSettings::default()).unwrap();
        assert!(!json.contains("knownUpdate") && !json.contains("lastUpdateCheck"));
    }

    #[test]
    fn a_found_update_is_dropped_when_the_version_changes() {
        let mut prefs = DesktopSettings::default();
        let found = |by: &str| KnownUpdate {
            version: "v20991231-abcdef0".into(),
            page_url: "https://github.com/nicop111/open-notes/releases/tag/v20991231-abcdef0".into(),
            found_by: by.into(),
        };
        record(&mut prefs, Some(found(opennotes_version::VERSION)));
        assert!(known(&prefs).is_some());
        assert!(!check_due(&prefs), "checked just now");
        prefs.known_update = Some(found("v20000101-0000000"));
        assert!(known(&prefs).is_none(), "found by another version");
        prefs.known_update = Some(found(opennotes_version::VERSION));
        prefs.update_check = false;
        assert!(known(&prefs).is_none(), "checks turned off");
    }
}
