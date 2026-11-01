//! `opennotes-server` command line: `serve` (default), `invite`, `quota`, `backup`,
//! `healthcheck`.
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
        if !storage.set_quota(&username, quota).map_err(|e| e.to_string())? {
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
