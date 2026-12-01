//! The version of this build: `v<commit date>-<commit hash>[-dirty]`, e.g. `v20261101-adecb1a`
//! (scripts/version.sh, decision 0020). The Cargo package versions are not used for releases.

/// "unknown" outside a git checkout unless `$OPENNOTES_VERSION` was set at build time.
pub const VERSION: &str = env!("OPENNOTES_VERSION");

/// Time of the build's commit in minutes since 1970 (Android's versionCode; 0 if unknown).
pub const COMMIT_MINUTES: &str = env!("OPENNOTES_COMMIT_MINUTES");

/// [`COMMIT_MINUTES`] as a number, `None` if unknown.
pub fn commit_minutes() -> Option<i64> {
    COMMIT_MINUTES.parse().ok().filter(|m| *m > 0)
}
