//! Records: the units of storage, backup and (later) sync (spec/FORMAT.md, "Records").
//!
//! Timestamps are Unix epoch milliseconds. `deleted_at` marks a tombstone, `revision` counts
//! local changes. Optional fields are omitted from JSON when `None`.

use serde::{Deserialize, Serialize};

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
