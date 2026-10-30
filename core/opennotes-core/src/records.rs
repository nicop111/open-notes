//! Records: the units of storage, backup and (later) sync (spec/FORMAT.md, "Records").
//!
//! Timestamps are Unix epoch milliseconds. `deleted_at` marks a tombstone, `revision` counts
//! local changes. Optional fields are omitted from JSON when `None`.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::model::{NoteDocument, new_id};
use crate::smart_filter::SmartFilter;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
    #[serde(default)]
    pub sort_order: i32,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Note {
    #[serde(default = "new_id")]
    pub id: String,
    /// `None` = the implicit default "Notes" folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_id: Option<String>,
    pub document: NoteDocument,
    #[serde(default)]
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    /// Set while the note is in "Recently Deleted".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trashed_at: Option<i64>,
    /// Legacy per-note lock (spec/CRYPTO.md); new data never contains it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub locked: Option<LockedContent>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub revision: i64,
}

impl Note {
    pub fn title(&self) -> String {
        match &self.locked {
            Some(locked) => locked.title.clone(),
            None => self.document.title(),
        }
    }

    pub fn is_newer_than(&self, other: &Note) -> bool {
        is_newer(
            self.updated_at,
            self.revision,
            other.updated_at,
            other.revision,
        )
    }
}

/// Last-writer-wins rule for imports (and, initially, sync): the newer `updatedAt` wins, then
/// the higher `revision`.
pub fn is_newer(
    updated_at: i64,
    revision: i64,
    other_updated_at: i64,
    other_revision: i64,
) -> bool {
    updated_at > other_updated_at || (updated_at == other_updated_at && revision > other_revision)
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attachment {
    #[serde(default = "new_id")]
    pub id: String,
    pub note_id: String,
    pub mime_type: String,
    pub file_name: String,
    pub byte_size: i64,
    /// Hex SHA-256 of the plain content.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    /// Legacy: the bytes were encrypted with a locked note's key.
    #[serde(default)]
    pub encrypted: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SmartFolder {
    #[serde(default = "new_id")]
    pub id: String,
    pub name: String,
    pub filter: SmartFilter,
    pub created_at: i64,
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub revision: i64,
}

/// Shortest, default and longest clip lifetime (FORMAT.md, "Clip").
pub const CLIP_MIN_LIFETIME_MINUTES: i32 = 1;
pub const CLIP_DEFAULT_LIFETIME_MINUTES: i32 = 24 * 60;
pub const CLIP_MAX_LIFETIME_MINUTES: i32 = 30 * 24 * 60;
/// Lifetimes clients offer (minutes): 1 minute to 1 month (30 days).
pub const CLIP_LIFETIME_CHOICES: [i32; 14] = [
    1,
    5,
    15,
    30,
    60,
    2 * 60,
    6 * 60,
    12 * 60,
    24 * 60,
    2 * 24 * 60,
    3 * 24 * 60,
    7 * 24 * 60,
    14 * 24 * 60,
    30 * 24 * 60,
];
/// Longest clip text in UTF-8 bytes.
pub const CLIP_MAX_BYTES: usize = 1024 * 1024;

/// The file of a file clip (FORMAT.md, "Clip"). Its bytes are the blob with the clip's id.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipFile {
    pub file_name: String,
    pub mime_type: String,
    pub byte_size: i64,
    /// Hex SHA-256 of the plain content.
    pub sha256: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<i32>,
}

impl ClipFile {
    pub fn is_image(&self) -> bool {
        self.mime_type.starts_with("image/")
    }
}

/// A snippet on the clipboard pinboard that expires (FORMAT.md, "Clip"): text, or a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Clip {
    #[serde(default = "new_id")]
    pub id: String,
    #[serde(default)]
    pub text: String,
    /// Set for a file clip (`text` is empty then).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<ClipFile>,
    pub created_at: i64,
    /// Creation or the last "push to top"; lists show the newest first.
    pub updated_at: i64,
    pub expires_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<i64>,
    #[serde(default)]
    pub revision: i64,
}

impl Clip {
    /// A new clip living `lifetime_minutes` (clamped) from `now`.
    pub fn new(text: String, now: i64, lifetime_minutes: i32) -> Clip {
        Clip {
            id: new_id(),
            text,
            file: None,
            created_at: now,
            updated_at: now,
            expires_at: now + clip_lifetime_ms(lifetime_minutes),
            deleted_at: None,
            revision: 1,
        }
    }

    pub fn is_expired(&self, now: i64) -> bool {
        self.expires_at <= now
    }

    /// "Push to top": moves the clip to the top and restarts its lifetime.
    pub fn push_to_top(&mut self, now: i64, lifetime_minutes: i32) {
        self.updated_at = now;
        self.expires_at = now + clip_lifetime_ms(lifetime_minutes);
        self.revision += 1;
    }

    /// Turns the clip into a tombstone (text and file removed, expiry kept).
    pub fn delete(&mut self, now: i64) {
        self.text.clear();
        self.file = None;
        self.deleted_at = Some(now);
        self.updated_at = self.updated_at.max(now);
        self.revision += 1;
    }
}

