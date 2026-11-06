//! `opennotes-server` command line: `serve` (default), `invite`, `quota`, `accounts`,
//! `delete-account`, `backup`, `healthcheck`.
//! Configuration comes from `OPENNOTES_*` environment variables (see `config.rs`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use opennotes_server::config::{Config, parse_size};
use opennotes_server::storage::{SqliteStorage, Storage};
use opennotes_server::{api, blobs};

#[derive(Parser)]
#[command(name = "opennotes-server", version = opennotes_version::VERSION, about = "Open Notes sync server")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the server (default).
    Serve,
    /// Create an invite code for a new account.
    Invite {
        /// Days until the code expires.
        #[arg(long, default_value_t = api::DEFAULT_INVITE_DAYS)]
        days: u32,
    },
    /// Show or set an account's storage limit (spec/SYNC.md, "Storage and quotas").
    Quota {
        username: String,
        /// A size like 500M or 5G, `none` (no limit) or `default` (the server's default,
        /// OPENNOTES_DEFAULT_QUOTA). Without it, shows the current limit and usage.
        limit: Option<String>,
    },
    /// List all accounts with their storage use and limit, devices and last activity.
    Accounts,
    /// Delete an account for good: its devices, notes and files on the server. The devices
    /// keep their notes and stop syncing.
    DeleteAccount {
        username: String,
        /// Don't ask for confirmation.
        #[arg(long)]
        yes: bool,
    },
    /// Write a consistent copy of the database and all blobs into a new directory.
    Backup { target: PathBuf },
    /// Exit 0 if the local server answers /healthz (for container health checks).
    Healthcheck,
}

fn main() -> ExitCode {
    let filter = std::env::var("OPENNOTES_LOG").unwrap_or_else(|_| "info".into());
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::new(filter))
        .with_ansi(std::io::IsTerminal::is_terminal(&std::io::stdout()))
        .init();
    let cli = Cli::parse();
    let config = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("configuration error: {e}");
            return ExitCode::from(2);
        }
    };
    let result = match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(config),
        Command::Invite { days } => invite(&config, days),
        Command::Quota { username, limit } => quota(&config, &username, limit.as_deref()),
        Command::Accounts => accounts(&config),
        Command::DeleteAccount { username, yes } => delete_account(&config, &username, yes),
        Command::Backup { target } => backup(&config, &target),
        Command::Healthcheck => healthcheck(&config),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn serve(config: Config) -> Result<(), String> {
    let runtime = tokio::runtime::Runtime::new().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let listener = tokio::net::TcpListener::bind(config.listen)
            .await
            .map_err(|e| format!("cannot listen on {}: {e}", config.listen))?;
        opennotes_server::serve(config, listener, shutdown_signal()).await
    })
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {},
            _ = term.recv() => {},
        }
    }
    #[cfg(not(unix))]
    let _ = ctrl_c.await;
    tracing::info!("shutting down");
}

fn invite(config: &Config, days: u32) -> Result<(), String> {
    let storage = SqliteStorage::open(&config.database_path).map_err(|e| e.to_string())?;
    let invite = api::create_invite_code(&storage, None, days).map_err(|e| e.to_string())?;
    println!("{}", invite.code);
    let server = config.public_url.as_deref().unwrap_or("this server");
    eprintln!(
        "Invite for {server}, valid for {} day(s).",
        days.clamp(1, 365)
    );
    Ok(())
}

fn quota(config: &Config, username: &str, limit: Option<&str>) -> Result<(), String> {
    let storage = SqliteStorage::open(&config.database_path).map_err(|e| e.to_string())?;
    let username = username.trim().to_lowercase();
    if let Some(limit) = limit {
        let quota = match limit.trim() {
            "default" => None,
            other => Some(parse_size(other)?),
        };
        if !storage
            .set_quota(&username, quota)
            .map_err(|e| e.to_string())?
        {
            return Err(format!("no account '{username}'"));
        }
    }
    let account = storage
        .account_by_username(&username)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no account '{username}'"))?;
    let own = storage.quota(&account.id).map_err(|e| e.to_string())?;
    let usage = storage.usage(&account.id).map_err(|e| e.to_string())?;
    let size = |bytes: Option<u64>| bytes.map_or_else(|| "no limit".to_owned(), human);
    let limit = match own {
        Some(own) => size(own),
        None => format!("{} (server default)", size(config.default_quota)),
    };
    println!("{username}: limit {limit}");
    println!(
        "used {} – text {} ({} records, {} of them notes), images and files {} ({} blobs)",
        human(usage.bytes.total()),
        human(usage.bytes.records),
        usage.count.records,
        usage.count.notes.unwrap_or(0),
        human(usage.bytes.blobs),
        usage.count.blobs
    );
    Ok(())
}

/// The effective limit: the account's own, or the server default.
fn limit_of(config: &Config, own: Option<Option<u64>>) -> Option<u64> {
    own.unwrap_or(config.default_quota)
}

