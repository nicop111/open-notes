//! `opennotes mcp`: a Model Context Protocol server over stdio (newline-delimited JSON-RPC 2.0),
//! so agents that speak MCP (OpenClaw, Hermes Agent, Claude Code …) get the notes as tools. Each
//! tool is one [`Notes`] operation; results are its JSON as text content. The store connection
//! stays open; every call reads the database anew, so the agent sees what the apps saved.

use std::io::{BufRead, Write};

use opennotes_app::opennotes_store::Store;
use serde_json::{Value, json};

use crate::{Error, Notes};

/// The protocol version answered when the client asks for one this server doesn't know.
const PROTOCOL_VERSION: &str = "2025-06-18";
const KNOWN_VERSIONS: [&str; 3] = ["2024-11-05", "2025-03-26", "2025-06-18"];

/// The tools: name, description, input schema, and whether the tool writes.
fn tools(read_only: bool) -> Vec<Value> {
    let string = |description: &str| json!({ "type": "string", "description": description });
    let note = string(
        "The note: its id, or its title (exact, or the start of exactly one title; case is ignored)",
    );
    let markdown = string(
        "Markdown: # / ## / ### headings, '- [ ] ' / '- [x] ' checklist items, '* ' bullets, \
         '- ' dashes, '1. ' numbers (4 spaces per indent level), '> ' quotes, '---' dividers, \
         fenced code; other text becomes paragraphs",
    );
    let mut tools = vec![
        json!({
            "name": "search_notes",
            "description": "Full text search over all notes and the clipboard. Every word of the query must start a word in the note. Returns notes (id, title, folder, snippet with matches between ⟦ and ⟧, number of matches) and clipboard clips.",
            "inputSchema": { "type": "object", "properties": { "query": string("Words to search for") }, "required": ["query"] },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "list_notes",
            "description": "Lists notes (pinned first, then the most recently edited) with id, title, folder, preview and dates.",
            "inputSchema": { "type": "object", "properties": {
                "folder": string("Only this folder and its subfolders: a name, a path like 'Work/Projects', or 'Notes' for the default folder"),
                "limit": { "type": "integer", "minimum": 1, "description": "At most this many notes" },
            } },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "read_note",
            "description": "Reads a note as Markdown, with its folder and dates.",
            "inputSchema": { "type": "object", "properties": { "note": note }, "required": ["note"] },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "list_folders",
            "description": "Lists the folders (paths like 'Work / Projects') with their note counts.",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        }),
        json!({
            "name": "list_clipboard",
            "description": "Lists the clipboard clips (text snippets and files pinned for the user's devices; they expire).",
            "inputSchema": { "type": "object", "properties": {} },
            "annotations": { "readOnlyHint": true },
        }),
    ];
    if !read_only {
        tools.extend([
            json!({
                "name": "create_note",
                "description": "Creates a note from Markdown. Without a title the first line becomes the title. Returns the new note.",
                "inputSchema": { "type": "object", "properties": {
                    "markdown": markdown,
                    "title": string("The title (optional)"),
                    "folder": string("Folder name or path (optional; default: 'Notes')"),
                }, "required": ["markdown"] },
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }),
            json!({
                "name": "append_to_note",
                "description": "Adds Markdown at the end of a note (e.g. new checklist items). Returns the whole note.",
                "inputSchema": { "type": "object", "properties": { "note": note, "markdown": markdown }, "required": ["note", "markdown"] },
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }),
            json!({
                "name": "replace_note",
                "description": "Replaces the whole content of a note with Markdown (first line = title). Images, tables and files in the note are lost – read it first and only use this for text notes.",
                "inputSchema": { "type": "object", "properties": { "note": note, "markdown": markdown }, "required": ["note", "markdown"] },
                "annotations": { "readOnlyHint": false, "destructiveHint": true },
            }),
            json!({
                "name": "trash_note",
                "description": "Moves a note to Recently Deleted (the user can restore it for 30 days).",
                "inputSchema": { "type": "object", "properties": { "note": note }, "required": ["note"] },
                "annotations": { "readOnlyHint": false, "destructiveHint": true },
            }),
            json!({
                "name": "add_to_clipboard",
                "description": "Pins text to the user's clipboard so it shows on all their devices (it expires).",
                "inputSchema": { "type": "object", "properties": { "text": string("The text") }, "required": ["text"] },
                "annotations": { "readOnlyHint": false, "destructiveHint": false },
            }),
        ]);
    }
    tools
}

