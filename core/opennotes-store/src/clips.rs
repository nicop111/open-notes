//! The clipboard pinboard (expiring text snippets) and the synced settings record
//! (spec/FORMAT.md, "Clip" and "Settings"; decision 0010).
//!
//! Expired clips are deleted completely – row, sync state and kept envelopes – by
//! [`Store::purge_expired_clips`]; callers run it on a timer ([`Store::next_clip_expiry`]) and the
//! lists never show expired clips in between.

use opennotes_core::files;
use opennotes_core::search::{self, TextMatch};
use opennotes_core::records::{CLIP_MAX_BYTES, Clip, ClipFile, SETTINGS_ID, Settings};
use opennotes_sync::names::record_type;
use rusqlite::{OptionalExtension, Row, params};
use sha2::{Digest, Sha256};

use crate::{Result, Store, StoreError};

/// Tables added in schema version 3.
pub(crate) const SCHEMA_V3: &str = "
CREATE TABLE clips (
    id TEXT PRIMARY KEY NOT NULL,
    text TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL,
    deleted_at INTEGER,
    revision INTEGER NOT NULL,
    synced_revision INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX clips_expiry ON clips(expires_at);
CREATE TABLE settings (
    id TEXT PRIMARY KEY NOT NULL,
    content TEXT NOT NULL,
    revision INTEGER NOT NULL,
    synced_revision INTEGER NOT NULL DEFAULT 0
);
";

/// Schema version 4: file clips (decision 0018); `file` holds the clip's `file` as JSON.
pub(crate) const SCHEMA_V4: &str = "ALTER TABLE clips ADD COLUMN file TEXT;";

pub(crate) const CLIP_COLUMNS: &str =
    "id, text, created_at, updated_at, expires_at, deleted_at, revision, file";

pub(crate) fn clip(row: &Row) -> rusqlite::Result<Clip> {
    let file: Option<String> = row.get(7)?;
    Ok(Clip {
        id: row.get(0)?,
        text: row.get(1)?,
        file: file.and_then(|json| serde_json::from_str(&json).ok()),
        created_at: row.get(2)?,
        updated_at: row.get(3)?,
        expires_at: row.get(4)?,
        deleted_at: row.get(5)?,
        revision: row.get(6)?,
    })
}

fn invalid(message: &str) -> StoreError {
    StoreError::Core(opennotes_core::Error::InvalidData(message.into()))
}

/// Refuses files over 100 MiB (FORMAT.md, "Files").
pub(crate) fn check_file_size(byte_size: u64) -> Result<()> {
    if files::is_allowed_size(byte_size) {
        Ok(())
    } else {
        Err(StoreError::TooLarge)
    }
}

impl Store {
    // region Clips

    /// Living clips, newest first (expired ones are left out even before the purge).
    pub fn clips(&self) -> Result<Vec<Clip>> {
        let mut stmt = self.conn.prepare(&format!(
            "SELECT {CLIP_COLUMNS} FROM clips WHERE deleted_at IS NULL AND expires_at > ?1 \
             ORDER BY updated_at DESC, id"
        ))?;
        let clips = stmt
            .query_map([self.now()], clip)?
            .collect::<rusqlite::Result<_>>()?;
        Ok(clips)
    }

    /// Living clips matching `query` (core `search::match_clip`: text, or a file clip's name),
    /// newest first, each with its match.
    pub fn search_clips(&self, query: &str) -> Result<Vec<(Clip, TextMatch)>> {
        Ok(self
            .clips()?
            .into_iter()
            .filter_map(|c| search::match_clip(&c, query).map(|m| (c, m)))
            .collect())
    }

    pub fn clip(&self, id: &str) -> Result<Clip> {
        self.conn
            .query_row(
                &format!("SELECT {CLIP_COLUMNS} FROM clips WHERE id = ?1"),
                [id],
                clip,
            )
            .optional()?
            .ok_or(StoreError::NotFound)
    }

    /// Writes a clip; a tombstone loses its file's bytes.
    pub(crate) fn put_clip(&self, c: &Clip) -> Result<()> {
        let file = c
            .file
            .as_ref()
            .map(serde_json::to_string)
            .transpose()
            .map_err(opennotes_core::Error::from)?;
        self.conn.execute(
            &format!(
                "INSERT INTO clips ({CLIP_COLUMNS}) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
                 ON CONFLICT(id) DO UPDATE SET text = excluded.text, created_at = excluded.created_at, \
                 updated_at = excluded.updated_at, expires_at = excluded.expires_at, \
                 deleted_at = excluded.deleted_at, revision = excluded.revision, file = excluded.file"
            ),
            params![
                c.id,
                c.text,
                c.created_at,
                c.updated_at,
                c.expires_at,
                c.deleted_at,
                c.revision,
                file
            ],
        )?;
        if c.deleted_at.is_some() {
            self.remove_attachment_file(&c.id)?;
        }
        Ok(())
    }

    /// Pins `text` to the clipboard with the lifetime from the settings. Blank text and text over
    /// 1 MiB are refused.
    pub fn add_clip(&mut self, text: &str) -> Result<Clip> {
        if opennotes_core::text::is_blank(text) {
            return Err(invalid("the text is empty"));
        }
        if text.len() > CLIP_MAX_BYTES {
            return Err(invalid(
                "the text is too long for the clipboard (at most 1 MB)",
            ));
        }
        let clip = Clip::new(
            text.to_owned(),
            self.now(),
            self.settings()?.clip_lifetime_minutes(),
        );
        self.put_clip(&clip)?;
        Ok(clip)
    }

    /// Pins a file to the clipboard (decision 0018): its bytes are stored like an attachment's,
    /// under the clip's id. Files over 100 MiB are refused.
    pub fn add_file_clip(
        &mut self,
        bytes: &[u8],
        mime_type: &str,
        file_name: &str,
        width: Option<i32>,
        height: Option<i32>,
    ) -> Result<Clip> {
        check_file_size(bytes.len() as u64)?;
        let mut clip = Clip::new(
            String::new(),
            self.now(),
            self.settings()?.clip_lifetime_minutes(),
        );
        clip.file = Some(ClipFile {
            file_name: file_name.to_owned(),
            mime_type: mime_type.to_owned(),
            byte_size: bytes.len() as i64,
            sha256: hex::encode(Sha256::digest(bytes)),
            width,
            height,
        });
        self.write_attachment_bytes(&clip.id, bytes)?;
        self.put_clip(&clip)?;
        Ok(clip)
    }

    /// Moves a clip to the top and restarts its lifetime.
    pub fn push_clip(&mut self, id: &str) -> Result<()> {
        let mut clip = self.clip(id)?;
        let lifetime = self.settings()?.clip_lifetime_minutes();
        clip.push_to_top(self.now(), lifetime);
        self.put_clip(&clip)
    }

    /// Deletes a clip: its text is gone at once, the tombstone (for other devices) lives until
    /// the clip would have expired.
    pub fn delete_clip(&mut self, id: &str) -> Result<()> {
        let mut clip = self.clip(id)?;
        clip.delete(self.now());
        self.put_clip(&clip)
    }

    /// Deletes expired clips for good, including their files and what sync kept about them.
    /// Returns how many.
    pub fn purge_expired_clips(&mut self) -> Result<usize> {
        let now = self.now();
        self.transaction(|s| {
            let mut stmt = s
                .conn
                .prepare("SELECT id FROM clips WHERE expires_at <= ?1 AND file IS NOT NULL")?;
            let with_files = stmt
                .query_map([now], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            drop(stmt);
            for id in &with_files {
                s.remove_attachment_file(id)?;
            }
            let n = s
                .conn
                .execute("DELETE FROM clips WHERE expires_at <= ?1", [now])?;
            for table in ["sync_records", "sync_unreadable"] {
                s.conn.execute(
                    &format!(
                        "DELETE FROM {table} WHERE type = ?1 AND id NOT IN (SELECT id FROM clips)"
                    ),
                    [record_type::CLIP],
                )?;
            }
            Ok(n)
        })
    }

    /// When the next clip (or clip tombstone) expires.
    pub fn next_clip_expiry(&self) -> Result<Option<i64>> {
        Ok(self
            .conn
            .query_row("SELECT MIN(expires_at) FROM clips", [], |r| r.get(0))?)
    }

    // endregion

    // region Settings

    /// The synced settings (nothing set if the user never changed one).
    pub fn settings(&self) -> Result<Settings> {
        let row: Option<(String, i64)> = self
            .conn
            .query_row(
                "SELECT content, revision FROM settings WHERE id = ?1",
                [SETTINGS_ID],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        Ok(match row {
            Some((json, revision)) => Settings {
                revision,
                ..opennotes_core::codec::decode(&json)?
            },
            None => Settings::empty(),
        })
    }

    pub(crate) fn put_settings(&self, settings: &Settings) -> Result<()> {
        self.conn.execute(
            "INSERT INTO settings (id, content, revision) VALUES (?1, ?2, ?3) \
             ON CONFLICT(id) DO UPDATE SET content = excluded.content, revision = excluded.revision",
            params![
                SETTINGS_ID,
                opennotes_core::codec::encode(settings)?,
                settings.revision
            ],
        )?;
        Ok(())
    }

    /// Changes the settings with `change` (set only what the user changed) as one local edit.
    pub fn update_settings(&mut self, change: impl FnOnce(&mut Settings)) -> Result<Settings> {
        let now = self.now();
        self.transaction(|s| {
            let mut settings = s.settings()?;
            let before = settings.clone();
            change(&mut settings);
            if settings == before {
                return Ok(settings);
            }
            if settings.created_at == 0 {
                settings.created_at = now;
            }
            settings.updated_at = now;
            settings.revision += 1;
            s.put_settings(&settings)?;
            Ok(settings)
        })
    }

    // endregion
}
