//! Backup archives and shared notes (spec/FORMAT.md, "Backup archive" and "Shared note file").
//!
//! Both are zip files with `manifest.json`, record lists as JSON and `attachments/<id>` blobs.
//! A backup has `format: open-notes-backup`; a shared note (`.opennote`) has
//! `format: open-notes-note`, exactly one note and no folders or smart folders.

use std::io::{Read, Seek, Write};

use zip::write::{SimpleFileOptions, StreamWriter};
use zip::{ZipArchive, ZipWriter};

use crate::error::{Error, Result};
use crate::records::{
    Attachment, BACKUP_FORMAT, BACKUP_VERSION, BackupManifest, Folder, NOTE_FORMAT, Note,
    SmartFolder,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupContents {
    pub manifest: BackupManifest,
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
    pub attachments: Vec<Attachment>,
    pub smart_folders: Vec<SmartFolder>,
}

/// Attachment ids are UUIDs; anything else could escape a staging directory.
pub fn is_safe_attachment_id(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
}

/// Writes an archive. `attachment_bytes` returns the plain bytes of an attachment, or `None`
/// if they are missing (the blob is then skipped). Tombstoned attachments get no blob.
pub fn write_archive<W: Write>(
    writer: W,
    contents: &BackupContents,
    mut attachment_bytes: impl FnMut(&Attachment) -> Result<Option<Vec<u8>>>,
) -> Result<W> {
    let full_backup = contents.manifest.format == BACKUP_FORMAT;
    let options = SimpleFileOptions::default();
    let mut zip = ZipWriter::new_stream(writer);
    let json = |zip: &mut ZipWriter<StreamWriter<W>>, name: &str, text: String| -> Result<()> {
        zip.start_file(name, options)?;
        zip.write_all(text.as_bytes())?;
        Ok(())
    };
    json(
        &mut zip,
        "manifest.json",
        serde_json::to_string(&contents.manifest)?,
    )?;
    if full_backup {
        json(
            &mut zip,
            "folders.json",
            serde_json::to_string(&contents.folders)?,
        )?;
    }
    json(
        &mut zip,
        "notes.json",
        serde_json::to_string(&contents.notes)?,
    )?;
    json(
        &mut zip,
        "attachments.json",
        serde_json::to_string(&contents.attachments)?,
    )?;
    if full_backup {
        json(
            &mut zip,
            "smartFolders.json",
            serde_json::to_string(&contents.smart_folders)?,
        )?;
    }
    for attachment in contents
        .attachments
        .iter()
        .filter(|a| a.deleted_at.is_none())
    {
        if !is_safe_attachment_id(&attachment.id) {
            return Err(Error::InvalidData(format!(
                "invalid attachment id '{}'",
                attachment.id
            )));
        }
        if let Some(bytes) = attachment_bytes(attachment)? {
            zip.start_file(format!("attachments/{}", attachment.id), options)?;
            zip.write_all(&bytes)?;
        }
    }
    Ok(zip.finish()?.into_inner())
}

/// Reads an archive of the expected `format` ([`BACKUP_FORMAT`] or [`NOTE_FORMAT`]).
/// `on_attachment` receives each blob with its id; blobs with unsafe ids are skipped.
pub fn read_archive<R: Read + Seek>(
    reader: R,
    expected_format: &str,
    mut on_attachment: impl FnMut(&str, &mut dyn Read) -> Result<()>,
) -> Result<BackupContents> {
    let mut zip = ZipArchive::new(reader)?;
    let mut manifest: Option<BackupManifest> = None;
    let (mut folders, mut notes, mut attachments, mut smart_folders) =
        (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    for index in 0..zip.len() {
        let mut entry = zip.by_index(index)?;
        let name = entry.name()?.into_owned();
        let mut text = || -> Result<String> {
            let mut s = String::new();
            entry.read_to_string(&mut s)?;
            Ok(s)
        };
        match name.as_str() {
            "manifest.json" => manifest = Some(serde_json::from_str(&text()?)?),
            "folders.json" => folders = serde_json::from_str(&text()?)?,
            "notes.json" => notes = serde_json::from_str(&text()?)?,
            "attachments.json" => attachments = serde_json::from_str(&text()?)?,
            "smartFolders.json" => smart_folders = serde_json::from_str(&text()?)?,
            _ => {
                if let Some(id) = name.strip_prefix("attachments/")
                    && is_safe_attachment_id(id)
                {
                    on_attachment(id, &mut entry)?;
                }
            }
        }
    }
    let manifest = manifest
        .ok_or_else(|| Error::InvalidData("not an Open Notes archive (no manifest)".into()))?;
    if manifest.format != expected_format {
        return Err(Error::InvalidData(format!(
            "expected format '{expected_format}', found '{}'",
            manifest.format
        )));
    }
    if manifest.version > BACKUP_VERSION {
        return Err(Error::Unsupported(
            "archive was created by a newer version".into(),
        ));
    }
    if expected_format == NOTE_FORMAT && notes.is_empty() {
        return Err(Error::InvalidData("the file contains no note".into()));
    }
    Ok(BackupContents {
        manifest,
        folders,
        notes,
        attachments,
        smart_folders,
    })
}

/// How to protect a backup file written by [`export_backup_file`].
#[cfg(feature = "fs")]
pub enum BackupEncryption<'a> {
    /// A plain zip, readable by anything.
    None,
    /// Encrypted with the data key; `key` (the password-wrapped data key) goes into the header so
    /// the password alone opens the backup on any device.
    Password {
        data_key: &'a [u8],
        key: &'a crate::crypto::PasswordWrappedKey,
    },
}

/// How to open a backup file in [`import_backup_file`].
#[cfg(feature = "fs")]
pub enum BackupUnlock<'a> {
    None,
    Password(&'a str),
    DataKey(&'a [u8]),
}

/// Writes a backup (or `.opennote`) file, streaming; `target` is written atomically.
#[cfg(feature = "fs")]
pub fn export_backup_file(
    target: &std::path::Path,
    contents: &BackupContents,
    attachment_bytes: impl FnMut(&Attachment) -> Result<Option<Vec<u8>>>,
    encryption: BackupEncryption,
) -> Result<()> {
    crate::crypto::write_atomically(target, |out| match encryption {
        BackupEncryption::None => write_archive(out, contents, attachment_bytes).map(|_| ()),
        BackupEncryption::Password { data_key, key } => {
            out.write_all(&crate::crypto::backup_preamble(key)?)?;
            let encrypted = crate::gcm_stream::GcmWriter::new(data_key, &[], out)?;
            write_archive(encrypted, contents, attachment_bytes)?.finish()?;
            Ok(())
        }
    })
}

/// Whether the file is an encrypted backup (needs a password to import).
#[cfg(feature = "fs")]
pub fn is_encrypted_backup_file(path: &std::path::Path) -> Result<bool> {
    let mut head = vec![0u8; crate::crypto::ENCRYPTED_BACKUP_MAGIC.len()];
    let mut file = std::fs::File::open(path)?;
    Ok(file.read_exact(&mut head).is_ok() && crate::crypto::is_encrypted_backup(&head))
}

/// Reads a backup (or `.opennote`) file. Encrypted backups are first decrypted (streaming) into
/// a temporary file in `temp_dir`, because GCM authenticates only at the end; the file is
/// removed afterwards. Fails with [`Error::PasswordRequired`] for an encrypted backup without
/// `unlock`.
#[cfg(feature = "fs")]
pub fn import_backup_file(
    source: &std::path::Path,
    expected_format: &str,
    unlock: BackupUnlock,
    temp_dir: &std::path::Path,
    on_attachment: impl FnMut(&str, &mut dyn Read) -> Result<()>,
) -> Result<BackupContents> {
    if !is_encrypted_backup_file(source)? {
        return read_archive(
            std::io::BufReader::new(std::fs::File::open(source)?),
            expected_format,
            on_attachment,
        );
    }
    let mut input = std::io::BufReader::new(std::fs::File::open(source)?);
    let header = crate::crypto::read_backup_header_from(&mut input)?;
    let data_key = match unlock {
        BackupUnlock::None => return Err(Error::PasswordRequired),
        BackupUnlock::Password(password) => {
            crate::crypto::unwrap_key_with_password(&header.key, password)?
        }
        BackupUnlock::DataKey(key) => zeroize::Zeroizing::new(key.to_vec()),
    };
    std::fs::create_dir_all(temp_dir)?;
    let plain = temp_dir.join(format!("backup-{}.zip", crate::model::new_id()));
    let result = crate::crypto::write_atomically(&plain, |out| {
        crate::gcm_stream::decrypt_stream(&data_key, &[], &mut input, out)
    })
    .and_then(|_| {
        read_archive(
            std::io::BufReader::new(std::fs::File::open(&plain)?),
            expected_format,
            on_attachment,
        )
    });
    let _ = std::fs::remove_file(&plain);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::NoteDocument;
    use std::collections::HashMap;
    use std::io::Cursor;

    #[test]
    fn round_trip() {
        let note = Note {
            id: "n1".into(),
            folder_id: None,
            document: NoteDocument::from_plain_text("Hello\nworld"),
            pinned: false,
            created_at: 1,
            updated_at: 2,
            trashed_at: None,
            locked: None,
            deleted_at: None,
            revision: 3,
        };
        let attachment = Attachment {
            id: "a-1".into(),
            note_id: "n1".into(),
            mime_type: "image/png".into(),
            file_name: "x.png".into(),
            byte_size: 3,
            sha256: "00".into(),
            width: None,
            height: None,
            created_at: 1,
            deleted_at: None,
            encrypted: false,
        };
        let contents = BackupContents {
            manifest: BackupManifest {
                format: BACKUP_FORMAT.into(),
                version: 1,
                exported_at: 5,
                note_count: 1,
                app: "test".into(),
            },
            folders: vec![],
            notes: vec![note],
            attachments: vec![attachment],
            smart_folders: vec![],
        };
        let bytes = write_archive(Cursor::new(Vec::new()), &contents, |_| {
            Ok(Some(vec![1, 2, 3]))
        })
        .unwrap()
        .into_inner();
        let mut blobs = HashMap::new();
        let read = read_archive(Cursor::new(bytes.clone()), BACKUP_FORMAT, |id, r| {
            let mut b = Vec::new();
            r.read_to_end(&mut b)?;
            blobs.insert(id.to_owned(), b);
            Ok(())
        })
        .unwrap();
        assert_eq!(read, contents);
        assert_eq!(blobs["a-1"], vec![1, 2, 3]);
        assert!(read_archive(Cursor::new(bytes), NOTE_FORMAT, |_, _| Ok(())).is_err());
    }
}
