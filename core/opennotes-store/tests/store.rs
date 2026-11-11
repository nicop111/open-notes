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
    assert_eq!(hits[0].match_count, 2);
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
        ..Default::default()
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
        ..Default::default()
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
        s.folders()
            .unwrap()
            .into_iter()
            .map(|f| f.folder.name)
            .collect()
    };
    let c = s.folders().unwrap()[2].folder.clone();
    s.reorder_folder(&c.id, 0).unwrap();
    assert_eq!(names(&s), vec!["C", "A", "B"]);
    let moved = s.folder(&c.id).unwrap();
    assert_eq!((moved.sort_order, moved.revision), (1, 2));
    s.reorder_folder(&c.id, 9).unwrap();
    assert_eq!(names(&s), vec!["A", "B", "C"]);
}

#[test]
fn clips_expire_and_are_purged() {
    use opennotes_store::SyncStorage;
    let (mut store, clock, dir) = store("clips");
    let first = store.add_clip("https://example.org").unwrap();
    assert_eq!(first.expires_at - first.created_at, 24 * 60 * 60_000);
    assert!(store.add_clip("  \n").is_err());
    store
        .update_settings(|s| s.clip_lifetime_minutes = Some(5))
        .unwrap();
    clock.fetch_add(1000, Ordering::SeqCst);
    let second = store.add_clip("1234").unwrap();
    assert_eq!(second.expires_at - second.created_at, 5 * 60_000);
    let texts =
        |s: &Store| -> Vec<String> { s.clips().unwrap().into_iter().map(|c| c.text).collect() };
    assert_eq!(texts(&store), ["1234", "https://example.org"]);
    let found = store.search_clips("example").unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].0.id, first.id);
    assert_eq!(found[0].1.snippet, "https://⟦example⟧.org");
    assert!(store.search_clips("nothing").unwrap().is_empty());

    // Push to top restarts the lifetime with the current setting.
    clock.fetch_add(1000, Ordering::SeqCst);
    store.push_clip(&first.id).unwrap();
    assert_eq!(texts(&store), ["https://example.org", "1234"]);
    let pushed = store.clip(&first.id).unwrap();
    assert_eq!(pushed.expires_at, clock.load(Ordering::SeqCst) + 5 * 60_000);

    // Deleting removes the text at once; the tombstone is dirty for sync.
    store.delete_clip(&second.id).unwrap();
    assert_eq!(texts(&store), ["https://example.org"]);
    assert_eq!(store.clip(&second.id).unwrap().text, "");
    assert!(
        store
            .dirty_records(10)
            .unwrap()
            .iter()
            .any(|d| d.id == second.id)
    );

    // After the expiry everything is gone, sync state included.
    store
        .set_record_state("clip", &first.id, &Default::default())
        .unwrap();
    assert_eq!(store.next_clip_expiry().unwrap(), Some(second.expires_at));
    clock.fetch_add(6 * 60_000, Ordering::SeqCst);
    assert!(store.clips().unwrap().is_empty());
    assert_eq!(store.purge_expired_clips().unwrap(), 2);
    assert!(store.record_state("clip", &first.id).unwrap().is_none());
    assert!(store.record("clip", &first.id).unwrap().is_none());
    assert_eq!(store.next_clip_expiry().unwrap(), None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn file_clips_keep_their_bytes_until_they_go() {
    let (mut store, clock, dir) = store("file-clips");
    let clip = store
        .add_file_clip(b"col1,col2", "text/csv", "t.csv", None, None)
        .unwrap();
    let file = clip.file.as_ref().unwrap();
    assert_eq!((file.byte_size, clip.text.as_str()), (9, ""));
    assert_eq!(store.clip(&clip.id).unwrap().file, clip.file);
    assert_eq!(
        store.attachment_bytes(&clip.id).unwrap().unwrap(),
        b"col1,col2"
    );
    let deleted = store
        .add_file_clip(b"x", "text/plain", "x.txt", None, None)
        .unwrap();
    store.delete_clip(&deleted.id).unwrap();
    assert!(store.clip(&deleted.id).unwrap().file.is_none());
    assert!(!store.has_attachment_bytes(&deleted.id).unwrap());

    clock.fetch_add(25 * 60 * 60_000, Ordering::SeqCst);
    assert_eq!(store.purge_expired_clips().unwrap(), 2);
    assert!(!store.has_attachment_bytes(&clip.id).unwrap());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn files_over_100_mib_are_refused() {
    let (mut store, _clock, dir) = store("too-large");
    let note = store
        .create_note(None, &NoteDocument::from_plain_text("x"))
        .unwrap();
    let big = vec![0u8; opennotes_core::files::MAX_FILE_BYTES as usize + 1];
    assert!(matches!(
        store.add_attachment(&note, &big, "application/zip", "a.zip", None, None),
        Err(opennotes_store::StoreError::TooLarge)
    ));
    assert!(matches!(
        store.add_file_clip(&big, "application/zip", "a.zip", None, None),
        Err(opennotes_store::StoreError::TooLarge)
    ));
    assert!(store.clips().unwrap().is_empty());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn settings_store_only_what_was_changed() {
    use opennotes_core::records::{ListSort, ListView, list_key};
    let (mut store, _clock, dir) = store("settings");
    let settings = store.settings().unwrap();
    assert_eq!(settings.revision, 0);
    assert!(settings.show_subfolder_notes());
    assert_eq!(settings.view(list_key::ALL), ListView::default());
    let changed = store
        .update_settings(|s| {
            s.views.insert(
                list_key::folder("f"),
                ListView {
                    sort: ListSort::Title,
                    group: false,
                },
            );
        })
        .unwrap();
    assert_eq!(changed.revision, 1);
    // No change, no new revision.
    store.update_settings(|_| {}).unwrap();
    let stored = store.settings().unwrap();
    assert_eq!(stored.revision, 1);
    assert_eq!(stored.view("folder:f").sort, ListSort::Title);
    assert_eq!(stored.clip_lifetime_minutes, None);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn replaced_images_are_deleted_unless_another_note_uses_them() {
    let (mut s, _, dir) = store("replaced");
    let note = s
        .create_note(None, &NoteDocument::from_plain_text("Photo"))
        .unwrap();
    let image = |s: &mut Store, bytes: &[u8]| {
        s.add_attachment(&note, bytes, "image/png", "p.png", None, None)
            .unwrap()
            .id
    };
    let old = image(&mut s, b"old");
    let mut doc = s.document(&note).unwrap();
    doc.blocks.push(Block::Attachment(AttachmentBlock::new(old.clone())));
    s.save_document(&note, &doc).unwrap();

    // A copy of the note shares the image, so replacing it in one note keeps it.
    let copy = s.duplicate_note(&note).unwrap();
    let cropped = image(&mut s, b"cropped");
    let replaced = doc.map_attachment_ids(|_| cropped.clone());
    s.save_document(&note, &replaced).unwrap();
    assert!(!s.delete_attachment_unless_used(&old).unwrap());
    assert!(s.attachment_bytes(&old).unwrap().is_some());

    // Once no note refers to it, it goes (tombstone, file removed): deleting the copy for good
    // takes it along.
    s.delete_note_permanently(&copy).unwrap();
    assert!(s.attachment(&old).unwrap().deleted_at.is_some());
    assert!(!s.delete_attachment_unless_used(&old).unwrap(), "already deleted");
    assert!(!dir.join("attachments").join(&old).exists());
    assert!(!s.delete_attachment_unless_used(&cropped).unwrap());
}

#[test]
fn removed_images_are_deleted_at_once_but_their_bytes_stay_for_undo() {
    let (mut s, clock, dir) = store("removed-images");
    let note = s
        .create_note(None, &NoteDocument::from_plain_text("Photos"))
        .unwrap();
    let image = |s: &mut Store, bytes: &[u8]| {
        s.add_attachment(&note, bytes, "image/png", "p.png", None, None)
            .unwrap()
            .id
    };
    let (a, b) = (image(&mut s, b"a"), image(&mut s, b"b"));
    let mut doc = s.document(&note).unwrap();
    for id in [&a, &b] {
        doc.blocks.push(Block::Attachment(AttachmentBlock::new(id.clone())));
    }
    s.save_document(&note, &doc).unwrap();
    let full = doc.clone();

    // `b` is removed: deleted (synced tombstone) right after the save, bytes kept for undo.
    doc.blocks.pop();
    s.save_document(&note, &doc).unwrap();
    assert_eq!(s.delete_unused_attachments(&[a.clone(), b.clone()], true).unwrap(), 1);
    assert!(s.attachment(&b).unwrap().deleted_at.is_some());
    assert_eq!(s.attachment_bytes(&b).unwrap().as_deref(), Some(&b"b"[..]));

    // Undo brings it back as a new attachment with the same bytes, once.
    let mut revived = std::collections::HashMap::new();
    let back = s.revive_attachments(&note, &full, &mut revived).unwrap().unwrap();
    let copy = back.attachment_ids()[1].clone();
    assert_ne!(copy, b);
    assert_eq!(s.attachment_bytes(&copy).unwrap().as_deref(), Some(&b"b"[..]));
    let again = s.revive_attachments(&note, &full, &mut revived).unwrap().unwrap();
    assert_eq!(again.attachment_ids()[1], copy);
    assert!(s.revive_attachments(&note, &back, &mut revived).unwrap().is_none());
    s.save_document(&note, &back).unwrap();

    // Closing forgets the kept bytes.
    assert_eq!(s.forget_deleted_attachment_bytes(None).unwrap(), 1);
    assert!(s.attachment_bytes(&b).unwrap().is_none());

    // Notes in Recently Deleted keep their images; deleting them for good takes them along.
    s.trash_note(&note).unwrap();
    assert_eq!(s.delete_unused_attachments(std::slice::from_ref(&a), true).unwrap(), 0);
    s.delete_note_permanently(&note).unwrap();
    assert!(s.attachment(&a).unwrap().deleted_at.is_some());
    assert!(s.attachment_bytes(&a).unwrap().is_none());

    // The sweep: leftovers of notes on this device, old enough and not held by the open note.
    let other = s
        .create_note(None, &NoteDocument::from_plain_text("Other"))
        .unwrap();
    let left = s
        .add_attachment(&other, b"left", "image/png", "l.png", None, None)
        .unwrap()
        .id;
    let held = s
        .add_attachment(&other, b"held", "image/png", "h.png", None, None)
        .unwrap()
        .id;
    let now = clock.load(Ordering::SeqCst);
    assert_eq!(s.sweep_unused_attachments(&Default::default(), now).unwrap(), 0, "too new");
    clock.fetch_add(2 * 86_400_000, Ordering::SeqCst);
    let now = clock.load(Ordering::SeqCst);
    let keep = [held.clone()].into_iter().collect();
    assert_eq!(s.sweep_unused_attachments(&keep, now).unwrap(), 1);
    assert!(s.attachment(&left).unwrap().deleted_at.is_some());
    assert!(s.attachment(&held).unwrap().deleted_at.is_none());
    let _ = std::fs::remove_dir_all(dir);
}

/// A backup made on one device restores the folder tree, notes in their folders and smart
/// folders on another device (its own data key), plain or encrypted, and everything it brings
/// is queued for sync there.
#[test]
fn backup_moves_folders_to_another_device() {
    use opennotes_store::SyncStorage;

    let key = crypto::generate_data_key();
    let source_dir = temp_dir("folders-source");
    let mut source = Store::open(&source_dir, &key).unwrap();
    let work = source.create_folder("Work", None).unwrap();
    let projects = source.create_folder("Projects", Some(&work.id)).unwrap();
    let alpha = source.create_folder("Alpha", Some(&projects.id)).unwrap();
    let empty = source.create_folder("Empty", None).unwrap();
    let in_alpha = source
        .create_note(Some(&alpha.id), &NoteDocument::from_plain_text("Plan\n#weekend"))
        .unwrap();
    let in_default = source
        .create_note(None, &NoteDocument::from_plain_text("Groceries"))
        .unwrap();
    let filter = SmartFilter {
        tags: vec!["weekend".into()],
        ..Default::default()
    };
    let smart = source.save_smart_folder(None, "Weekend", &filter).unwrap();
    let wrapped = crypto::wrap_key_with_password(&key, "pw", 1000, None).unwrap();

    for (name, password) in [("plain", None), ("encrypted", Some("pw"))] {
        let file = source_dir.join(format!("{name}.backup"));
        source
            .export_backup(&file, "test", password.map(|_| &wrapped))
            .unwrap();
        let dir = temp_dir(&format!("folders-target-{name}"));
        let mut target = Store::open(&dir, &crypto::generate_data_key()).unwrap();
        let result = target.import_backup(&file, password, &dir).unwrap();
        assert_eq!((result.notes_added, result.folders), (2, 4), "{name}");

        let tree: Vec<(String, Option<String>)> = target
            .folders()
            .unwrap()
            .into_iter()
            .map(|f| (f.folder.name, f.folder.parent_id))
            .collect();
        for (folder, parent) in [
            (&work, None),
            (&projects, Some(&work.id)),
            (&alpha, Some(&projects.id)),
            (&empty, None),
        ] {
            assert_eq!(target.folder(&folder.id).unwrap(), source.folder(&folder.id).unwrap());
            assert!(tree.contains(&(folder.name.clone(), parent.cloned())), "{name}: {tree:?}");
        }
        assert_eq!(
            target.note_summary(&in_alpha).unwrap().folder_id.as_deref(),
            Some(alpha.id.as_str())
        );
        assert_eq!(target.note_summary(&in_default).unwrap().folder_id, None);
        assert_eq!(titles(&target, &NoteFilter::Folder(Some(work.id.clone()))), vec!["Plan"]);
        assert_eq!(
            titles(&target, &NoteFilter::FolderOnly(work.id.clone())),
            Vec::<String>::new(),
            "{name}: notes stay in their own folder"
        );
        assert_eq!(target.smart_folder(&smart).unwrap(), source.smart_folder(&smart).unwrap());
        assert_eq!(titles(&target, &NoteFilter::Smart(smart.clone())), vec!["Plan"]);
        // 4 folders, 2 notes, 1 smart folder – all uploaded by the next sync on this device.
        assert_eq!(target.dirty_count().unwrap(), 7, "{name}");
        let _ = std::fs::remove_dir_all(dir);
    }
    let _ = std::fs::remove_dir_all(source_dir);
}
