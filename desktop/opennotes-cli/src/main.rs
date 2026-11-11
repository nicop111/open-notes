//! `opennotes` – the notes of this computer on the command line, for scripts and AI agents.
//! Opens the desktop app's encrypted data with the key from the system keyring (never creates
//! data). `opennotes mcp` serves the same operations as MCP tools over stdio.

use std::io::{IsTerminal, Read};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use opennotes_app::{AppPaths, Startup, SystemKeyStore};
use opennotes_cli::{Notes, mcp};
use serde_json::Value;

#[derive(Parser)]
#[command(
    name = "opennotes",
    version = opennotes_version::VERSION,
    about = "Read and write the notes of Open Notes on this computer (for scripts and AI agents)",
    after_help = "Notes are given by id or title (exact, or the start of one title). Text to write \
                  is simple Markdown, from --text or standard input. The desktop app shows changes \
                  when it reloads the list and syncs them with its next pass."
)]
struct Cli {
    /// Print JSON instead of text.
    #[arg(long, global = true)]
    json: bool,
    /// Refuse every change (for agents that should only read).
    #[arg(long, global = true, env = "OPENNOTES_READ_ONLY")]
    read_only: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Search notes and clipboard (every word must start a word).
    Search { query: Vec<String> },
    /// List notes, pinned first, then the most recently edited.
    List {
        /// Only this folder (name, path like "Work/Projects", or "Notes").
        #[arg(long)]
        folder: Option<String>,
        #[arg(long)]
        limit: Option<usize>,
    },
    /// Print a note as Markdown.
    Show { note: String },
    /// List the folders.
    Folders,
    /// List the clipboard clips.
    Clips,
    /// Create a note (the first line is the title unless --title is given).
    Create {
        #[arg(long)]
        title: Option<String>,
        #[arg(long)]
        folder: Option<String>,
        /// The text (default: standard input).
        #[arg(long)]
        text: Option<String>,
    },
    /// Add text at the end of a note.
    Append {
        note: String,
        #[arg(long)]
        text: Option<String>,
    },
    /// Replace a note's whole content (images, tables and files in it are dropped).
    Replace {
        note: String,
        #[arg(long)]
        text: Option<String>,
    },
    /// Move a note to Recently Deleted.
    Trash { note: String },
    /// Pin text to the clipboard.
    Clip { text: Vec<String> },
    /// Serve the notes as MCP tools over stdin/stdout (for agents).
    Mcp,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut session = match open() {
        Ok(session) => session,
        Err(e) => {
            eprintln!("opennotes: {e}");
            return ExitCode::from(2);
        }
    };
    if let Command::Mcp = cli.command {
        mcp::serve(cli.read_only, &mut session.store);
        return ExitCode::SUCCESS;
    }
    let mut notes = Notes::new(&mut session.store, cli.read_only);
    let result = run(&mut notes, cli.command);
    match result {
        Ok(value) => {
            if cli.json {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).unwrap_or_default()
                );
            } else {
                print_text(&value);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("opennotes: {e}");
            ExitCode::FAILURE
        }
    }
}

fn open() -> Result<opennotes_app::Session, String> {
    let paths = AppPaths::system().map_err(|e| e.to_string())?;
    if !paths.database_exists() {
        return Err("no notes on this computer yet – start Open Notes once first".into());
    }
    match opennotes_app::start(&paths, &SystemKeyStore::new()).map_err(|e| e.to_string())? {
        Startup::Ready(session) => Ok(session),
        Startup::KeyLost => Err("the keyring has no key for the notes on this computer".into()),
    }
}

fn input(text: Option<String>) -> Result<String, opennotes_cli::Error> {
    if let Some(text) = text {
        return Ok(text);
    }
    if std::io::stdin().is_terminal() {
        eprintln!("Type the text, then Ctrl+D:");
    }
    let mut text = String::new();
    std::io::stdin()
        .read_to_string(&mut text)
        .map_err(|e| opennotes_cli::Error::Invalid(e.to_string()))?;
    Ok(text)
}

fn run(notes: &mut Notes, command: Command) -> opennotes_cli::Result<Value> {
    match command {
        Command::Search { query } => notes.search(&query.join(" ")),
        Command::List { folder, limit } => notes.list(folder.as_deref(), limit),
        Command::Show { note } => notes.read(&note),
        Command::Folders => notes.folders(),
        Command::Clips => notes.clips(),
        Command::Create {
            title,
            folder,
            text,
        } => notes.create(&input(text)?, title.as_deref(), folder.as_deref()),
        Command::Append { note, text } => notes.append(&note, &input(text)?),
        Command::Replace { note, text } => notes.replace(&note, &input(text)?),
        Command::Trash { note } => notes.trash(&note),
        Command::Clip { text } => notes.add_clip(&text.join(" ")),
        Command::Mcp => unreachable!("handled in main"),
    }
}

/// Human readable output of an operation's JSON.
fn print_text(value: &Value) {
    let s = |v: &Value, key: &str| v.get(key).and_then(Value::as_str).unwrap_or("").to_owned();
    if let Some(markdown) = value.get("markdown").and_then(Value::as_str) {
        println!("{markdown}");
        eprintln!(
            "— {} · {} · edited {}",
            s(value, "id"),
            s(value, "folder"),
            s(value, "updated")
        );
        return;
    }
    let plain = |snippet: String| snippet.replace(['⟦', '⟧'], "").replace('\n', " ");
    if let Some(list) = value.get("notes").and_then(Value::as_array) {
        for n in list {
            let matches = n.get("matches").and_then(Value::as_u64).unwrap_or(0);
            let detail = match n.get("snippet") {
                Some(_) => plain(s(n, "snippet")),
                None => s(n, "preview"),
            };
            println!(
                "{}  {}{}  [{}]\n    {}",
                s(n, "id"),
                if s(n, "title").is_empty() {
                    "New Note".into()
                } else {
                    s(n, "title")
                },
                if matches > 1 {
                    format!("  ({matches} matches)")
                } else {
                    String::new()
                },
                s(n, "folder"),
                detail,
            );
        }
    }
    if let Some(list) = value.get("clips").and_then(Value::as_array) {
        if !list.is_empty() && value.get("notes").is_some() {
            println!("Clipboard:");
        }
        for c in list {
            let text = match c.get("snippet") {
                Some(_) => plain(s(c, "snippet")),
                None => s(c, "file").to_owned() + &s(c, "text"),
            };
            println!("{}  {}  (until {})", s(c, "id"), text, s(c, "expiresAt"));
        }
    }
    if let Some(list) = value.get("folders").and_then(Value::as_array) {
        for f in list {
            println!(
                "{}  ({} notes)",
                s(f, "path"),
                f.get("notes").and_then(Value::as_u64).unwrap_or(0)
            );
        }
    }
    if value.get("trashed").is_some() {
        println!("Moved {} to Recently Deleted", s(value, "id"));
    } else if value.get("expiresAt").is_some() && value.get("clips").is_none() {
        println!("Pinned to the clipboard until {}", s(value, "expiresAt"));
    }
}
