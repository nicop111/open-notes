//! Encrypted local storage of Open Notes.
//!
//! - One SQLCipher database (`notes.db`) keyed with the 256 bit data key (spec/CRYPTO.md).
//! - Attachment files in `attachments/<id>`, each `nonce || AES-256-GCM(dataKey, bytes) || tag`.
//! - All writes go through [`Store`] so derived columns, revisions, tombstones and tags stay
//!   consistent – the sync engine relies on that (`sync.rs`: sync account, per-record server
//!   revision and base, apply/merge of remote records).
//!
//! The behaviour follows the Android repository: deleting a folder moves its notes (and those of
//! its subfolders) to Recently Deleted, trash is kept for 30 days, and permanently deleted notes
//! become tombstones unless they never left the device.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use opennotes_core::backup::{self, BackupContents, BackupEncryption, BackupUnlock};
use opennotes_core::crypto::{self, PasswordWrappedKey};
use opennotes_core::records::{
    Attachment, BACKUP_FORMAT, BACKUP_VERSION, BackupManifest, Folder, LockedContent, NOTE_FORMAT,
    Note, SmartFolder,
};
use opennotes_core::smart_filter::{FilterCandidate, SmartFilter};
use opennotes_core::{
    AttachmentBlock, Block, NoteDocument, TableBlock, TableRow, TextBlock, codec, new_id,
};
use rusqlite::{Connection, OptionalExtension, Row, params};
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

pub use opennotes_core;
pub use opennotes_sync::storage::{SyncAccount, SyncStorage};

mod clips;
mod lan;
mod sync;

const SCHEMA: &str = include_str!("schema.sql");
/// 1: records, tags, FTS; 2: sync tables (`sync.rs`).
const SCHEMA_VERSION: i32 = 5;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
/// Notes stay in Recently Deleted for this many days.
pub const TRASH_RETENTION_DAYS: i64 = 30;

#[derive(Debug)]
pub enum StoreError {
    /// Format, crypto or backup error from the core.
    Core(opennotes_core::Error),
    /// The database could not be opened with this key (wrong key or not an Open Notes database).
    WrongKey,
    Database(String),
    NotFound,
    /// The note is still locked with the per-note lock of old Android versions.
    LegacyLocked,
    /// A file over 100 MiB (FORMAT.md, "Files").
    TooLarge,
}

impl std::fmt::Display for StoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            StoreError::Core(e) => write!(f, "{e}"),
            StoreError::WrongKey => write!(f, "the database cannot be opened with this key"),
            StoreError::Database(e) => write!(f, "database error: {e}"),
            StoreError::NotFound => write!(f, "not found"),
            StoreError::LegacyLocked => {
                write!(f, "this note was locked with an older version of the app")
            }
            StoreError::TooLarge => write!(f, "files can have at most 100 MB"),
        }
    }
}

impl std::error::Error for StoreError {}

impl From<opennotes_core::Error> for StoreError {
    fn from(e: opennotes_core::Error) -> Self {
        StoreError::Core(e)
    }
}

impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        StoreError::Database(e.to_string())
    }
}

impl From<std::io::Error> for StoreError {
    fn from(e: std::io::Error) -> Self {
        StoreError::Core(opennotes_core::Error::Io(e.to_string()))
    }
}

pub type Result<T> = std::result::Result<T, StoreError>;

/// Which notes a list shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum NoteFilter {
    All,
    /// A folder and all its subfolders; `None` is the default "Notes" folder.
    Folder(Option<String>),
    /// Only the notes directly in this folder (the setting to hide notes of subfolders).
    FolderOnly(String),
    Tag(String),
    Smart(String),
    Trash,
}

impl NoteFilter {
    /// The key of this list's view (sort and group) in the settings record
    /// (`opennotes_core::records::list_key`); search has none.
    pub fn list_key(&self) -> String {
        use opennotes_core::records::list_key;
        match self {
            NoteFilter::All => list_key::ALL.into(),
            NoteFilter::Folder(None) => list_key::NOTES.into(),
            NoteFilter::Folder(Some(id)) | NoteFilter::FolderOnly(id) => list_key::folder(id),
            NoteFilter::Tag(tag) => list_key::tag(tag),
            NoteFilter::Smart(id) => list_key::smart_folder(id),
            NoteFilter::Trash => list_key::TRASH.into(),
        }
    }
}

