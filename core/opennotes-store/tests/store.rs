use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use opennotes_core::crypto;
use opennotes_core::smart_filter::{DateFilter, SmartFilter};
use opennotes_core::{AttachmentBlock, Block, NoteDocument};
use opennotes_store::{NoteFilter, Store, StoreError};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("opennotes-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A store with a controllable clock starting at day 100.
fn store(name: &str) -> (Store, Arc<AtomicI64>, PathBuf) {
    let dir = temp_dir(name);
    let mut store = Store::open(&dir, &crypto::generate_data_key()).unwrap();
    let clock = Arc::new(AtomicI64::new(100 * 86_400_000));
    let c = clock.clone();
    store.set_clock(move || c.load(Ordering::SeqCst));
    (store, clock, dir)
}

fn titles(store: &Store, filter: &NoteFilter) -> Vec<String> {
    store
        .notes(filter)
        .unwrap()
        .into_iter()
        .map(|n| n.title)
        .collect()
}

#[test]
fn encrypted_database_needs_the_key() {
    let dir = temp_dir("key");
    let key = crypto::generate_data_key();
    {
        let mut s = Store::open(&dir, &key).unwrap();
        s.create_note(None, &NoteDocument::from_plain_text("Secret\nplans"))
            .unwrap();
    }
    let raw = std::fs::read(dir.join("notes.db")).unwrap();
    assert!(
        !raw.windows(5).any(|w| w == b"plans"),
        "database file must not contain plaintext"
    );
    assert!(matches!(
        Store::open(&dir, &crypto::generate_data_key()),
        Err(StoreError::WrongKey)
    ));
    let s = Store::open(&dir, &key).unwrap();
    assert_eq!(titles(&s, &NoteFilter::All), vec!["Secret"]);
}

#[test]
fn notes_folders_tags_and_search() {
    let (mut s, clock, _) = store("notes");
    let work = s.create_folder(" Work ", None).unwrap();
    let projects = s.create_folder("Projects", Some(&work.id)).unwrap();
    assert_eq!(work.name, "Work");

    let a = s
        .create_note(
            Some(&projects.id),
            &NoteDocument::from_plain_text("Roadmap\nShip v2 #work"),
        )
        .unwrap();
    clock.fetch_add(1000, Ordering::SeqCst);
    let b = s
        .create_note(
            None,
            &NoteDocument::from_plain_text("Groceries\nMilk and eggs #weekend"),
        )
        .unwrap();

    assert_eq!(titles(&s, &NoteFilter::All), vec!["Groceries", "Roadmap"]);
    assert_eq!(
        titles(&s, &NoteFilter::Folder(Some(work.id.clone()))),
        vec!["Roadmap"]
    );
    assert_eq!(titles(&s, &NoteFilter::Folder(None)), vec!["Groceries"]);
    // Without the notes of subfolders.
    assert!(titles(&s, &NoteFilter::FolderOnly(work.id.clone())).is_empty());
    assert_eq!(
        titles(&s, &NoteFilter::FolderOnly(projects.id.clone())),
        vec!["Roadmap"]
    );
    assert_eq!(s.folders().unwrap()[0].direct_count, 0);
    let counts: Vec<_> = s
        .folders()
        .unwrap()
        .into_iter()
        .map(|f| (f.folder.name, f.note_count))
        .collect();
    assert_eq!(
        counts,
        vec![("Work".to_owned(), 1), ("Projects".to_owned(), 1)]
    );
    assert_eq!(s.counts().unwrap().all, 2);

    assert_eq!(
        s.tags()
            .unwrap()
            .iter()
            .map(|t| t.tag.as_str())
            .collect::<Vec<_>>(),
        vec!["weekend", "work"]
    );
    assert_eq!(
        titles(&s, &NoteFilter::Tag("weekend".into())),
        vec!["Groceries"]
    );

    let hits = s.search("eg mil").unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, b);
    assert!(hits[0].snippet.as_deref().unwrap().contains("⟦Milk⟧"));
    assert!(s.search("  ").unwrap().is_empty());

    // Saving updates derived columns, tags and the revision; unchanged content is a no-op.
    clock.fetch_add(1000, Ordering::SeqCst);
    s.save_document(
        &a,
        &NoteDocument::from_plain_text("Roadmap 2027\nShip v3 #plans"),
    )
    .unwrap();
    let summary = s.note_summary(&a).unwrap();
    assert_eq!(
        (summary.title.as_str(), summary.preview.as_str()),
        ("Roadmap 2027", "Ship v3 #plans")
    );
    let revision = s.note(&a).unwrap().revision;
    s.save_document(&a, &s.document(&a).unwrap()).unwrap();
    assert_eq!(s.note(&a).unwrap().revision, revision);
    assert_eq!(titles(&s, &NoteFilter::All)[0], "Roadmap 2027");
    assert!(s.tags().unwrap().iter().any(|t| t.tag == "plans"));

    // Pinned notes come first.
    s.set_pinned(&b, true).unwrap();
    assert_eq!(
        titles(&s, &NoteFilter::All),
        vec!["Groceries", "Roadmap 2027"]
    );
}

