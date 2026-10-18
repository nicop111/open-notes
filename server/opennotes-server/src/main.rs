//! `opennotes-server` command line: `serve` (default), `invite`, `backup`, `healthcheck`.
//! Configuration comes from `OPENNOTES_*` environment variables (see `config.rs`).

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use opennotes_server::config::Config;
use opennotes_server::storage::{SqliteStorage, Storage};
use opennotes_server::{api, blobs};

#[derive(Parser)]
#[command(name = "opennotes-server", version, about = "Open Notes sync server")]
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