fn call(notes: &mut Notes, name: &str, args: &Value) -> crate::Result<Value> {
    let text = |key: &str| -> crate::Result<String> {
        args.get(key)
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| Error::Invalid(format!("missing argument \"{key}\"")))
    };
    let optional = |key: &str| args.get(key).and_then(Value::as_str).map(str::to_owned);
    match name {
        "search_notes" => notes.search(&text("query")?),
        "list_notes" => notes.list(
            optional("folder").as_deref(),
            args.get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize),
        ),
        "read_note" => notes.read(&text("note")?),
        "list_folders" => notes.folders(),
        "list_clipboard" => notes.clips(),
        "create_note" => notes.create(
            &text("markdown")?,
            optional("title").as_deref(),
            optional("folder").as_deref(),
        ),
        "append_to_note" => notes.append(&text("note")?, &text("markdown")?),
        "replace_note" => notes.replace(&text("note")?, &text("markdown")?),
        "trash_note" => notes.trash(&text("note")?),
        "add_to_clipboard" => notes.add_clip(&text("text")?),
        other => Err(Error::Invalid(format!("unknown tool \"{other}\""))),
    }
}

/// Answers one JSON-RPC message; `None` for notifications.
pub fn handle(message: &Value, read_only: bool, store: &mut Store) -> Option<Value> {
    let id = message.get("id").cloned();
    let method = message.get("method").and_then(Value::as_str).unwrap_or("");
    // Notifications (no id) get no answer.
    let id = id?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let result = match method {
        "initialize" => {
            let asked = params
                .get("protocolVersion")
                .and_then(Value::as_str)
                .filter(|v| KNOWN_VERSIONS.contains(v))
                .unwrap_or(PROTOCOL_VERSION);
            Ok(json!({
                "protocolVersion": asked,
                "capabilities": { "tools": { "listChanged": false } },
                "serverInfo": { "name": "open-notes", "title": "Open Notes", "version": opennotes_version::VERSION },
                "instructions": "The user's notes from Open Notes (local, end-to-end encrypted; changes sync to their other devices). \
                    Search or list before reading; refer to notes by id once known. Prefer append_to_note over replace_note.",
            }))
        }
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({ "tools": tools(read_only) })),
        "tools/call" => {
            let name = params.get("name").and_then(Value::as_str).unwrap_or("");
            let args = params.get("arguments").cloned().unwrap_or(json!({}));
            let mut notes = Notes::new(store, read_only);
            let outcome = call(&mut notes, name, &args).map_err(|e| e.to_string());
            Ok(match outcome {
                Ok(value) => json!({
                    "content": [{ "type": "text", "text": serde_json::to_string_pretty(&value).unwrap_or_default() }],
                    "structuredContent": value,
                    "isError": false,
                }),
                Err(message) => json!({
                    "content": [{ "type": "text", "text": message }],
                    "isError": true,
                }),
            })
        }
        _ => Err(json!({ "code": -32601, "message": format!("method not found: {method}") })),
    };
    Some(match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({ "jsonrpc": "2.0", "id": id, "error": error }),
    })
}

/// Serves MCP on stdin/stdout until stdin closes.
pub fn serve(read_only: bool, store: &mut Store) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let answer = match serde_json::from_str::<Value>(&line) {
            Ok(message) => handle(&message, read_only, store),
            Err(e) => Some(json!({
                "jsonrpc": "2.0", "id": null,
                "error": { "code": -32700, "message": format!("parse error: {e}") },
            })),
        };
        if let Some(answer) = answer {
            let _ = writeln!(stdout, "{answer}");
            let _ = stdout.flush();
        }
    }
}