#[test]
fn trash_restore_and_folder_deletion() {
    let (mut s, clock, _) = store("trash");
    let work = s.create_folder("Work", None).unwrap();
    let sub = s.create_folder("Sub", Some(&work.id)).unwrap();
    let a = s
        .create_note(Some(&sub.id), &NoteDocument::from_plain_text("In sub"))
        .unwrap();
    let b = s
        .create_note(None, &NoteDocument::from_plain_text("Loose"))
        .unwrap();

    s.trash_note(&b).unwrap();
    assert_eq!(titles(&s, &NoteFilter::Trash), vec!["Loose"]);
    s.restore_note(&b).unwrap();
    assert!(titles(&s, &NoteFilter::Trash).is_empty());

    // Deleting a folder trashes the notes of its subfolders and tombstones both folders.
    s.delete_folder(&work.id).unwrap();
    assert!(s.folders().unwrap().is_empty());
    assert_eq!(titles(&s, &NoteFilter::Trash), vec!["In sub"]);
    // Its folder is gone, so restoring puts the note into the default folder.
    s.restore_note(&a).unwrap();
    assert_eq!(s.note_summary(&a).unwrap().folder_id, None);

    // Trash older than 30 days is purged; never-synced notes disappear completely.
    s.trash_note(&a).unwrap();
    clock.fetch_add(31 * 86_400_000, Ordering::SeqCst);
    s.purge_expired_trash().unwrap();
    assert!(matches!(s.note(&a), Err(StoreError::NotFound)));
    assert_eq!(s.counts().unwrap().all, 1);

    // A new empty note is discarded, a written one is kept.
    let empty = s.create_note(None, &NoteDocument::empty_note()).unwrap();
    assert!(s.discard_if_empty(&empty).unwrap());
    assert!(!s.discard_if_empty(&b).unwrap());
}

#[test]
fn smart_folders() {
    let (mut s, clock, _) = store("smart");
    s.create_note(None, &NoteDocument::from_plain_text("Old #weekend"))
        .unwrap();
    clock.fetch_add(10 * 86_400_000, Ordering::SeqCst);
    s.create_note(None, &NoteDocument::from_plain_text("New #weekend"))
        .unwrap();
    s.create_note(None, &NoteDocument::from_plain_text("Other"))
        .unwrap();
    let filter = SmartFilter {
        tags: vec!["Weekend".into()],
        edited: Some(DateFilter::Last7Days),
        ..Default::default()
    };
    let id = s
        .save_smart_folder(None, "Recent weekend", &filter)
        .unwrap();
    assert_eq!(
        titles(&s, &NoteFilter::Smart(id.clone())),
        vec!["New #weekend"]
    );
    assert_eq!(s.smart_folders().unwrap()[0].note_count, 1);
    s.delete_smart_folder(&id).unwrap();
    assert!(s.smart_folders().unwrap().is_empty());
}