/// A lifetime in minutes clamped to 1–43200 (30 days), in milliseconds.
pub fn clip_lifetime_ms(minutes: i32) -> i64 {
    i64::from(minutes.clamp(CLIP_MIN_LIFETIME_MINUTES, CLIP_MAX_LIFETIME_MINUTES)) * 60_000
}

/// Sort field of a note list (FORMAT.md, "Settings"). Unknown values read as [`ListSort::Edited`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ListSort {
    #[default]
    Edited,
    Created,
    Title,
}

impl ListSort {
    pub fn as_str(self) -> &'static str {
        match self {
            ListSort::Edited => "edited",
            ListSort::Created => "created",
            ListSort::Title => "title",
        }
    }

    pub fn parse(name: &str) -> ListSort {
        match name {
            "created" => ListSort::Created,
            "title" => ListSort::Title,
            _ => ListSort::Edited,
        }
    }
}

impl Serialize for ListSort {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ListSort {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(ListSort::parse(&String::deserialize(d)?))
    }
}

fn yes() -> bool {
    true
}

/// How one note list is sorted and grouped.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListView {
    #[serde(default)]
    pub sort: ListSort,
    #[serde(default = "yes")]
    pub group: bool,
}

impl Default for ListView {
    fn default() -> Self {
        ListView {
            sort: ListSort::Edited,
            group: true,
        }
    }
}

/// Keys of [`Settings::views`].
pub mod list_key {
    pub const ALL: &str = "all";
    pub const NOTES: &str = "notes";
    pub const TRASH: &str = "trash";

    pub fn folder(id: &str) -> String {
        format!("folder:{id}")
    }

    pub fn smart_folder(id: &str) -> String {
        format!("smart:{id}")
    }

    pub fn tag(tag: &str) -> String {
        format!("tag:{}", tag.to_lowercase())
    }
}

/// The fixed id of the one settings record.
pub const SETTINGS_ID: &str = "settings";

fn settings_id() -> String {
    SETTINGS_ID.into()
}

/// Preferences synced between a user's devices (FORMAT.md, "Settings"). Every preference is
/// optional: `None` means the default (see the accessors), and devices only write what the user
/// changed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "settings_id")]
    pub id: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_lifetime_minutes: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show_subfolder_notes: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_with_title: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_checked_items: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clean_links: Option<bool>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub views: BTreeMap<String, ListView>,
    #[serde(default)]
    pub revision: i64,
}

impl Settings {
    /// Settings with nothing set yet.
    pub fn empty() -> Settings {
        Settings {
            id: settings_id(),
            ..Settings::default()
        }
    }

    /// Clip lifetime in minutes (default 1440 = 24 hours), clamped to 1–43200 (30 days).
    pub fn clip_lifetime_minutes(&self) -> i32 {
        self.clip_lifetime_minutes
            .unwrap_or(CLIP_DEFAULT_LIFETIME_MINUTES)
            .clamp(CLIP_MIN_LIFETIME_MINUTES, CLIP_MAX_LIFETIME_MINUTES)
    }

    pub fn show_subfolder_notes(&self) -> bool {
        self.show_subfolder_notes.unwrap_or(true)
    }

    pub fn start_with_title(&self) -> bool {
        self.start_with_title.unwrap_or(true)
    }

    pub fn sort_checked_items(&self) -> bool {
        self.sort_checked_items.unwrap_or(false)
    }

    /// "Cleanup links": remove tracking parameters from pasted addresses.
    pub fn clean_links(&self) -> bool {
        self.clean_links.unwrap_or(true)
    }

    /// The view of the list `key` ([`list_key`]), or the default.
    pub fn view(&self, key: &str) -> ListView {
        self.views.get(key).copied().unwrap_or_default()
    }
}

fn default_kdf() -> String {
    "pbkdf2-sha256".into()
}

fn default_cipher() -> String {
    "aes-256-gcm".into()
}

fn one() -> i32 {
    1
}

/// Legacy encrypted body of a locked note (spec/CRYPTO.md, "Legacy: locked notes").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LockedContent {
    #[serde(default = "one")]
    pub version: i32,
    #[serde(default = "default_kdf")]
    pub kdf: String,
    pub iterations: i32,
    pub salt: String,
    #[serde(default = "default_cipher")]
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
    pub title: String,
}

/// `format` of a full backup archive.
pub const BACKUP_FORMAT: &str = "open-notes-backup";
/// `format` of a shared single note (`.opennote`).
pub const NOTE_FORMAT: &str = "open-notes-note";
pub const NOTE_MIME_TYPE: &str = "application/vnd.opennotes.note+zip";
pub const BACKUP_VERSION: i32 = 1;

fn backup_format() -> String {
    BACKUP_FORMAT.into()
}

fn backup_version() -> i32 {
    BACKUP_VERSION
}

/// `manifest.json` of a backup archive or `.opennote` file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupManifest {
    #[serde(default = "backup_format")]
    pub format: String,
    #[serde(default = "backup_version")]
    pub version: i32,
    pub exported_at: i64,
    pub note_count: i32,
    /// Name of the writing app, e.g. `open-notes-android`.
    #[serde(default)]
    pub app: String,
}