/// A note as shown in lists, without its content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NoteSummary {
    pub id: String,
    pub folder_id: Option<String>,
    pub title: String,
    pub preview: String,
    pub first_attachment_id: Option<String>,
    pub checklist_done: u32,
    pub checklist_total: u32,
    pub has_mentions: bool,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub trashed_at: Option<i64>,
    pub locked: bool,
    /// For search results: matching text with matches between `⟦` and `⟧`.
    pub snippet: Option<String>,
    /// For search results: how many words of the note match (core `search::count_matches`).
    pub match_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderInfo {
    pub folder: Folder,
    /// Notes in this folder and all its subfolders.
    pub note_count: u32,
    /// Notes directly in this folder.
    pub direct_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub all: u32,
    pub default_folder: u32,
    pub trash: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TagCount {
    pub tag: String,
    pub note_count: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmartFolderInfo {
    pub folder: SmartFolder,
    pub note_count: u32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportResult {
    pub notes_added: u32,
    pub notes_updated: u32,
    pub folders: u32,
}

/// The encrypted note database of one device.
pub struct Store {
    conn: Connection,
    key: Zeroizing<Vec<u8>>,
    attachments_dir: PathBuf,
    clock: Box<dyn Fn() -> i64 + Send>,
}

fn system_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

const SUMMARY_COLUMNS: &str = "n.id, n.folder_id, n.title, n.preview, n.first_attachment_id, n.checklist_done, \
    n.checklist_total, n.has_mentions, n.pinned, n.created_at, n.updated_at, n.trashed_at, n.locked IS NOT NULL";
const ORDER: &str = "ORDER BY n.pinned DESC, n.updated_at DESC";
const ALIVE: &str = "n.trashed_at IS NULL AND n.deleted_at IS NULL";

fn summary(row: &Row) -> rusqlite::Result<NoteSummary> {
    Ok(NoteSummary {
        id: row.get(0)?,
        folder_id: row.get(1)?,
        title: row.get(2)?,
        preview: row.get(3)?,
        first_attachment_id: row.get(4)?,
        checklist_done: row.get(5)?,
        checklist_total: row.get(6)?,
        has_mentions: row.get(7)?,
        pinned: row.get(8)?,
        created_at: row.get(9)?,
        updated_at: row.get(10)?,
        trashed_at: row.get(11)?,
        locked: row.get(12)?,
        snippet: None,
        match_count: 0,
    })
}

fn folder(row: &Row) -> rusqlite::Result<Folder> {
    Ok(Folder {
        id: row.get(0)?,
        name: row.get(1)?,
        parent_id: row.get(2)?,
        sort_order: row.get(3)?,
        created_at: row.get(4)?,
        updated_at: row.get(5)?,
        deleted_at: row.get(6)?,
        revision: row.get(7)?,
    })
}

fn attachment(row: &Row) -> rusqlite::Result<Attachment> {
    Ok(Attachment {
        id: row.get(0)?,
        note_id: row.get(1)?,
        mime_type: row.get(2)?,
        file_name: row.get(3)?,
        byte_size: row.get(4)?,
        sha256: row.get(5)?,
        width: row.get(6)?,
        height: row.get(7)?,
        created_at: row.get(8)?,
        deleted_at: row.get(9)?,
        encrypted: row.get(10)?,
    })
}

const FOLDER_COLUMNS: &str =
    "id, name, parent_id, sort_order, created_at, updated_at, deleted_at, revision";
const ATTACHMENT_COLUMNS: &str = "id, note_id, mime_type, file_name, byte_size, sha256, width, height, created_at, deleted_at, encrypted";

/// Columns derived from a document, written on every save.
struct Derived {
    content: String,
    title: String,
    preview: String,
    plain_text: String,
    first_attachment_id: Option<String>,
    checklist_done: u32,
    checklist_total: u32,
    has_mentions: bool,
    tags: Vec<String>,
}

fn derive(document: &NoteDocument) -> Result<Derived> {
    let (checklist_done, checklist_total) = document.checklist_progress();
    Ok(Derived {
        content: codec::encode_document(document)?,
        title: document.title(),
        preview: document.preview_text(opennotes_core::derived::PREVIEW_LENGTH),
        plain_text: document.plain_text(),
        first_attachment_id: document.attachment_ids().into_iter().next(),
        checklist_done,
        checklist_total,
        has_mentions: !document.mentions().is_empty(),
        tags: document.tags(),
    })
}

/// Turns user input into an FTS5 prefix query: every word must match the start of a word.
pub fn fts_query(query: &str) -> Option<String> {
    opennotes_core::search::fts_query(query)
}

impl Store {
    /// Opens (or creates) the database in `dir` with the data key.
    pub fn open(dir: &Path, key: &[u8]) -> Result<Store> {
        std::fs::create_dir_all(dir)?;
        let conn = Connection::open(dir.join("notes.db"))?;
        Self::init(conn, key, dir.join("attachments"))
    }

    /// An in-memory database (attachments still go to `attachments_dir`), for tests.
    pub fn open_in_memory(key: &[u8], attachments_dir: &Path) -> Result<Store> {
        Self::init(
            Connection::open_in_memory()?,
            key,
            attachments_dir.to_owned(),
        )
    }

    fn init(conn: Connection, key: &[u8], attachments_dir: PathBuf) -> Result<Store> {
        if key.len() != crypto::KEY_BYTES {
            return Err(StoreError::Core(opennotes_core::Error::InvalidData(
                "data key must be 32 bytes".into(),
            )));
        }
        let hex_key = Zeroizing::new(hex::encode(key));
        conn.execute_batch(&format!("PRAGMA key = \"x'{}'\";", hex_key.as_str()))?;
        // The first real read fails if the key is wrong.
        let version: i32 = conn
            .query_row("PRAGMA user_version", [], |r| r.get(0))
            .map_err(|_| StoreError::WrongKey)?;
        // busy_timeout: the sync engine writes through its own connection (another thread).
        conn.execute_batch(
            "PRAGMA foreign_keys = OFF; PRAGMA journal_mode = WAL; PRAGMA busy_timeout = 5000;",
        )
        .map_err(|_| StoreError::WrongKey)?;
        if version > SCHEMA_VERSION {
            return Err(StoreError::Core(opennotes_core::Error::Unsupported(
                "the database was created by a newer version of Open Notes".into(),
            )));
        }
        let upgrade = match version {
            0 => format!(
                "{SCHEMA} {} {} {} {}",
                sync::SCHEMA_V2,
                clips::SCHEMA_V3,
                clips::SCHEMA_V4,
                lan::schema_v5()
            ),
            1 => format!(
                "{} {} {} {}",
                sync::SCHEMA_V2,
                clips::SCHEMA_V3,
                clips::SCHEMA_V4,
                lan::schema_v5()
            ),
            2 => format!(
                "{} {} {}",
                clips::SCHEMA_V3,
                clips::SCHEMA_V4,
                lan::schema_v5()
            ),
            3 => format!("{} {}", clips::SCHEMA_V4, lan::schema_v5()),
            4 => lan::schema_v5(),
            _ => String::new(),
        };
        if !upgrade.is_empty() {
            conn.execute_batch(&format!(
                "BEGIN; {upgrade} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?;
        }
        std::fs::create_dir_all(&attachments_dir)?;
        Ok(Store {
            conn,
            key: Zeroizing::new(key.to_vec()),
            attachments_dir,
            clock: Box::new(system_now),
        })
    }

    /// Replaces the clock (milliseconds since the epoch), for tests.
    pub fn set_clock(&mut self, clock: impl Fn() -> i64 + Send + 'static) {
        self.clock = Box::new(clock);
    }

    fn now(&self) -> i64 {
        (self.clock)()
    }

    fn transaction<T>(&mut self, f: impl FnOnce(&mut Store) -> Result<T>) -> Result<T> {
        self.conn.execute_batch("BEGIN IMMEDIATE")?;
        match f(self) {
            Ok(v) => {
                self.conn.execute_batch("COMMIT")?;
                Ok(v)
            }
            Err(e) => {
                let _ = self.conn.execute_batch("ROLLBACK");
                Err(e)
            }
        }
    }

    // region Folders

    /// Living folders in display order (`sort_order`, then name), with note counts that include
    /// subfolders.
    pub fn folders(&self) -> Result<Vec<FolderInfo>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {FOLDER_COLUMNS} FROM folders WHERE deleted_at IS NULL ORDER BY sort_order, name COLLATE NOCASE"
        ))?;
        let folders: Vec<Folder> = stmt
            .query_map([], folder)?
            .collect::<rusqlite::Result<_>>()?;
        let mut direct: HashMap<String, u32> = HashMap::new();
        let mut stmt = self.conn.prepare(&format!(
            "SELECT n.folder_id, COUNT(*) FROM notes n WHERE {ALIVE} AND n.folder_id IS NOT NULL GROUP BY n.folder_id"
        ))?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, u32>(1)?)))? {
            let (id, count) = row?;
            direct.insert(id, count);
        }
        let parents = parent_pairs(&folders);
        Ok(folders
            .iter()
            .map(|f| {
                let subtree = opennotes_core::folders::folder_subtree(&f.id, &parents);
                let note_count = subtree
                    .iter()
                    .map(|id| direct.get(id).copied().unwrap_or(0))
                    .sum();
                FolderInfo {
                    folder: f.clone(),
                    note_count,
                    direct_count: direct.get(&f.id).copied().unwrap_or(0),
                }
            })
            .collect())
    }

    pub fn folder(&self, id: &str) -> Result<Folder> {
        self.conn
            .query_row(
                &format!("SELECT {FOLDER_COLUMNS} FROM folders WHERE id = ?1"),
                [id],
                folder,
            )
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    pub fn counts(&self) -> Result<Counts> {
        let count = |sql: &str| -> Result<u32> { Ok(self.conn.query_row(sql, [], |r| r.get(0))?) };
        Ok(Counts {
            all: count(&format!("SELECT COUNT(*) FROM notes n WHERE {ALIVE}"))?,
            default_folder: count(&format!(
                "SELECT COUNT(*) FROM notes n WHERE {ALIVE} AND n.folder_id IS NULL"
            ))?,
            trash: count(
                "SELECT COUNT(*) FROM notes n WHERE n.trashed_at IS NOT NULL AND n.deleted_at IS NULL",
            )?,
        })
    }

    pub fn create_folder(&mut self, name: &str, parent_id: Option<&str>) -> Result<Folder> {
        let now = self.now();
        let sort_order: i32 = self.conn.query_row(
            "SELECT COALESCE(MAX(sort_order), 0) + 1 FROM folders",
            [],
            |r| r.get(0),
        )?;
        let folder = Folder {
            id: new_id(),
            name: opennotes_core::text::trim(name).to_owned(),
            parent_id: parent_id.map(str::to_owned),
            sort_order,
            created_at: now,
            updated_at: now,
            deleted_at: None,
            revision: 1,
        };
        self.put_folder(&folder)?;
        Ok(folder)
    }

    fn put_folder(&self, f: &Folder) -> Result<()> {
        self.conn.execute(
            &format!(
                "INSERT INTO folders ({FOLDER_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) ON CONFLICT(id) DO UPDATE SET \
                 name = excluded.name, parent_id = excluded.parent_id, sort_order = excluded.sort_order, \
                 created_at = excluded.created_at, updated_at = excluded.updated_at, deleted_at = excluded.deleted_at, \
                 revision = excluded.revision"
            ),
            params![f.id, f.name, f.parent_id, f.sort_order, f.created_at, f.updated_at, f.deleted_at, f.revision],
        )?;
        Ok(())
    }

    pub fn rename_folder(&mut self, id: &str, name: &str) -> Result<()> {
        let mut f = self.folder(id)?;
        f.name = opennotes_core::text::trim(name).to_owned();
        f.updated_at = self.now();
        f.revision += 1;
        self.put_folder(&f)
    }

    /// Moves a folder under `parent_id` (`None` = top level). Ignored if that would create a cycle.
    pub fn move_folder(&mut self, id: &str, parent_id: Option<&str>) -> Result<()> {
        if let Some(parent) = parent_id {
            let folders: Vec<Folder> = self.folders()?.into_iter().map(|i| i.folder).collect();
            if opennotes_core::folders::folder_subtree(id, &parent_pairs(&folders))
                .iter()
                .any(|f| f == parent)
            {
                return Ok(());
            }
        }
        let mut f = self.folder(id)?;
        f.parent_id = parent_id.map(str::to_owned);
        f.updated_at = self.now();
        f.revision += 1;
        self.put_folder(&f)
    }

    /// Moves a folder to position `to` among the folders with the same parent (display order).
    pub fn reorder_folder(&mut self, id: &str, to: usize) -> Result<()> {
        let moved = self.folder(id)?;
        let siblings: Vec<(String, i32)> = self
            .folders()?
            .into_iter()
            .map(|i| i.folder)
            .filter(|f| f.parent_id == moved.parent_id)
            .map(|f| (f.id, f.sort_order))
            .collect();
        let changes = opennotes_core::folders::reorder_siblings(&siblings, id, to);
        self.transaction(|s| {
            let now = s.now();
            for (fid, order) in &changes {
                let mut f = s.folder(fid)?;
                f.sort_order = *order;
                f.updated_at = now;
                f.revision += 1;
                s.put_folder(&f)?;
            }
            Ok(())
        })
    }

    /// Like Apple Notes: deleting a folder moves its notes (and those of subfolders) to Recently
    /// Deleted and tombstones the folders.
    pub fn delete_folder(&mut self, id: &str) -> Result<()> {
        self.transaction(|s| {
            let now = s.now();
            let folders: Vec<Folder> = s.folders()?.into_iter().map(|i| i.folder).collect();
            for folder_id in opennotes_core::folders::folder_subtree(id, &parent_pairs(&folders)) {
                s.conn.execute(
                    "UPDATE notes SET folder_id = NULL, trashed_at = COALESCE(trashed_at, ?2), updated_at = ?2, \
                     revision = revision + 1 WHERE folder_id = ?1 AND deleted_at IS NULL",
                    params![folder_id, now],
                )?;
                s.conn.execute(
                    "UPDATE folders SET deleted_at = ?2, updated_at = ?2, revision = revision + 1 WHERE id = ?1",
                    params![folder_id, now],
                )?;
            }
            Ok(())
        })
    }

    // endregion

    // region Notes

    /// Notes of a list, pinned first, then most recently edited.
    pub fn notes(&self, filter: &NoteFilter) -> Result<Vec<NoteSummary>> {
        let query = |sql: String, args: Vec<String>| -> Result<Vec<NoteSummary>> {
            let mut stmt = self.conn.prepare(&sql)?;
            let rows = stmt.query_map(rusqlite::params_from_iter(args), summary)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        match filter {
            NoteFilter::All => query(
                format!("SELECT {SUMMARY_COLUMNS} FROM notes n WHERE {ALIVE} {ORDER}"),
                vec![],
            ),
            NoteFilter::Folder(None) => query(
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM notes n WHERE {ALIVE} AND n.folder_id IS NULL {ORDER}"
                ),
                vec![],
            ),
            NoteFilter::Folder(Some(id)) => {
                let folders: Vec<Folder> = self.folders()?.into_iter().map(|i| i.folder).collect();
                let ids = opennotes_core::folders::folder_subtree(id, &parent_pairs(&folders));
                let marks = vec!["?"; ids.len()].join(", ");
                query(
                    format!(
                        "SELECT {SUMMARY_COLUMNS} FROM notes n WHERE {ALIVE} AND n.folder_id IN ({marks}) {ORDER}"
                    ),
                    ids,
                )
            }
            NoteFilter::FolderOnly(id) => query(
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM notes n WHERE {ALIVE} AND n.folder_id = ?1 {ORDER}"
                ),
                vec![id.clone()],
            ),
            NoteFilter::Tag(tag) => query(
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM notes n JOIN note_tags t ON t.note_id = n.id WHERE {ALIVE} AND t.tag = ?1 {ORDER}"
                ),
                vec![tag.clone()],
            ),
            NoteFilter::Trash => query(
                format!(
                    "SELECT {SUMMARY_COLUMNS} FROM notes n WHERE n.trashed_at IS NOT NULL AND n.deleted_at IS NULL ORDER BY n.trashed_at DESC"
                ),
                vec![],
            ),
            NoteFilter::Smart(id) => {
                let smart = self.smart_folder(id)?;
                if smart.deleted_at.is_some() {
                    return Ok(Vec::new());
                }
                self.apply_smart_filter(&smart.filter)
            }
        }
    }

    fn apply_smart_filter(&self, filter: &SmartFilter) -> Result<Vec<NoteSummary>> {
        let all = self.notes(&NoteFilter::All)?;
        let mut tags_by_note: HashMap<String, Vec<String>> = HashMap::new();
        let mut stmt = self.conn.prepare("SELECT note_id, tag FROM note_tags")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
            let (note, tag) = row?;
            tags_by_note.entry(note).or_default().push(tag);
        }
        // Selecting a folder also selects its subfolders.
        let mut effective = filter.clone();
        if !filter.folder_ids.is_empty() {
            let folders: Vec<Folder> = self.folders()?.into_iter().map(|i| i.folder).collect();
            let parents = parent_pairs(&folders);
            let mut ids: Vec<String> = Vec::new();
            for id in &filter.folder_ids {
                let expanded = if id.is_empty() {
                    vec![String::new()]
                } else {
                    opennotes_core::folders::folder_subtree(id, &parents)
                };
                for e in expanded {
                    if !ids.contains(&e) {
                        ids.push(e);
                    }
                }
            }
            effective.folder_ids = ids;
        }
        let now = self.now();
        Ok(all
            .into_iter()
            .filter(|n| {
                effective.matches(
                    &FilterCandidate {
                        folder_id: n.folder_id.clone(),
                        tags: tags_by_note.get(&n.id).cloned().unwrap_or_default(),
                        created_at: n.created_at,
                        updated_at: n.updated_at,
                        has_checklist: n.checklist_total > 0,
                        has_attachments: n.first_attachment_id.is_some(),
                        pinned: n.pinned,
                        has_mentions: n.has_mentions,
                    },
                    now,
                )
            })
            .collect())
    }

    /// Full text search over titles and text (word prefixes), most recently edited first.
    pub fn search(&self, query: &str) -> Result<Vec<NoteSummary>> {
        let Some(matcher) = fts_query(query) else {
            return Ok(Vec::new());
        };
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {SUMMARY_COLUMNS}, snippet(notes_fts, 1, '⟦', '⟧', '…', 12), n.plain_text FROM notes n \
             JOIN notes_fts ON notes_fts.rowid = n.rowid WHERE notes_fts MATCH ?1 AND {ALIVE} ORDER BY n.updated_at DESC"
        ))?;
        let rows = stmt.query_map([matcher], |r| {
            let mut s = summary(r)?;
            s.snippet = r.get(13)?;
            s.match_count = opennotes_core::search::count_matches(&r.get::<_, String>(14)?, query);
            Ok(s)
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn note_summary(&self, id: &str) -> Result<NoteSummary> {
        self.conn
            .query_row(
                &format!("SELECT {SUMMARY_COLUMNS} FROM notes n WHERE n.id = ?1"),
                [id],
                summary,
            )
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    /// The full note record (document decoded; empty for tombstones and legacy locked notes).
    pub fn note(&self, id: &str) -> Result<Note> {
        self.conn
            .query_row(
                "SELECT id, folder_id, content, pinned, created_at, updated_at, trashed_at, locked, deleted_at, revision \
                 FROM notes WHERE id = ?1",
                [id],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, Option<i64>>(6)?,
                        r.get::<_, Option<String>>(7)?,
                        r.get::<_, Option<i64>>(8)?,
                        r.get::<_, i64>(9)?,
                    ))
                },
            )
            .optional()?
            .ok_or(StoreError::NotFound)
            .and_then(|(id, folder_id, content, pinned, created_at, updated_at, trashed_at, locked, deleted_at, revision)| {
                let locked: Option<LockedContent> = locked.map(|json| codec::decode(&json)).transpose()?;
                let document = if deleted_at.is_some() || locked.is_some() {
                    NoteDocument::default()
                } else {
                    codec::decode_document(&content)?
                };
                Ok(Note { id, folder_id, document, pinned, created_at, updated_at, trashed_at, locked, deleted_at, revision })
            })
    }

    /// The note's document. Fails with [`StoreError::LegacyLocked`] for old locked notes.
    pub fn document(&self, id: &str) -> Result<NoteDocument> {
        let note = self.note(id)?;
        if note.locked.is_some() {
            return Err(StoreError::LegacyLocked);
        }
        Ok(note.document)
    }

    pub fn create_note(
        &mut self,
        folder_id: Option<&str>,
        document: &NoteDocument,
    ) -> Result<String> {
        let id = new_id();
        let now = self.now();
        let derived = derive(document)?;
        self.transaction(|s| {
            s.conn.execute(
                "INSERT INTO notes (id, folder_id, content, title, preview, plain_text, first_attachment_id, checklist_done, \
                 checklist_total, has_mentions, pinned, created_at, updated_at, revision) \
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 0, ?11, ?11, 1)",
                params![
                    id,
                    folder_id,
                    derived.content,
                    derived.title,
                    derived.preview,
                    derived.plain_text,
                    derived.first_attachment_id,
                    derived.checklist_done,
                    derived.checklist_total,
                    derived.has_mentions,
                    now
                ],
            )?;
            s.replace_tags(&id, &derived.tags)
        })?;
        Ok(id)
    }

    /// Saves new content; does nothing if the content did not change.
    pub fn save_document(&mut self, id: &str, document: &NoteDocument) -> Result<()> {
        let derived = derive(document)?;
        let now = self.now();
        self.transaction(|s| {
            let (content, locked): (String, Option<String>) = s
                .conn
                .query_row(
                    "SELECT content, locked FROM notes WHERE id = ?1",
                    [id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or(StoreError::NotFound)?;
            if locked.is_some() {
                return Err(StoreError::LegacyLocked);
            }
            if content == derived.content {
                return Ok(());
            }
            s.write_derived(id, &derived)?;
            s.conn.execute(
                "UPDATE notes SET updated_at = ?2, revision = revision + 1 WHERE id = ?1",
                params![id, now],
            )?;
            s.replace_tags(id, &derived.tags)
        })
    }

    /// Saves `edited`, which the editor derived from `loaded`. If the stored document changed in
    /// the meantime (sync applied a change from another device), the three versions are merged
    /// by block id and the merged document is saved and returned, so the editor can show it.
    pub fn save_document_merging(
        &mut self,
        id: &str,
        loaded: &NoteDocument,
        edited: &NoteDocument,
    ) -> Result<Option<NoteDocument>> {
        let stored = self.document(id)?;
        if &stored == loaded {
            self.save_document(id, edited)?;
            return Ok(None);
        }
        let merged = opennotes_sync::merge::merge_documents(Some(loaded), edited, &stored);
        self.save_document(id, &merged)?;
        Ok(Some(merged))
    }

    fn write_derived(&self, id: &str, d: &Derived) -> Result<()> {
        self.conn.execute(
            "UPDATE notes SET content = ?2, title = ?3, preview = ?4, plain_text = ?5, first_attachment_id = ?6, \
             checklist_done = ?7, checklist_total = ?8, has_mentions = ?9 WHERE id = ?1",
            params![
                id,
                d.content,
                d.title,
                d.preview,
                d.plain_text,
                d.first_attachment_id,
                d.checklist_done,
                d.checklist_total,
                d.has_mentions
            ],
        )?;
        Ok(())
    }

    fn replace_tags(&self, note_id: &str, tags: &[String]) -> Result<()> {
        self.conn
            .execute("DELETE FROM note_tags WHERE note_id = ?1", [note_id])?;
        for tag in tags {
            self.conn.execute(
                "INSERT OR IGNORE INTO note_tags (note_id, tag) VALUES (?1, ?2)",
                params![note_id, tag],
            )?;
        }
        Ok(())
    }

    fn update_note(&mut self, id: &str, set: &str, args: &[&dyn rusqlite::ToSql]) -> Result<()> {
        let mut all: Vec<&dyn rusqlite::ToSql> = vec![&id];
        all.extend_from_slice(args);
        let changed = self.conn.execute(
            &format!("UPDATE notes SET {set}, revision = revision + 1 WHERE id = ?1"),
            all.as_slice(),
        )?;
        if changed == 0 {
            Err(StoreError::NotFound)
        } else {
            Ok(())
        }
    }

    pub fn set_pinned(&mut self, id: &str, pinned: bool) -> Result<()> {
        self.update_note(id, "pinned = ?2", &[&pinned])
    }

    /// Moves a note to a folder (`None` = default folder); also takes it out of the trash.
    pub fn move_note(&mut self, id: &str, folder_id: Option<&str>) -> Result<()> {
        self.update_note(id, "folder_id = ?2, trashed_at = NULL", &[&folder_id])
    }

    pub fn trash_note(&mut self, id: &str) -> Result<()> {
        let now = self.now();
        self.update_note(id, "trashed_at = ?2", &[&now])
    }

    /// Restores into the original folder unless that was deleted meanwhile.
    pub fn restore_note(&mut self, id: &str) -> Result<()> {
        let folder_id = self.note_summary(id)?.folder_id;
        let alive = match &folder_id {
            Some(f) => self
                .folder(f)
                .map(|f| f.deleted_at.is_none())
                .unwrap_or(false),
            None => true,
        };
        let target = if alive { folder_id } else { None };
        self.update_note(id, "trashed_at = NULL, folder_id = ?2", &[&target])
    }

    /// A copy with fresh block ids in the same folder.
    pub fn duplicate_note(&mut self, id: &str) -> Result<String> {
        let document = self.document(id)?;
        let folder_id = self.note_summary(id)?.folder_id;
        let blocks = document
            .blocks
            .iter()
            .map(|b| match b {
                Block::Text(t) => Block::Text(TextBlock {
                    id: new_id(),
                    ..t.clone()
                }),
                Block::Table(t) => Block::Table(TableBlock {
                    id: new_id(),
                    rows: t
                        .rows
                        .iter()
                        .map(|r| TableRow {
                            id: new_id(),
                            cells: r.cells.clone(),
                        })
                        .collect(),
                    ..t.clone()
                }),
                Block::Attachment(a) => Block::Attachment(AttachmentBlock {
                    id: new_id(),
                    ..a.clone()
                }),
                Block::Divider(_) => Block::Divider(opennotes_core::DividerBlock { id: new_id() }),
                Block::Unknown(u) => Block::Unknown(u.clone()),
            })
            .collect();
        self.create_note(
            folder_id.as_deref(),
            &NoteDocument {
                version: document.version,
                blocks,
                sort_checked: document.sort_checked,
            },
        )
    }

    /// Permanently deletes a note: a tombstone (content wiped) so the deletion can propagate,
    /// or a hard delete if it never left this device (never synced, no sync account). Its images and files
    /// go too, unless another note (e.g. a copy) still refers to them.
    pub fn delete_note_permanently(&mut self, id: &str) -> Result<()> {
        self.transaction(|s| {
            // Owned by the note, or (in a copy) by the note it was copied from.
            let mut attachments: Vec<String> = s.attachments_of(id)?.into_iter().map(|a| a.id).collect();
            if let Ok(document) = s.document(id) {
                attachments.extend(document.attachment_ids());
            }
            let synced: i64 = s
                .conn
                .query_row("SELECT synced_revision FROM notes WHERE id = ?1", [id], |r| r.get(0))
                .optional()?
                .ok_or(StoreError::NotFound)?;
            let now = s.now();
            // With an account, a LAN peer may have the note although the server never saw it
            // (spec/SYNC.md, "Tombstones always").
            let has_account: bool = s.conn.query_row(
                "SELECT EXISTS (SELECT 1 FROM sync_account)",
                [],
                |r| r.get(0),
            )?;
            if synced == 0 && !has_account {
                s.conn.execute("DELETE FROM notes WHERE id = ?1", [id])?;
            } else {
                let derived = derive(&NoteDocument::default())?;
                s.write_derived(id, &derived)?;
                s.conn.execute(
                    "UPDATE notes SET locked = NULL, deleted_at = ?2, updated_at = ?2, revision = revision + 1 WHERE id = ?1",
                    params![id, now],
                )?;
            }
            s.conn.execute("DELETE FROM note_tags WHERE note_id = ?1", [id])?;
            s.delete_unused_attachments(&attachments, false)?;
            Ok(())
        })
    }

    /// Removes a note that was created but never written to. Returns whether it was removed.
    pub fn discard_if_empty(&mut self, id: &str) -> Result<bool> {
        let Ok(document) = self.document(id) else {
            return Ok(false);
        };
        if !document.is_empty() {
            return Ok(false);
        }
        self.delete_note_permanently(id)?;
        Ok(true)
    }

    pub fn empty_trash(&mut self) -> Result<()> {
        for note in self.notes(&NoteFilter::Trash)? {
            self.delete_note_permanently(&note.id)?;
        }
        Ok(())
    }

    /// Deletes notes that have been in the trash longer than [`TRASH_RETENTION_DAYS`].
    pub fn purge_expired_trash(&mut self) -> Result<()> {
        let cutoff = self.now() - TRASH_RETENTION_DAYS * DAY_MS;
        for note in self.notes(&NoteFilter::Trash)? {
            if note.trashed_at.is_some_and(|t| t < cutoff) {
                self.delete_note_permanently(&note.id)?;
            }
        }
        Ok(())
    }

    /// Writes a note record as-is (backup import, later sync).
    fn import_note(&mut self, note: &Note) -> Result<()> {
        let existing: Option<(i64, i64)> = self
            .conn
            .query_row(
                "SELECT revision, synced_revision FROM notes WHERE id = ?1",
                [&note.id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (derived, locked_json) = match &note.locked {
            Some(locked) => {
                let mut d = derive(&NoteDocument::default())?;
                d.title = locked.title.clone();
                (d, Some(codec::encode(locked)?))
            }
            None => (derive(&note.document)?, None),
        };
        let revision = note.revision.max(existing.map_or(0, |(r, _)| r) + 1);
        let synced = existing.map_or(0, |(_, s)| s);
        self.conn.execute(
            "INSERT INTO notes (id, folder_id, content, title, preview, plain_text, first_attachment_id, checklist_done, \
             checklist_total, has_mentions, pinned, created_at, updated_at, trashed_at, deleted_at, locked, revision, synced_revision) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18) \
             ON CONFLICT(id) DO UPDATE SET folder_id = excluded.folder_id, content = excluded.content, title = excluded.title, \
             preview = excluded.preview, plain_text = excluded.plain_text, first_attachment_id = excluded.first_attachment_id, \
             checklist_done = excluded.checklist_done, checklist_total = excluded.checklist_total, \
             has_mentions = excluded.has_mentions, pinned = excluded.pinned, created_at = excluded.created_at, \
             updated_at = excluded.updated_at, trashed_at = excluded.trashed_at, deleted_at = excluded.deleted_at, \
             locked = excluded.locked, revision = excluded.revision, synced_revision = excluded.synced_revision",
            params![
                note.id,
                note.folder_id,
                derived.content,
                derived.title,
                derived.preview,
                derived.plain_text,
                derived.first_attachment_id,
                derived.checklist_done,
                derived.checklist_total,
                derived.has_mentions,
                note.pinned,
                note.created_at,
                note.updated_at,
                note.trashed_at,
                note.deleted_at,
                locked_json,
                revision,
                synced
            ],
        )?;
        let tags = if note.deleted_at.is_none() && note.locked.is_none() {
            derived.tags
        } else {
            Vec::new()
        };
        self.replace_tags(&note.id, &tags)
    }

    // endregion

    // region Tags and smart folders

    /// Tags of living notes with their note counts, alphabetically.
    pub fn tags(&self) -> Result<Vec<TagCount>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT t.tag, COUNT(*) FROM note_tags t JOIN notes n ON n.id = t.note_id WHERE {ALIVE} GROUP BY t.tag ORDER BY t.tag"
        ))?;
        let rows = stmt.query_map([], |r| {
            Ok(TagCount {
                tag: r.get(0)?,
                note_count: r.get(1)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn smart_folder_rows(
        &self,
        where_clause: &str,
        args: &[&dyn rusqlite::ToSql],
    ) -> Result<Vec<SmartFolder>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT id, name, filter, created_at, updated_at, deleted_at, revision FROM smart_folders {where_clause}"
        ))?;
        let rows = stmt.query_map(args, |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get(1)?,
                r.get::<_, String>(2)?,
                r.get(3)?,
                r.get(4)?,
                r.get(5)?,
                r.get(6)?,
            ))
        })?;
        let mut out = Vec::new();
        for row in rows {
            let (id, name, filter, created_at, updated_at, deleted_at, revision) = row?;
            let filter: SmartFilter = codec::decode(&filter)?;
            out.push(SmartFolder {
                id,
                name,
                filter,
                created_at,
                updated_at,
                deleted_at,
                revision,
            });
        }
        Ok(out)
    }

    pub fn smart_folders(&self) -> Result<Vec<SmartFolderInfo>> {
        let folders =
            self.smart_folder_rows("WHERE deleted_at IS NULL ORDER BY name COLLATE NOCASE", &[])?;
        folders
            .into_iter()
            .map(|f| {
                Ok(SmartFolderInfo {
                    note_count: self.apply_smart_filter(&f.filter)?.len() as u32,
                    folder: f,
                })
            })
            .collect()
    }

    pub fn smart_folder(&self, id: &str) -> Result<SmartFolder> {
        self.smart_folder_rows("WHERE id = ?1", &[&id])?
            .into_iter()
            .next()
            .ok_or(StoreError::NotFound)
    }

    fn put_smart_folder(&self, f: &SmartFolder) -> Result<()> {
        self.conn.execute(
            "INSERT INTO smart_folders (id, name, filter, created_at, updated_at, deleted_at, revision) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) ON CONFLICT(id) DO UPDATE SET name = excluded.name, filter = excluded.filter, \
             created_at = excluded.created_at, updated_at = excluded.updated_at, deleted_at = excluded.deleted_at, \
             revision = excluded.revision",
            params![f.id, f.name, codec::encode(&f.filter)?, f.created_at, f.updated_at, f.deleted_at, f.revision],
        )?;
        Ok(())
    }

    /// Creates (`id` = `None`) or updates a smart folder; returns its id.
    pub fn save_smart_folder(
        &mut self,
        id: Option<&str>,
        name: &str,
        filter: &SmartFilter,
    ) -> Result<String> {
        let now = self.now();
        let name = opennotes_core::text::trim(name).to_owned();
        let folder = match id.map(|id| self.smart_folder(id)).transpose()? {
            Some(existing) => SmartFolder {
                name,
                filter: filter.clone(),
                updated_at: now,
                revision: existing.revision + 1,
                ..existing
            },
            None => SmartFolder {
                id: new_id(),
                name,
                filter: filter.clone(),
                created_at: now,
                updated_at: now,
                deleted_at: None,
                revision: 1,
            },
        };
        self.put_smart_folder(&folder)?;
        Ok(folder.id)
    }

    pub fn delete_smart_folder(&mut self, id: &str) -> Result<()> {
        let mut f = self.smart_folder(id)?;
        let now = self.now();
        f.deleted_at = Some(now);
        f.updated_at = now;
        f.revision += 1;
        self.put_smart_folder(&f)
    }

    // endregion

    // region Attachments

    fn attachment_path(&self, id: &str) -> Result<PathBuf> {
        if !backup::is_safe_attachment_id(id) {
            return Err(StoreError::Core(opennotes_core::Error::InvalidData(
                format!("invalid attachment id '{id}'"),
            )));
        }
        Ok(self.attachments_dir.join(id))
    }

    pub fn attachment(&self, id: &str) -> Result<Attachment> {
        self.conn
            .query_row(
                &format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE id = ?1"),
                [id],
                attachment,
            )
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    pub fn attachments_of(&self, note_id: &str) -> Result<Vec<Attachment>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {ATTACHMENT_COLUMNS} FROM attachments WHERE note_id = ?1 AND deleted_at IS NULL"
        ))?;
        let rows = stmt.query_map([note_id], attachment)?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Stores `bytes` as a new encrypted attachment of a note and returns its record. Add an
    /// attachment block to the document to show it.
    pub fn add_attachment(
        &mut self,
        note_id: &str,
        bytes: &[u8],
        mime_type: &str,
        file_name: &str,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<Attachment> {
        clips::check_file_size(bytes.len() as u64)?;
        let record = Attachment {
            id: new_id(),
            note_id: note_id.to_owned(),
            mime_type: mime_type.to_owned(),
            file_name: file_name.to_owned(),
            byte_size: bytes.len() as i64,
            sha256: hex::encode(Sha256::digest(bytes)),
            width,
            height,
            created_at: self.now(),
            deleted_at: None,
            encrypted: false,
        };
        self.write_attachment_bytes(&record.id, bytes)?;
        self.put_attachment(&record)?;
        Ok(record)
    }

    fn put_attachment(&self, a: &Attachment) -> Result<()> {
        self.conn.execute(
            &format!(
                "INSERT INTO attachments ({ATTACHMENT_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11) \
                 ON CONFLICT(id) DO UPDATE SET deleted_at = excluded.deleted_at, revision = revision + 1"
            ),
            params![
                a.id,
                a.note_id,
                a.mime_type,
                a.file_name,
                a.byte_size,
                a.sha256,
                a.width,
                a.height,
                a.created_at,
                a.deleted_at,
                a.encrypted
            ],
        )?;
        Ok(())
    }

    fn write_attachment_bytes(&self, id: &str, bytes: &[u8]) -> Result<()> {
        let path = self.attachment_path(id)?;
        let encrypted = crypto::encrypt(&self.key, bytes, &[])?;
        let temp = path.with_extension("tmp");
        std::fs::write(&temp, encrypted)?;
        std::fs::rename(&temp, &path)?;
        Ok(())
    }

    /// Removes the local bytes of an attachment or file clip (if there are any).
    pub(crate) fn remove_attachment_file(&self, id: &str) -> Result<()> {
        match std::fs::remove_file(self.attachment_path(id)?) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }

    /// Whether the bytes of an attachment or file clip are on this device (with sync, files
    /// other than images are downloaded on demand, decision 0018).
    pub fn has_attachment_bytes(&self, id: &str) -> Result<bool> {
        Ok(self.attachment_path(id)?.exists())
    }

    /// The plain bytes of an attachment or file clip, `None` if they are not on this device.
    pub fn attachment_bytes(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let path = self.attachment_path(id)?;
        match std::fs::read(&path) {
            Ok(blob) => Ok(Some(crypto::decrypt(&self.key, &blob, &[])?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Deletes an attachment (tombstone, bytes removed) unless a note (also one in Recently
    /// Deleted) still refers to it – copies of a note share attachments. Returns whether it was
    /// deleted. Save the note first.
    ///
    /// Nothing is deleted while legacy locked notes exist: their references can't be read.
    pub fn delete_attachment_unless_used(&mut self, id: &str) -> Result<bool> {
        self.retire(id, false)
    }

    /// Deletes those of `ids` no note refers to any more. With `keep_bytes` the deletion is
    /// only a tombstone (it syncs, so the server drops the blob) and the local file stays for
    /// undo: an image removed, cropped or drawn on while a note is open (FORMAT.md, "Attachment",
    /// decision 0015). Clients pass the attachments the stored note referred to before a save
    /// and no longer does; `forget_deleted_attachment_bytes` removes the kept files later.
    /// Returns how many were deleted.
    pub fn delete_unused_attachments(&mut self, ids: &[String], keep_bytes: bool) -> Result<usize> {
        let mut deleted = 0;
        for id in ids.iter().collect::<HashSet<_>>() {
            if self.retire(id, keep_bytes)? {
                deleted += 1;
            }
        }
        Ok(deleted)
    }

    fn retire(&mut self, id: &str, keep_bytes: bool) -> Result<bool> {
        // Validates the id too (it goes into the LIKE pattern).
        let path = self.attachment_path(id)?;
        if self.has_legacy_locked()? {
            return Ok(false);
        }
        let pattern = format!("%\"attachmentId\":\"{id}\"%");
        let users: i64 = self.conn.query_row(
            "SELECT COUNT(*) FROM notes WHERE deleted_at IS NULL AND content LIKE ?1",
            params![pattern],
            |r| r.get(0),
        )?;
        if users > 0 {
            return Ok(false);
        }
        let now = self.now();
        if !keep_bytes {
            let _ = std::fs::remove_file(path);
        }
        let changed = self.conn.execute(
            "UPDATE attachments SET deleted_at = ?2, revision = revision + 1 WHERE id = ?1 AND deleted_at IS NULL",
            params![id, now],
        )?;
        Ok(changed > 0)
    }

    /// Undo brought back an image whose attachment was deleted meanwhile (its bytes kept for
    /// undo): attachments are immutable and the server dropped the blob, so it comes back as a
    /// new attachment of `note_id` with the same bytes. `revived` maps deleted ids to their
    /// copies for the time the note is open, so undoing back and forth doesn't copy again.
    /// Returns the document with the new ids, or `None` if nothing needed reviving.
    pub fn revive_attachments(
        &mut self,
        note_id: &str,
        document: &NoteDocument,
        revived: &mut HashMap<String, String>,
    ) -> Result<Option<NoteDocument>> {
        let mut changed = false;
        for id in document.attachment_ids() {
            let Ok(old) = self.attachment(&id) else { continue };
            if old.deleted_at.is_none() {
                continue;
            }
            if let Some(copy) = revived.get(&id)
                && self.attachment(copy).is_ok_and(|a| a.deleted_at.is_none())
            {
                changed = true;
                continue;
            }
            let Some(bytes) = self.attachment_bytes(&id)? else { continue };
            let copy = self.add_attachment(
                note_id,
                &bytes,
                &old.mime_type,
                &old.file_name,
                old.width,
                old.height,
            )?;
            revived.insert(id, copy.id);
            changed = true;
        }
        Ok(changed.then(|| {
            document.map_attachment_ids(|id| revived.get(id).cloned().unwrap_or_else(|| id.to_owned()))
        }))
    }

    /// Removes the files kept for undo of deleted attachments: those among `ids`, or all with
    /// `None` (when the app closes or starts). Returns how many were removed.
    pub fn forget_deleted_attachment_bytes(&mut self, ids: Option<&[String]>) -> Result<usize> {
        let deleted: Vec<String> = {
            let mut stmt = self
                .conn
                .prepare("SELECT id FROM attachments WHERE deleted_at IS NOT NULL")?;
            stmt.query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let mut removed = 0;
        for id in deleted {
            if ids.is_some_and(|ids| !ids.contains(&id)) {
                continue;
            }
            if std::fs::remove_file(self.attachment_path(&id)?).is_ok() {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// Deletes attachments no note refers to that were left behind (versions before decision
    /// 0015, or a crash before a save). Only those created before `created_before` whose own
    /// note is on this device, and none in `keep` (the open note's). Run it after a complete
    /// sync pass, so a note's newer version that refers to an attachment isn't still on its
    /// way. Returns how many were deleted.
    pub fn sweep_unused_attachments(
        &mut self,
        keep: &HashSet<String>,
        created_before: i64,
    ) -> Result<usize> {
        let candidates: Vec<String> = {
            let mut stmt = self.conn.prepare(
                "SELECT a.id FROM attachments a JOIN notes n ON n.id = a.note_id \
                 WHERE a.deleted_at IS NULL AND a.created_at < ?1",
            )?;
            stmt.query_map([created_before], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?
        };
        let candidates: Vec<String> = candidates
            .into_iter()
            .filter(|id| !keep.contains(id))
            .collect();
        self.delete_unused_attachments(&candidates, false)
    }

    fn has_legacy_locked(&self) -> Result<bool> {
        Ok(self.conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM notes WHERE locked IS NOT NULL AND deleted_at IS NULL)",
            [],
            |r| r.get(0),
        )?)
    }

    // endregion

    // region Backups and shared notes

    fn all_records(&self) -> Result<BackupContents> {
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {FOLDER_COLUMNS} FROM folders"))?;
        let folders: Vec<Folder> = stmt
            .query_map([], folder)?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = self.conn.prepare("SELECT id FROM notes")?;
        let ids: Vec<String> = stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?;
        let notes = ids
            .iter()
            .map(|id| self.note(id))
            .collect::<Result<Vec<_>>>()?;
        let mut stmt = self
            .conn
            .prepare(&format!("SELECT {ATTACHMENT_COLUMNS} FROM attachments"))?;
        let attachments: Vec<Attachment> = stmt
            .query_map([], attachment)?
            .collect::<rusqlite::Result<_>>()?;
        let smart_folders = self.smart_folder_rows("", &[])?;
        let note_count = notes.iter().filter(|n| n.deleted_at.is_none()).count() as i32;
        Ok(BackupContents {
            manifest: BackupManifest {
                format: BACKUP_FORMAT.into(),
                version: BACKUP_VERSION,
                exported_at: self.now(),
                note_count,
                app: String::new(),
            },
            folders,
            notes,
            attachments,
            smart_folders,
        })
    }

    /// Exports everything to a backup file. With `password_key` (the password-wrapped data key)
    /// the backup is encrypted, otherwise it is a plain zip. Returns the number of notes.
    pub fn export_backup(
        &self,
        target: &Path,
        app: &str,
        password_key: Option<&PasswordWrappedKey>,
    ) -> Result<u32> {
        let mut contents = self.all_records()?;
        contents.manifest.app = app.to_owned();
        let encryption = match password_key {
            Some(key) => BackupEncryption::Password {
                data_key: &self.key,
                key,
            },
            None => BackupEncryption::None,
        };
        backup::export_backup_file(
            target,
            &contents,
            |a| {
                self.attachment_bytes(&a.id)
                    .map_err(|e| opennotes_core::Error::Io(e.to_string()))
            },
            encryption,
        )?;
        Ok(contents.manifest.note_count as u32)
    }

    /// Merges a backup: records are matched by id, the newer version wins, so importing the same
    /// backup twice is harmless. Encrypted backups need `password`.
    pub fn import_backup(
        &mut self,
        source: &Path,
        password: Option<&str>,
        temp_dir: &Path,
    ) -> Result<ImportResult> {
        let unlock = match password {
            Some(p) => BackupUnlock::Password(p),
            None => BackupUnlock::None,
        };
        let contents = {
            let this = &*self;
            backup::import_backup_file(source, BACKUP_FORMAT, unlock, temp_dir, |id, reader| {
                let path = this
                    .attachment_path(id)
                    .map_err(|e| opennotes_core::Error::Io(e.to_string()))?;
                if !path.exists() {
                    let mut bytes = Vec::new();
                    reader.read_to_end(&mut bytes)?;
                    this.write_attachment_bytes(id, &bytes)
                        .map_err(|e| opennotes_core::Error::Io(e.to_string()))?;
                }
                Ok(())
            })?
        };
        self.transaction(|s| {
            let mut result = ImportResult {
                folders: contents.folders.len() as u32,
                ..Default::default()
            };
            for f in &contents.folders {
                match s.folder(&f.id) {
                    Ok(local) if f.updated_at <= local.updated_at => {}
                    _ => s.put_folder(f)?,
                }
            }
            for f in &contents.smart_folders {
                match s.smart_folder(&f.id) {
                    Ok(local) if f.updated_at <= local.updated_at => {}
                    _ => s.put_smart_folder(f)?,
                }
            }
            for a in &contents.attachments {
                if s.attachment(&a.id).is_err() {
                    s.put_attachment(a)?;
                }
            }
            for note in &contents.notes {
                match s.note(&note.id) {
                    Err(StoreError::NotFound) => {
                        s.import_note(note)?;
                        result.notes_added += 1;
                    }
                    Ok(local) if note.is_newer_than(&local) => {
                        s.import_note(note)?;
                        result.notes_updated += 1;
                    }
                    Ok(_) => {}
                    Err(e) => return Err(e),
                }
            }
            Ok(result)
        })
    }

    /// Writes a shared note file (`.opennote`): the note with its attachments, always plain.
    pub fn export_shared_note(&self, note_id: &str, target: &Path, app: &str) -> Result<()> {
        let document = self.document(note_id)?;
        let summary = self.note_summary(note_id)?;
        let referenced: HashSet<String> = document.attachment_ids().into_iter().collect();
        let attachments: Vec<Attachment> = self
            .attachments_of(note_id)?
            .into_iter()
            .filter(|a| referenced.contains(&a.id))
            .map(|a| Attachment {
                encrypted: false,
                ..a
            })
            .collect();
        let note = Note {
            id: note_id.to_owned(),
            folder_id: None,
            document,
            pinned: false,
            created_at: summary.created_at,
            updated_at: summary.updated_at,
            trashed_at: None,
            locked: None,
            deleted_at: None,
            revision: 1,
        };
        let contents = BackupContents {
            manifest: BackupManifest {
                format: NOTE_FORMAT.into(),
                version: BACKUP_VERSION,
                exported_at: self.now(),
                note_count: 1,
                app: app.to_owned(),
            },
            folders: Vec::new(),
            notes: vec![note],
            attachments,
            smart_folders: Vec::new(),
        };
        backup::export_backup_file(
            target,
            &contents,
            |a| {
                self.attachment_bytes(&a.id)
                    .map_err(|e| opennotes_core::Error::Io(e.to_string()))
            },
            BackupEncryption::None,
        )?;
        Ok(())
    }

    /// Imports a shared note as a new, independent note (new ids) in `folder_id`; returns its id.
    pub fn import_shared_note(
        &mut self,
        source: &Path,
        folder_id: Option<&str>,
        temp_dir: &Path,
    ) -> Result<String> {
        let mut blobs: HashMap<String, Vec<u8>> = HashMap::new();
        let contents = backup::import_backup_file(
            source,
            NOTE_FORMAT,
            BackupUnlock::None,
            temp_dir,
            |id, reader| {
                let mut bytes = Vec::new();
                reader.read_to_end(&mut bytes)?;
                blobs.insert(id.to_owned(), bytes);
                Ok(())
            },
        )?;
        let note = contents
            .notes
            .into_iter()
            .next()
            .ok_or(StoreError::NotFound)?;
        let id = self.create_note(folder_id, &NoteDocument::empty_note())?;
        let mut new_ids: HashMap<String, String> = HashMap::new();
        for a in &contents.attachments {
            if let Some(bytes) = blobs.get(&a.id) {
                let saved =
                    self.add_attachment(&id, bytes, &a.mime_type, &a.file_name, a.width, a.height)?;
                new_ids.insert(a.id.clone(), saved.id);
            }
        }
        let document = note
            .document
            .map_attachment_ids(|old| new_ids.get(old).cloned().unwrap_or_else(|| old.to_owned()));
        self.save_document(&id, &document)?;
        Ok(id)
    }

    // endregion
}

fn parent_pairs(folders: &[Folder]) -> Vec<(String, Option<String>)> {
    folders
        .iter()
        .map(|f| (f.id.clone(), f.parent_id.clone()))
        .collect()
}
