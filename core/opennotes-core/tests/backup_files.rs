use opennotes_core::backup::{
    BackupContents, BackupEncryption, BackupUnlock, export_backup_file, import_backup_file,
    is_encrypted_backup_file,
};
use opennotes_core::records::{Attachment, BACKUP_FORMAT, BackupManifest, Note};
use opennotes_core::{Error, NoteDocument, crypto};
use std::collections::HashMap;

fn temp_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("opennotes-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn contents() -> BackupContents {
    let note = Note {
        id: "n1".into(),
        folder_id: None,
        document: NoteDocument::from_plain_text("Groceries\nMilk"),
        pinned: true,
        created_at: 1,
        updated_at: 2,
        trashed_at: None,
        locked: None,
        deleted_at: None,
        revision: 1,
    };
    let attachment = |id: &str, deleted: Option<i64>| Attachment {
        id: id.into(),
        note_id: "n1".into(),
        mime_type: "image/jpeg".into(),
        file_name: "photo.jpg".into(),
        byte_size: 300_000,
        sha256: "00".into(),
        width: Some(10),
        height: Some(10),
        created_at: 1,
        deleted_at: deleted,
        encrypted: false,
    };
    BackupContents {
        manifest: BackupManifest {
            format: BACKUP_FORMAT.into(),
            version: 1,
            exported_at: 3,
            note_count: 1,
            app: "test".into(),
        },
        folders: vec![],
        notes: vec![note],
        attachments: vec![attachment("a1", None), attachment("gone", Some(5))],
        smart_folders: vec![],
    }
}

fn import(
    path: &std::path::Path,
    unlock: BackupUnlock,
    temp: &std::path::Path,
) -> opennotes_core::Result<(BackupContents, HashMap<String, Vec<u8>>)> {
    let mut blobs = HashMap::new();
    let contents = import_backup_file(path, BACKUP_FORMAT, unlock, temp, |id, r| {
        let mut bytes = Vec::new();
        r.read_to_end(&mut bytes)?;
        blobs.insert(id.to_owned(), bytes);
        Ok(())
    })?;
    Ok((contents, blobs))
}

#[test]
fn encrypted_and_plain_backup_files() {
    let dir = temp_dir("backup");
    let photo: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
    let data_key = crypto::generate_data_key();
    let wrapped = crypto::wrap_key_with_password(&data_key, "correct-horse-1", 1000, None).unwrap();
    let expected = contents();
    let source = |a: &Attachment| {
        Ok(if a.id == "a1" {
            Some(photo.clone())
        } else {
            None
        })
    };

    let encrypted = dir.join("backup.onbackup");
    export_backup_file(
        &encrypted,
        &expected,
        source,
        BackupEncryption::Password {
            data_key: &data_key,
            key: &wrapped,
        },
    )
    .unwrap();
    assert!(is_encrypted_backup_file(&encrypted).unwrap());
    assert!(matches!(
        import(&encrypted, BackupUnlock::None, &dir),
        Err(Error::PasswordRequired)
    ));
    assert!(matches!(
        import(&encrypted, BackupUnlock::Password("wrong"), &dir),
        Err(Error::WrongKeyOrCorrupted)
    ));
    let (read, blobs) =
        import(&encrypted, BackupUnlock::Password("correct-horse-1"), &dir).unwrap();
    assert_eq!(read, expected);
    assert_eq!(blobs.len(), 1);
    assert_eq!(blobs["a1"], photo);
    let (_, blobs) = import(&encrypted, BackupUnlock::DataKey(&data_key), &dir).unwrap();
    assert_eq!(blobs["a1"], photo);

    let plain = dir.join("backup.zip");
    export_backup_file(&plain, &expected, source, BackupEncryption::None).unwrap();
    assert!(!is_encrypted_backup_file(&plain).unwrap());
    let (read, _) = import(&plain, BackupUnlock::None, &dir).unwrap();
    assert_eq!(read, expected);

    // Only the two backups are left: no temporary files.
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(names, vec!["backup.onbackup", "backup.zip"]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn attachment_files() {
    let dir = temp_dir("files");
    let key = crypto::generate_data_key();
    let plain: Vec<u8> = (0..200_000u32).map(|i| (i % 256) as u8).collect();
    std::fs::write(dir.join("plain"), &plain).unwrap();
    crypto::encrypt_file(&key, &dir.join("plain"), &dir.join("enc")).unwrap();
    let blob = std::fs::read(dir.join("enc")).unwrap();
    assert_eq!(crypto::decrypt(&key, &blob, &[]).unwrap(), plain);
    crypto::decrypt_file(&key, &dir.join("enc"), &dir.join("back")).unwrap();
    assert_eq!(std::fs::read(dir.join("back")).unwrap(), plain);
    let wrong = crypto::generate_data_key();
    assert!(crypto::decrypt_file(&wrong, &dir.join("enc"), &dir.join("bad")).is_err());
    assert!(!dir.join("bad").exists() && !dir.join("bad.tmp").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
