use std::path::Path;
use std::sync::Arc;

use crate::crypto::PasswordWrappedKey;
use crate::records::{Attachment, BackupManifest, Folder, Note, SmartFolder};
use crate::{CoreError, Result, core};
use core::backup as b;

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct BackupContents {
    pub manifest: BackupManifest,
    pub folders: Vec<Folder>,
    pub notes: Vec<Note>,
    pub attachments: Vec<Attachment>,
    pub smart_folders: Vec<SmartFolder>,
}

impl From<b::BackupContents> for BackupContents {
    fn from(c: b::BackupContents) -> Self {
        BackupContents {
            manifest: c.manifest.into(),
            folders: c.folders.into_iter().map(Into::into).collect(),
            notes: c.notes.into_iter().map(Into::into).collect(),
            attachments: c.attachments.into_iter().map(Into::into).collect(),
            smart_folders: c.smart_folders.into_iter().map(Into::into).collect(),
        }
    }
}

impl TryFrom<BackupContents> for b::BackupContents {
    type Error = CoreError;

    fn try_from(c: BackupContents) -> Result<Self> {
        Ok(b::BackupContents {
            manifest: c.manifest.into(),
            folders: c.folders.into_iter().map(Into::into).collect(),
            notes: c
                .notes
                .into_iter()
                .map(TryInto::try_into)
                .collect::<Result<_>>()?,
            attachments: c.attachments.into_iter().map(Into::into).collect(),
            smart_folders: c.smart_folders.into_iter().map(Into::into).collect(),
        })
    }
}

/// Supplies the plain bytes of attachments while a backup is written.
#[uniffi::export(with_foreign)]
pub trait AttachmentSource: Send + Sync {
    /// The plain bytes, or `None` if the attachment's file is missing (it is then skipped).
    fn read(&self, attachment_id: String) -> std::result::Result<Option<Vec<u8>>, CoreError>;
}

/// Receives attachment bytes while a backup is read.
#[uniffi::export(with_foreign)]
pub trait AttachmentSink: Send + Sync {
    fn write(&self, attachment_id: String, data: Vec<u8>) -> std::result::Result<(), CoreError>;
}

/// Encryption of an exported backup: the data key encrypts it, the password-wrapped copy of the
/// key goes into the header.
#[derive(Clone, Debug, uniffi::Record)]
pub struct BackupKey {
    pub data_key: Vec<u8>,
    pub wrapped_key: PasswordWrappedKey,
}

#[derive(Clone, Debug, uniffi::Enum)]
pub enum BackupUnlock {
    None,
    Password { password: String },
    DataKey { data_key: Vec<u8> },
}

/// Writes a backup or `.opennote` file (streaming, atomic). Without `key` it is a plain zip.
#[uniffi::export]
pub fn export_backup_file(
    target: String,
    contents: BackupContents,
    attachments: Arc<dyn AttachmentSource>,
    key: Option<BackupKey>,
) -> Result<()> {
    let contents: b::BackupContents = contents.try_into()?;
    let source =
        |a: &core::records::Attachment| attachments.read(a.id.clone()).map_err(core::Error::from);
    let wrapped = key
        .as_ref()
        .map(|k| core::crypto::PasswordWrappedKey::from(k.wrapped_key.clone()));
    let encryption = match (&key, &wrapped) {
        (Some(k), Some(w)) => b::BackupEncryption::Password {
            data_key: &k.data_key,
            key: w,
        },
        _ => b::BackupEncryption::None,
    };
    Ok(b::export_backup_file(
        Path::new(&target),
        &contents,
        source,
        encryption,
    )?)
}

/// Whether a file is an encrypted backup.
#[uniffi::export]
pub fn is_encrypted_backup_file(path: String) -> Result<bool> {
    Ok(b::is_encrypted_backup_file(Path::new(&path))?)
}

/// Reads a backup (`expected_format` = `backup_format()`) or shared note (`note_format()`).
/// Attachment blobs go to `attachments`; `temp_dir` holds the decrypted zip while reading.
#[uniffi::export]
pub fn import_backup_file(
    source: String,
    expected_format: String,
    unlock: BackupUnlock,
    temp_dir: String,
    attachments: Arc<dyn AttachmentSink>,
) -> Result<BackupContents> {
    let unlock = match &unlock {
        BackupUnlock::None => b::BackupUnlock::None,
        BackupUnlock::Password { password } => b::BackupUnlock::Password(password),
        BackupUnlock::DataKey { data_key } => b::BackupUnlock::DataKey(data_key),
    };
    let sink = |id: &str, reader: &mut dyn std::io::Read| -> core::Result<()> {
        let mut data = Vec::new();
        reader.read_to_end(&mut data)?;
        attachments
            .write(id.to_owned(), data)
            .map_err(core::Error::from)
    };
    Ok(b::import_backup_file(
        Path::new(&source),
        &expected_format,
        unlock,
        Path::new(&temp_dir),
        sink,
    )?
    .into())
}
