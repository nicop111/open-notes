//! What scripts and AI agents can do with the notes of this computer: the operations behind the
//! `opennotes` command and its MCP server mode (`mcp.rs`). Every operation works on the local,
//! encrypted store – the same data the desktop app shows – and returns JSON. Notes are read as
//! Markdown (core `markdown::export_markdown`) and written from simple Markdown (core
//! `markdown_import`). Proposal and open questions: spec/decisions/0022.

use opennotes_app::opennotes_core::markdown::export_markdown;
use opennotes_app::opennotes_core::markdown_import::import_markdown;
use opennotes_app::opennotes_core::{Block, folders::folder_path};
use opennotes_app::opennotes_store::{NoteFilter, NoteSummary, Store, StoreError};
use serde_json::{Value, json};

pub mod mcp;

#[derive(Debug)]
pub enum Error {
    /// No note or folder matches; the message says what was looked for.
    NotFound(String),
    /// Several notes or folders match; the message lists them.
    Ambiguous(String),
    /// A write while the client runs read-only.
    ReadOnly,
    Invalid(String),
    Store(StoreError),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::NotFound(what) => write!(f, "not found: {what}"),
            Error::Ambiguous(what) => write!(f, "ambiguous: {what}"),
            Error::ReadOnly => write!(f, "read-only: writing is turned off (--read-only)"),
            Error::Invalid(message) => write!(f, "{message}"),
            Error::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<StoreError> for Error {
    fn from(e: StoreError) -> Self {
        Error::Store(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// The notes, as an agent sees them.
pub struct Notes<'a> {
    store: &'a mut Store,
    read_only: bool,
}

impl<'a> Notes<'a> {
    pub fn new(store: &'a mut Store, read_only: bool) -> Self {
        Notes { store, read_only }
    }

    fn writable(&self) -> Result<()> {
        if self.read_only {
            Err(Error::ReadOnly)
        } else {
            Ok(())
        }
    }

    // region Reading

    /// Notes of a folder (`None`: all notes), pinned first, then the most recently edited.
    pub fn list(&self, folder: Option<&str>, limit: Option<usize>) -> Result<Value> {
        let filter = match folder {
            None => NoteFilter::All,
            Some(name) => NoteFilter::Folder(self.folder_id(name)?),
        };
        let notes = self.store.notes(&filter)?;
        let notes: Vec<Value> = notes
            .iter()
            .take(limit.unwrap_or(usize::MAX))
            .map(|n| self.summary_json(n))
            .collect();
        Ok(json!({ "notes": notes }))
    }

    /// Notes and clipboard clips matching `query` (every word as a word start), with snippets
    /// (matches between `⟦` and `⟧`) and how often each matches.
    pub fn search(&self, query: &str) -> Result<Value> {
        let notes: Vec<Value> = self
            .store
            .search(query)?
            .iter()
            .map(|n| {
                let mut v = self.summary_json(n);
                v["snippet"] = json!(n.snippet.as_deref().unwrap_or(""));
                v["matches"] = json!(n.match_count);
                v
            })
            .collect();
        let clips: Vec<Value> = self
            .store
            .search_clips(query)?
            .into_iter()
            .map(|(clip, found)| {
                json!({
                    "id": clip.id,
                    "snippet": found.snippet,
                    "matches": found.count,
                    "file": clip.file.as_ref().map(|f| &f.file_name),
                    "expiresAt": iso(clip.expires_at),
                })
            })
            .collect();
        Ok(json!({ "notes": notes, "clips": clips }))
    }

    /// A note as Markdown, with its folder and dates. `note`: id, or title (exact, or the
    /// start of exactly one title; case ignored).
    pub fn read(&self, note: &str) -> Result<Value> {
        let id = self.note_id(note)?;
        let summary = self.store.note_summary(&id)?;
        let document = self.store.document(&id)?;
        let markdown = export_markdown(&document, |attachment| {
            self.store.attachment(attachment).ok().map(|a| a.file_name)
        });
        let mut v = self.summary_json(&summary);
        v["markdown"] = json!(markdown);
        Ok(v)
    }

    /// Folders with their paths ("Work / Projects") and note counts.
    pub fn folders(&self) -> Result<Value> {
        let folders = self.store.folders()?;
        let mut out: Vec<Value> = folders
            .iter()
            .map(|f| {
                json!({
                    "id": f.folder.id,
                    "path": self.folder_label(Some(&f.folder.id)),
                    "notes": f.note_count,
                })
            })
            .collect();
        out.sort_by(|a, b| a["path"].as_str().cmp(&b["path"].as_str()));
        let default = self.store.counts()?.default_folder;
        out.insert(0, json!({ "id": null, "path": "Notes", "notes": default }));
        Ok(json!({ "folders": out }))
    }

    /// The living clipboard clips, newest first.
    pub fn clips(&self) -> Result<Value> {
        let clips: Vec<Value> = self
            .store
            .clips()?
            .into_iter()
            .map(|c| {
                json!({
                    "id": c.id,
                    "text": c.text,
                    "file": c.file.as_ref().map(|f| &f.file_name),
                    "expiresAt": iso(c.expires_at),
                })
            })
            .collect();
        Ok(json!({ "clips": clips }))
    }

    // endregion

    // region Writing

    /// A new note from Markdown; without `title` the first line is the title.
    pub fn create(
        &mut self,
        markdown: &str,
        title: Option<&str>,
        folder: Option<&str>,
    ) -> Result<Value> {
        self.writable()?;
        let folder_id = match folder {
            Some(name) => self.folder_id(name)?,
            None => None,
        };
        let text = match title {
            Some(title) => format!("# {}\n{markdown}", title.trim()),
            None => markdown.to_owned(),
        };
        let document = import_markdown(&text, true);
        let id = self.store.create_note(folder_id.as_deref(), &document)?;
        self.read(&id)
    }

    /// Adds Markdown at the end of a note.
    pub fn append(&mut self, note: &str, markdown: &str) -> Result<Value> {
        self.writable()?;
        let id = self.note_id(note)?;
        let mut document = self.store.document(&id)?;
        document
            .blocks
            .extend(import_markdown(markdown, false).blocks);
        self.store.save_document(&id, &document)?;
        self.read(&id)
    }

    /// Replaces a note's whole content with Markdown (the first line is the title). Images,
    /// tables and files in the note are dropped – read it first.
    pub fn replace(&mut self, note: &str, markdown: &str) -> Result<Value> {
        self.writable()?;
        let id = self.note_id(note)?;
        let old = self.store.document(&id)?;
        let mut document = import_markdown(markdown, true);
        // Keep the note's own settings (sort checked items …).
        document.sort_checked = old.sort_checked;
        self.store.save_document(&id, &document)?;
        let dropped: Vec<String> = old
            .blocks
            .iter()
            .filter_map(|b| match b {
                Block::Attachment(a) => Some(a.attachment_id.clone()),
                _ => None,
            })
            .collect();
        if !dropped.is_empty() {
            // Deleted like in the apps after a save that drops them (decision 0015).
            self.store.delete_unused_attachments(&dropped, false)?;
        }
        self.read(&id)
    }

    /// Moves a note to "Recently Deleted" (restorable in the apps for 30 days).
    pub fn trash(&mut self, note: &str) -> Result<Value> {
        self.writable()?;
        let id = self.note_id(note)?;
        self.store.trash_note(&id)?;
        Ok(json!({ "id": id, "trashed": true }))
    }

    /// Pins text to the clipboard (it expires like any clip).
    pub fn add_clip(&mut self, text: &str) -> Result<Value> {
        self.writable()?;
        let clip = self.store.add_clip(text)?;
        Ok(json!({ "id": clip.id, "expiresAt": iso(clip.expires_at) }))
    }

    // endregion

    // region Lookup

    /// A note's id from its id or title (exact, else the start of exactly one title).
    fn note_id(&self, note: &str) -> Result<String> {
        let wanted = note.trim();
        if wanted.is_empty() {
            return Err(Error::Invalid("no note given".into()));
        }
        let notes = self.store.notes(&NoteFilter::All)?;
        if let Some(n) = notes.iter().find(|n| n.id == wanted) {
            return Ok(n.id.clone());
        }
        let lower = wanted.to_lowercase();
        let exact: Vec<&NoteSummary> = notes
            .iter()
            .filter(|n| n.title.to_lowercase() == lower)
            .collect();
        let candidates = if exact.is_empty() {
            notes
                .iter()
                .filter(|n| n.title.to_lowercase().starts_with(&lower))
                .collect()
        } else {
            exact
        };
        match candidates.as_slice() {
            [one] => Ok(one.id.clone()),
            [] => Err(Error::NotFound(format!("note \"{wanted}\""))),
            many => Err(Error::Ambiguous(format!(
                "{} notes match \"{wanted}\" – use an id: {}",
                many.len(),
                many.iter()
                    .map(|n| format!("{} ({})", n.title, n.id))
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        }
    }

    /// A folder's id from its id, path ("Work/Projects") or name; "Notes" is the default folder
    /// (`None`).
    fn folder_id(&self, folder: &str) -> Result<Option<String>> {
        let wanted = folder.trim();
        if wanted.eq_ignore_ascii_case("notes") || wanted.is_empty() {
            return Ok(None);
        }
        let folders = self.store.folders()?;
        if folders.iter().any(|f| f.folder.id == wanted) {
            return Ok(Some(wanted.to_owned()));
        }
        let normalize = |path: &str| {
            path.split('/')
                .map(|p| p.trim().to_lowercase())
                .collect::<Vec<_>>()
                .join("/")
        };
        let wanted_path = normalize(wanted);
        let matching: Vec<&str> = folders
            .iter()
            .filter(|f| {
                let path = normalize(&self.folder_label(Some(&f.folder.id)).replace(" / ", "/"));
                path == wanted_path || f.folder.name.to_lowercase() == wanted_path
            })
            .map(|f| f.folder.id.as_str())
            .collect();
        match matching.as_slice() {
            [one] => Ok(Some((*one).to_owned())),
            [] => Err(Error::NotFound(format!("folder \"{wanted}\""))),
            _ => Err(Error::Ambiguous(format!(
                "several folders are called \"{wanted}\" – use the path (\"Parent/{wanted}\") or an id"
            ))),
        }
    }

    fn folder_label(&self, folder_id: Option<&str>) -> String {
        let Some(id) = folder_id else {
            return "Notes".into();
        };
        let folders = self.store.folders().unwrap_or_default();
        let parents: Vec<(String, Option<String>)> = folders
            .iter()
            .map(|f| (f.folder.id.clone(), f.folder.parent_id.clone()))
            .collect();
        folder_path(id, &parents, None)
            .iter()
            .filter_map(|p| folders.iter().find(|f| &f.folder.id == p))
            .map(|f| f.folder.name.clone())
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn summary_json(&self, n: &NoteSummary) -> Value {
        json!({
            "id": n.id,
            "title": n.title,
            "folder": self.folder_label(n.folder_id.as_deref()),
            "preview": n.preview,
            "pinned": n.pinned,
            "checklist": (n.checklist_total > 0)
                .then(|| format!("{}/{}", n.checklist_done, n.checklist_total)),
            "created": iso(n.created_at),
            "updated": iso(n.updated_at),
        })
    }

    // endregion
}

/// Milliseconds since the epoch as an ISO 8601 UTC time ("2026-11-11T20:15:00Z").
pub fn iso(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (days, rest) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
    // Civil from days (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest % 3600 / 60,
        rest % 60
    )
}