#[test]
fn attachments_backup_and_shared_notes() {
    let (mut s, _, dir) = store("backup");
    let folder = s.create_folder("Trips", None).unwrap();
    let note = s
        .create_note(
            Some(&folder.id),
            &NoteDocument::from_plain_text("Photo note\ncaption"),
        )
        .unwrap();
    let photo: Vec<u8> = (0..50_000u32).map(|i| (i % 251) as u8).collect();
    let att = s
        .add_attachment(&note, &photo, "image/png", "photo.png", Some(10), Some(20))
        .unwrap();
    let mut doc = s.document(&note).unwrap();
    doc.blocks.push(Block::Attachment(AttachmentBlock {
        id: "blk".into(),
        attachment_id: att.id.clone(),
        caption: String::new(),
    }));
    s.save_document(&note, &doc).unwrap();
    assert_eq!(s.attachment_bytes(&att.id).unwrap().unwrap(), photo);
    let on_disk = std::fs::read(dir.join("attachments").join(&att.id)).unwrap();
    assert_ne!(on_disk, photo, "attachment files are encrypted");
    assert_eq!(
        s.note_summary(&note)
            .unwrap()
            .first_attachment_id
            .as_deref(),
        Some(att.id.as_str())
    );

    // Encrypted backup from a store whose data key we know into a fresh store (another
    // "device" with its own data key).
    let key = crypto::generate_data_key();
    let dir2 = temp_dir("backup-source");
    let mut source = Store::open(&dir2, &key).unwrap();
    let n = source
        .create_note(
            None,
            &NoteDocument::from_plain_text("Backed up\nwith photo"),
        )
        .unwrap();
    let a = source
        .add_attachment(&n, &photo, "image/png", "p.png", None, None)
        .unwrap();
    let mut d = source.document(&n).unwrap();
    d.blocks.push(Block::Attachment(AttachmentBlock {
        id: "b".into(),
        attachment_id: a.id.clone(),
        caption: String::new(),
    }));
    source.save_document(&n, &d).unwrap();
    let wrapped = crypto::wrap_key_with_password(&key, "pw", 1000, None).unwrap();
    let file = dir2.join("backup.onbackup");
    assert_eq!(
        source.export_backup(&file, "test", Some(&wrapped)).unwrap(),
        1
    );

    let target_dir = temp_dir("backup-target");
    let mut target = Store::open(&target_dir, &crypto::generate_data_key()).unwrap();
    assert!(matches!(
        target.import_backup(&file, Some("wrong"), &target_dir),
        Err(StoreError::Core(opennotes_core::Error::WrongKeyOrCorrupted))
    ));
    let result = target
        .import_backup(&file, Some("pw"), &target_dir)
        .unwrap();
    assert_eq!((result.notes_added, result.notes_updated), (1, 0));
    assert_eq!(target.attachment_bytes(&a.id).unwrap().unwrap(), photo);
    assert_eq!(target.document(&n).unwrap(), source.document(&n).unwrap());
    // Importing again changes nothing.
    let again = target
        .import_backup(&file, Some("pw"), &target_dir)
        .unwrap();
    assert_eq!((again.notes_added, again.notes_updated), (0, 0));

    // Shared notes are imported as independent copies with new ids.
    let shared = dir2.join("note.opennote");
    source.export_shared_note(&n, &shared, "test").unwrap();
    let copy = target
        .import_shared_note(&shared, None, &target_dir)
        .unwrap();
    assert_ne!(copy, n);
    let copied = target.document(&copy).unwrap();
    let new_attachment = copied.attachment_ids()[0].clone();
    assert_ne!(new_attachment, a.id);
    assert_eq!(
        target.attachment_bytes(&new_attachment).unwrap().unwrap(),
        photo
    );
    assert_eq!(target.counts().unwrap().all, 2);

    // Permanent deletion removes the attachment files too.
    target.delete_note_permanently(&copy).unwrap();
    assert!(target.attachment_bytes(&new_attachment).unwrap().is_none());
}

#[test]
fn folders_can_be_reordered() {
    let (mut s, _, _) = store("reorder");
    for name in ["A", "B", "C"] {
        s.create_folder(name, None).unwrap();
    }
    let names = |s: &Store| -> Vec<String> {
        s.folders().unwrap().into_iter().map(|f| f.folder.name).collect()
    };
    let c = s.folders().unwrap()[2].folder.clone();
    s.reorder_folder(&c.id, 0).unwrap();
    assert_eq!(names(&s), vec!["C", "A", "B"]);
    let moved = s.folder(&c.id).unwrap();
    assert_eq!((moved.sort_order, moved.revision), (1, 2));
    s.reorder_folder(&c.id, 9).unwrap();
    assert_eq!(names(&s), vec!["A", "B", "C"]);
}
