//! Asks GitHub for the latest release as a given build would:
//! `cargo run -p opennotes-updates --example check -- [version] [platform]`
//! (defaults: an old version, `android`).

fn main() {
    let mut args = std::env::args().skip(1);
    let version = args.next().unwrap_or_else(|| "v20260101-0000000".into());
    let platform = args.next().unwrap_or_else(|| "android".into());
    let platform = opennotes_updates::Platform::from_name(&platform)
        .expect("android, linux-debian or windows");
    match opennotes_updates::check(platform, &version, None) {
        Ok(Some(update)) => println!(
            "update: {} ({}), file: {:?}",
            update.version,
            update.page_url,
            update.asset.map(|a| a.name)
        ),
        Ok(None) => println!("up to date"),
        Err(e) => println!("error: {e}"),
    }
}