/// Bytes, short, in binary units: "315 MiB", "4.2 GiB", "980 KiB".
fn short(bytes: u64) -> String {
    let units = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 100.0 || value.fract() < 0.05 {
        format!("{value:.0} {}", units[unit])
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

/// "today", "yesterday", "12 days ago".
fn ago(then: i64, now: i64) -> String {
    match (now - then).max(0) / 86_400_000 {
        0 => "today".into(),
        1 => "yesterday".into(),
        days => format!("{days} days ago"),
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn accounts(config: &Config) -> Result<(), String> {
    let storage = SqliteStorage::open(&config.database_path).map_err(|e| e.to_string())?;
    let err = |e: opennotes_server::storage::StorageError| e.to_string();
    let now = now_ms();
    let mut rows = vec![[
        "USERNAME".to_owned(),
        "USED / LIMIT".to_owned(),
        "DEVICES".to_owned(),
        "LAST SEEN".to_owned(),
        String::new(),
    ]];
    let (mut total, mut count) = (0, 0);
    for account in storage.accounts().map_err(err)? {
        let used = storage.usage(&account.id).map_err(err)?.bytes.total();
        let limit = limit_of(config, storage.quota(&account.id).map_err(err)?);
        let devices = storage.devices(&account.id).map_err(err)?;
        let usage = match limit {
            Some(limit) if limit > 0 => format!(
                "{} / {} ({}%)",
                short(used),
                short(limit),
                used * 100 / limit
            ),
            Some(_) => format!("{} / 0 B", short(used)),
            None => format!("{} / no limit", short(used)),
        };
        let last_seen = devices
            .iter()
            .map(|d| d.last_seen_at)
            .max()
            .map_or_else(|| "never".to_owned(), |t| ago(t, now));
        let mut notes = Vec::new();
        if account.server_admin {
            notes.push("server admin".to_owned());
        }
        if let Some(left) = account.left_at {
            notes.push(format!(
                "left the server {}, deleted after {} days",
                ago(left, now),
                opennotes_server::storage::LEFT_ACCOUNT_DAYS
            ));
        }
        rows.push([
            account.username,
            usage,
            devices.len().to_string(),
            last_seen,
            notes.join(", "),
        ]);
        total += used;
        count += 1;
    }
    let widths: Vec<usize> = (0..4)
        .map(|i| rows.iter().map(|r| r[i].chars().count()).max().unwrap_or(0))
        .collect();
    for row in &rows {
        let mut line = String::new();
        for (i, width) in widths.iter().enumerate() {
            line.push_str(&format!("{:<width$}  ", row[i]));
        }
        line.push_str(&row[4]);
        println!("{}", line.trim_end());
    }
    let accounts = if count == 1 { "account" } else { "accounts" };
    println!("{count} {accounts}, {} in total", short(total));
    Ok(())
}

fn delete_account(config: &Config, username: &str, yes: bool) -> Result<(), String> {
    let storage = SqliteStorage::open(&config.database_path).map_err(|e| e.to_string())?;
    let err = |e: opennotes_server::storage::StorageError| e.to_string();
    let username = username.trim().to_lowercase();
    let account = storage
        .account_by_username(&username)
        .map_err(err)?
        .ok_or_else(|| format!("no account '{username}'"))?;
    let usage = storage.usage(&account.id).map_err(err)?;
    let devices = storage.devices(&account.id).map_err(err)?;
    println!(
        "Account '{username}': {} ({}), {} notes, {} of text and files on the server.",
        match devices.len() {
            1 => "1 device".to_owned(),
            n => format!("{n} devices"),
        },
        devices
            .iter()
            .map(|d| d.name.as_str())
            .collect::<Vec<_>>()
            .join(", "),
        usage.count.notes.unwrap_or(0),
        short(usage.bytes.total())
    );
    println!(
        "Deleting it removes all of this from the server for good. The devices keep their notes \
         and stop syncing."
    );
    if account.server_admin {
        println!("This is the server admin account (it can create invites in the app).");
    }
    if !yes {
        if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
            return Err("not deleted: add --yes to delete without asking".into());
        }
        print!("Type the username to delete it: ");
        std::io::Write::flush(&mut std::io::stdout()).map_err(|e| e.to_string())?;
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        if answer.trim().to_lowercase() != username {
            return Err("not deleted".into());
        }
    }
    if !storage.delete_account(&account.id).map_err(err)? {
        return Err(format!("no account '{username}'"));
    }
    let blobs = blobs::FileBlobStore::new(&config.blob_dir).map_err(|e| e.to_string())?;
    blobs
        .delete_account(&account.id)
        .map_err(|e| format!("account deleted, but not all of its files: {e}"))?;
    println!("Deleted '{username}'.");
    Ok(())
}

/// Bytes in binary units, e.g. "1.5 GiB".
fn human(bytes: u64) -> String {
    let units = ["bytes", "KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else {
        format!("{value:.1} {}", units[unit])
    }
}

fn backup(config: &Config, target: &std::path::Path) -> Result<(), String> {
    if target.exists() {
        return Err(format!("{} exists already", target.display()));
    }
    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let storage = SqliteStorage::open(&config.database_path).map_err(|e| e.to_string())?;
    storage
        .backup(&target.join("opennotes.db"))
        .map_err(|e| e.to_string())?;
    let blobs = blobs::FileBlobStore::new(&config.blob_dir).map_err(|e| e.to_string())?;
    let count = blobs
        .copy_all(&target.join("blobs"))
        .map_err(|e| e.to_string())?;
    eprintln!("Backup written to {} ({count} blobs).", target.display());
    Ok(())
}

fn healthcheck(config: &Config) -> Result<(), String> {
    use std::io::{Read, Write};
    let port = config.listen.port();
    let mut stream =
        std::net::TcpStream::connect(("127.0.0.1", port)).map_err(|e| e.to_string())?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .map_err(|e| e.to_string())?;
    stream
        .write_all(b"GET /healthz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .map_err(|e| e.to_string())?;
    let mut response = String::new();
    let _ = stream.read_to_string(&mut response);
    if response.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err(format!(
            "unhealthy: {}",
            response.lines().next().unwrap_or("no answer")
        ))
    }
}
