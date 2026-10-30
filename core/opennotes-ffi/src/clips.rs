//! Clipboard clips and the synced settings record (FORMAT.md, "Clip" and "Settings").

use std::collections::HashMap;

use crate::{Result, core};
use core::records as r;

/// The file of a file clip (decision 0018); its bytes are stored under the clip's id.
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ClipFile {
    pub file_name: String,
    pub mime_type: String,
    pub byte_size: i64,
    pub sha256: String,
    pub width: Option<i32>,
    pub height: Option<i32>,
}

impl From<r::ClipFile> for ClipFile {
    fn from(f: r::ClipFile) -> Self {
        ClipFile {
            file_name: f.file_name,
            mime_type: f.mime_type,
            byte_size: f.byte_size,
            sha256: f.sha256,
            width: f.width,
            height: f.height,
        }
    }
}

impl From<ClipFile> for r::ClipFile {
    fn from(f: ClipFile) -> Self {
        r::ClipFile {
            file_name: f.file_name,
            mime_type: f.mime_type,
            byte_size: f.byte_size,
            sha256: f.sha256,
            width: f.width,
            height: f.height,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Clip {
    pub id: String,
    pub text: String,
    /// Set for a file clip (`text` is empty then).
    pub file: Option<ClipFile>,
    pub created_at: i64,
    pub updated_at: i64,
    pub expires_at: i64,
    pub deleted_at: Option<i64>,
    pub revision: i64,
}

impl From<r::Clip> for Clip {
    fn from(c: r::Clip) -> Self {
        Clip {
            id: c.id,
            text: c.text,
            file: c.file.map(Into::into),
            created_at: c.created_at,
            updated_at: c.updated_at,
            expires_at: c.expires_at,
            deleted_at: c.deleted_at,
            revision: c.revision,
        }
    }
}

impl From<Clip> for r::Clip {
    fn from(c: Clip) -> Self {
        r::Clip {
            id: c.id,
            text: c.text,
            file: c.file.map(Into::into),
            created_at: c.created_at,
            updated_at: c.updated_at,
            expires_at: c.expires_at,
            deleted_at: c.deleted_at,
            revision: c.revision,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Enum)]
pub enum ListSort {
    Edited,
    Created,
    Title,
}

impl From<r::ListSort> for ListSort {
    fn from(s: r::ListSort) -> Self {
        match s {
            r::ListSort::Edited => ListSort::Edited,
            r::ListSort::Created => ListSort::Created,
            r::ListSort::Title => ListSort::Title,
        }
    }
}

impl From<ListSort> for r::ListSort {
    fn from(s: ListSort) -> Self {
        match s {
            ListSort::Edited => r::ListSort::Edited,
            ListSort::Created => r::ListSort::Created,
            ListSort::Title => r::ListSort::Title,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, uniffi::Record)]
pub struct ListView {
    pub sort: ListSort,
    pub group: bool,
}

impl From<r::ListView> for ListView {
    fn from(v: r::ListView) -> Self {
        ListView {
            sort: v.sort.into(),
            group: v.group,
        }
    }
}

impl From<ListView> for r::ListView {
    fn from(v: ListView) -> Self {
        r::ListView {
            sort: v.sort.into(),
            group: v.group,
        }
    }
}

/// The settings record as stored: `None` = not set (the default applies, see the
/// `settings_*` functions).
#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct Settings {
    pub created_at: i64,
    pub updated_at: i64,
    pub clip_lifetime_minutes: Option<i32>,
    pub show_subfolder_notes: Option<bool>,
    pub start_with_title: Option<bool>,
    pub sort_checked_items: Option<bool>,
    pub clean_links: Option<bool>,
    pub views: HashMap<String, ListView>,
    pub revision: i64,
}

impl From<r::Settings> for Settings {
    fn from(s: r::Settings) -> Self {
        Settings {
            created_at: s.created_at,
            updated_at: s.updated_at,
            clip_lifetime_minutes: s.clip_lifetime_minutes,
            show_subfolder_notes: s.show_subfolder_notes,
            start_with_title: s.start_with_title,
            sort_checked_items: s.sort_checked_items,
            clean_links: s.clean_links,
            views: s.views.into_iter().map(|(k, v)| (k, v.into())).collect(),
            revision: s.revision,
        }
    }
}

impl From<Settings> for r::Settings {
    fn from(s: Settings) -> Self {
        r::Settings {
            id: r::SETTINGS_ID.into(),
            created_at: s.created_at,
            updated_at: s.updated_at,
            clip_lifetime_minutes: s.clip_lifetime_minutes,
            show_subfolder_notes: s.show_subfolder_notes,
            start_with_title: s.start_with_title,
            sort_checked_items: s.sort_checked_items,
            clean_links: s.clean_links,
            views: s.views.into_iter().map(|(k, v)| (k, v.into())).collect(),
            revision: s.revision,
        }
    }
}

/// A new clip living `lifetime_minutes` (clamped to 1–43200) from `now`.
#[uniffi::export]
pub fn new_clip(text: String, now: i64, lifetime_minutes: i32) -> Clip {
    r::Clip::new(text, now, lifetime_minutes).into()
}

/// A new file clip living `lifetime_minutes` from `now`; store `bytes` under its id first.
#[uniffi::export]
pub fn new_file_clip(file: ClipFile, now: i64, lifetime_minutes: i32) -> Clip {
    let mut clip = r::Clip::new(String::new(), now, lifetime_minutes);
    clip.file = Some(file.into());
    clip.into()
}

/// The clip moved to the top with a restarted lifetime (revision + 1).
#[uniffi::export]
pub fn clip_pushed_to_top(clip: Clip, now: i64, lifetime_minutes: i32) -> Clip {
    let mut c = r::Clip::from(clip);
    c.push_to_top(now, lifetime_minutes);
    c.into()
}

/// The clip as a tombstone (text and file removed, expiry kept, revision + 1).
#[uniffi::export]
pub fn clip_deleted(clip: Clip, now: i64) -> Clip {
    let mut c = r::Clip::from(clip);
    c.delete(now);
    c.into()
}

/// Lifetimes clients offer, in minutes (1 minute to 30 days).
#[uniffi::export]
pub fn clip_lifetime_choices() -> Vec<i32> {
    r::CLIP_LIFETIME_CHOICES.to_vec()
}

/// Longest clip text in UTF-8 bytes.
#[uniffi::export]
pub fn clip_max_bytes() -> u32 {
    r::CLIP_MAX_BYTES as u32
}

/// An empty settings record (nothing set).
#[uniffi::export]
pub fn empty_settings() -> Settings {
    r::Settings::empty().into()
}

#[uniffi::export]
pub fn decode_settings(json: String) -> Result<Settings> {
    Ok(core::codec::decode::<r::Settings>(&json)?.into())
}

#[uniffi::export]
pub fn encode_settings(settings: Settings) -> Result<String> {
    Ok(core::codec::encode(&r::Settings::from(settings))?)
}

/// Clip lifetime in minutes with the default (1440) applied and clamped to 1–43200.
#[uniffi::export]
pub fn settings_clip_lifetime_minutes(settings: Settings) -> i32 {
    r::Settings::from(settings).clip_lifetime_minutes()
}

#[uniffi::export]
pub fn settings_show_subfolder_notes(settings: Settings) -> bool {
    r::Settings::from(settings).show_subfolder_notes()
}

#[uniffi::export]
pub fn settings_start_with_title(settings: Settings) -> bool {
    r::Settings::from(settings).start_with_title()
}

#[uniffi::export]
pub fn settings_sort_checked_items(settings: Settings) -> bool {
    r::Settings::from(settings).sort_checked_items()
}

#[uniffi::export]
pub fn settings_clean_links(settings: Settings) -> bool {
    r::Settings::from(settings).clean_links()
}

/// The view of list `key` (see the `list_key_*` functions), or the default.
#[uniffi::export]
pub fn settings_view(settings: Settings, key: String) -> ListView {
    r::Settings::from(settings).view(&key).into()
}

#[uniffi::export]
pub fn list_key_all() -> String {
    r::list_key::ALL.into()
}

#[uniffi::export]
pub fn list_key_notes() -> String {
    r::list_key::NOTES.into()
}

#[uniffi::export]
pub fn list_key_trash() -> String {
    r::list_key::TRASH.into()
}

#[uniffi::export]
pub fn list_key_folder(id: String) -> String {
    r::list_key::folder(&id)
}

#[uniffi::export]
pub fn list_key_smart_folder(id: String) -> String {
    r::list_key::smart_folder(&id)
}

#[uniffi::export]
pub fn list_key_tag(tag: String) -> String {
    r::list_key::tag(&tag)
}
