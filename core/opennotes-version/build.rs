//! Runs scripts/version.sh, the one definition of the version of every Open Notes build.

fn main() {
    // A new commit, a commit switch or edits (for "-dirty") change the version.
    for path in [
        "../../.git/HEAD",
        "../../.git/index",
        "../../.git/refs",
        "../../scripts/version.sh",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    println!("cargo:rerun-if-env-changed=OPENNOTES_VERSION");
    let version = std::process::Command::new("sh")
        .arg("../../scripts/version.sh")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=OPENNOTES_VERSION={version}");
    println!("cargo:rerun-if-env-changed=OPENNOTES_VERSION_CODE");
    let minutes = std::process::Command::new("sh")
        .args(["../../scripts/version.sh", "code"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| String::from_utf8(o.stdout).ok())
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or(0);
    println!("cargo:rustc-env=OPENNOTES_COMMIT_MINUTES={minutes}");
}
