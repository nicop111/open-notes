//! The version of this build: `v<commit date>-<commit hash>[-dirty]`, e.g. `v20261101-adecb1a`
//! (scripts/version.sh, decision 0020). The Cargo package versions are not used for releases.

/// "unknown" outside a git checkout unless `$OPENNOTES_VERSION` was set at build time.
pub const VERSION: &str = env!("OPENNOTES_VERSION");
