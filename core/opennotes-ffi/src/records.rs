use crate::document::NoteDocument;
use crate::{Result, core};
use core::records as r;
use core::smart_filter as sf;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Folder {
    pub id: String,
    pub name: String,
    pub parent_id: Option<String>,
    pub sort_order: i32,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct LockedContent {
    pub version: i32,
    pub kdf: String,
    pub iterations: i32,
    pub salt: String,
    pub cipher: String,
    pub nonce: String,
    pub ciphertext: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Note {
    pub id: String,
    pub folder_id: Option<String>,
    pub document: NoteDocument,
    pub pinned: bool,
    pub created_at: i64,
    pub updated_at: i64,
    pub trashed_at: Option<i64>,
    pub locked: Option<LockedContent>,
    pub deleted_at: Option<i64>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Attachment {
    pub id: String,
    pub note_id: String,
    pub mime_type: String,
    pub file_name: String,
    pub byte_size: i64,
    pub sha256: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub created_at: i64,
    pub deleted_at: Option<i64>,
    pub encrypted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum DateFilter {
    Today,
    Last7Days,
    Last30Days,
    LastYear,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum TagMatch {
    Any,
    All,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SmartFilter {
    pub tags: Vec<String>,
    pub tag_match: TagMatch,
    pub edited: Option<DateFilter>,
    pub created: Option<DateFilter>,
    pub has_checklist: Option<bool>,
    pub has_attachments: Option<bool>,
    pub pinned: Option<bool>,
    pub has_mentions: Option<bool>,
    pub folder_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct SmartFolder {
    pub id: String,
    pub name: String,
    pub filter: SmartFilter,
    pub created_at: i64,
    pub updated_at: i64,
    pub deleted_at: Option<i64>,
    pub revision: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BackupManifest {
    pub format: String,
    pub version: i32,
    pub exported_at: i64,
    pub note_count: i32,
    pub app: String,
}

/// The facts about a note a smart filter looks at.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FilterCandidate {
    pub folder_id: Option<String>,
    pub tags: Vec<String>,
    pub created_at: i64,
    pub updated_at: i64,
    pub has_checklist: bool,
    pub has_attachments: bool,
    pub pinned: bool,
    pub has_mentions: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct FolderParent {
    pub id: String,
    pub parent_id: Option<String>,
}

macro_rules! same_fields {
    ($a:ty => $b:ty { $($f:ident),+ }) => {
        impl From<$a> for $b {
            fn from(v: $a) -> Self {
                Self { $($f: v.$f.into()),+ }
            }
        }
    };
}

same_fields!(r::Folder => Folder { id, name, parent_id, sort_order, created_at, updated_at, deleted_at, revision });
same_fields!(Folder => r::Folder { id, name, parent_id, sort_order, created_at, updated_at, deleted_at, revision });
same_fields!(r::LockedContent => LockedContent { version, kdf, iterations, salt, cipher, nonce, ciphertext, title });
same_fields!(LockedContent => r::LockedContent { version, kdf, iterations, salt, cipher, nonce, ciphertext, title });
same_fields!(r::Attachment => Attachment { id, note_id, mime_type, file_name, byte_size, sha256, width, height, created_at, deleted_at, encrypted });
same_fields!(Attachment => r::Attachment { id, note_id, mime_type, file_name, byte_size, sha256, width, height, created_at, deleted_at, encrypted });
same_fields!(r::BackupManifest => BackupManifest { format, version, exported_at, note_count, app });
same_fields!(BackupManifest => r::BackupManifest { format, version, exported_at, note_count, app });
same_fields!(FilterCandidate => sf::FilterCandidate { folder_id, tags, created_at, updated_at, has_checklist, has_attachments, pinned, has_mentions });

impl From<sf::DateFilter> for DateFilter {
    fn from(d: sf::DateFilter) -> Self {
        match d {
            sf::DateFilter::Today => DateFilter::Today,
            sf::DateFilter::Last7Days => DateFilter::Last7Days,
            sf::DateFilter::Last30Days => DateFilter::Last30Days,
            sf::DateFilter::LastYear => DateFilter::LastYear,
        }
    }
}

impl From<DateFilter> for sf::DateFilter {
    fn from(d: DateFilter) -> Self {
        match d {
            DateFilter::Today => sf::DateFilter::Today,
            DateFilter::Last7Days => sf::DateFilter::Last7Days,
            DateFilter::Last30Days => sf::DateFilter::Last30Days,
            DateFilter::LastYear => sf::DateFilter::LastYear,
        }
    }
}

impl From<sf::TagMatch> for TagMatch {
    fn from(t: sf::TagMatch) -> Self {
        match t {
            sf::TagMatch::Any => TagMatch::Any,
            sf::TagMatch::All => TagMatch::All,
        }
    }
}

impl From<TagMatch> for sf::TagMatch {
    fn from(t: TagMatch) -> Self {
        match t {
            TagMatch::Any => sf::TagMatch::Any,
            TagMatch::All => sf::TagMatch::All,
        }
    }
}

impl From<sf::SmartFilter> for SmartFilter {
    fn from(f: sf::SmartFilter) -> Self {
        SmartFilter {
            tags: f.tags,
            tag_match: f.tag_match.into(),
            edited: f.edited.map(Into::into),
            created: f.created.map(Into::into),
            has_checklist: f.has_checklist,
            has_attachments: f.has_attachments,
            pinned: f.pinned,
            has_mentions: f.has_mentions,
            folder_ids: f.folder_ids,
        }
    }
}

impl From<SmartFilter> for sf::SmartFilter {
    fn from(f: SmartFilter) -> Self {
        sf::SmartFilter {
            tags: f.tags,
            tag_match: f.tag_match.into(),
            edited: f.edited.map(Into::into),
            created: f.created.map(Into::into),
            has_checklist: f.has_checklist,
            has_attachments: f.has_attachments,
            pinned: f.pinned,
            has_mentions: f.has_mentions,
            folder_ids: f.folder_ids,
        }
    }
}

impl From<r::SmartFolder> for SmartFolder {
    fn from(s: r::SmartFolder) -> Self {
        SmartFolder {
            id: s.id,
            name: s.name,
            filter: s.filter.into(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            deleted_at: s.deleted_at,
            revision: s.revision,
        }
    }
}

impl From<SmartFolder> for r::SmartFolder {
    fn from(s: SmartFolder) -> Self {
        r::SmartFolder {
            id: s.id,
            name: s.name,
            filter: s.filter.into(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            deleted_at: s.deleted_at,
            revision: s.revision,
        }
    }
}

impl From<r::Note> for Note {
    fn from(n: r::Note) -> Self {
        Note {
            id: n.id,
            folder_id: n.folder_id,
            document: n.document.into(),
            pinned: n.pinned,
            created_at: n.created_at,
            updated_at: n.updated_at,
            trashed_at: n.trashed_at,
            locked: n.locked.map(Into::into),
            deleted_at: n.deleted_at,
            revision: n.revision,
        }
    }
}

impl TryFrom<Note> for r::Note {
    type Error = crate::CoreError;

    fn try_from(n: Note) -> Result<Self> {
        Ok(r::Note {
            id: n.id,
            folder_id: n.folder_id,
            document: n.document.try_into()?,
            pinned: n.pinned,
            created_at: n.created_at,
            updated_at: n.updated_at,
            trashed_at: n.trashed_at,
            locked: n.locked.map(Into::into),
            deleted_at: n.deleted_at,
            revision: n.revision,
        })
    }
}

#[uniffi::export]
pub fn decode_smart_filter(json: String) -> Result<SmartFilter> {
    Ok(core::codec::decode::<sf::SmartFilter>(&json)?.into())
}

#[uniffi::export]
pub fn encode_smart_filter(filter: SmartFilter) -> Result<String> {
    Ok(core::codec::encode(&sf::SmartFilter::from(filter))?)
}

#[uniffi::export]
pub fn smart_filter_matches(filter: SmartFilter, note: FilterCandidate, now: i64) -> bool {
    sf::SmartFilter::from(filter).matches(&note.into(), now)
}

#[uniffi::export]
pub fn decode_locked_content(json: String) -> Result<LockedContent> {
    Ok(core::codec::decode::<r::LockedContent>(&json)?.into())
}

#[uniffi::export]
pub fn encode_locked_content(locked: LockedContent) -> Result<String> {
    Ok(core::codec::encode(&r::LockedContent::from(locked))?)
}

/// Last-writer-wins: the newer `updatedAt` wins, then the higher `revision`.
#[uniffi::export]
pub fn record_is_newer(
    updated_at: i64,
    revision: i64,
    other_updated_at: i64,
    other_revision: i64,
) -> bool {
    r::is_newer(updated_at, revision, other_updated_at, other_revision)
}

fn pairs(parents: Vec<FolderParent>) -> Vec<(String, Option<String>)> {
    parents.into_iter().map(|p| (p.id, p.parent_id)).collect()
}

/// `root_id` and all folders nested below it, breadth first.
#[uniffi::export]
pub fn folder_subtree(root_id: String, parents: Vec<FolderParent>) -> Vec<String> {
    core::folders::folder_subtree(&root_id, &pairs(parents))
}

/// Folder ids from the top level down to `folder_id`; with `below`, starting just under it.
#[uniffi::export]
pub fn folder_path(
    folder_id: String,
    parents: Vec<FolderParent>,
    below: Option<String>,
) -> Vec<String> {
    core::folders::folder_path(&folder_id, &pairs(parents), below.as_deref())
}

/// One sibling folder in display order, for [`reorder_folders`].
#[derive(uniffi::Record)]
pub struct FolderOrder {
    pub id: String,
    pub sort_order: i32,
}

/// Moves `moved_id` to position `to` among its siblings; returns the folders whose `sortOrder`
/// changes, with their new value.
#[uniffi::export]
pub fn reorder_folders(siblings: Vec<FolderOrder>, moved_id: String, to: u32) -> Vec<FolderOrder> {
    let pairs: Vec<(String, i32)> = siblings.into_iter().map(|f| (f.id, f.sort_order)).collect();
    core::folders::reorder_siblings(&pairs, &moved_id, to as usize)
        .into_iter()
        .map(|(id, sort_order)| FolderOrder { id, sort_order })
        .collect()
}

/// Group of a note in a list sorted by title: its upper-cased first letter, or `#`.
#[uniffi::export]
pub fn title_group(title: String) -> String {
    core::text::title_group(&title)
}

#[uniffi::export]
pub fn backup_format() -> String {
    r::BACKUP_FORMAT.into()
}

#[uniffi::export]
pub fn note_format() -> String {
    r::NOTE_FORMAT.into()
}

#[uniffi::export]
pub fn note_mime_type() -> String {
    r::NOTE_MIME_TYPE.into()
}
