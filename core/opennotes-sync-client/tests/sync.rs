//! Two (or three) devices, each with its own encrypted store, syncing through a real server.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Duration;

use opennotes_core::{Block, NoteDocument, RichText, crypto};
use opennotes_server::testing::{self, FAST_KDF, TestServer};
use opennotes_store::{NoteFilter, Store, SyncStorage};
use opennotes_sync_client::{SyncError, account, events, sync_once};

struct Device {
    store: Store,
    _dir: tempfile::TempDir,
}

fn device() -> Device {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path(), &crypto::generate_data_key()).unwrap();
    Device { store, _dir: dir }
}

fn server() -> (TestServer, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (TestServer::start(testing::config(dir.path())), dir)
}

fn texts(store: &Store, id: &str) -> Vec<String> {
    store
        .document(id)
        .unwrap()
        .blocks
        .iter()
        .filter_map(|b| b.as_text().map(|t| t.content.text.clone()))
        .collect()
}

fn set_text(store: &mut Store, id: &str, index: usize, text: &str) {
    let mut doc = store.document(id).unwrap();
    if let Block::Text(t) = &mut doc.blocks[index] {
        t.content = RichText::plain(text);
    }
    store.save_document(id, &doc).unwrap();
}

/// Registers "ann" with cheap Argon2id parameters and returns the passphrase.
fn register(store: &mut Store, url: &str) -> String {
    let (_, passphrase) =
        account::register_with_params(store, url, "ann", None, "laptop", &FAST_KDF).unwrap();
    passphrase.text().to_string()
}

fn joined_pair(server: &TestServer) -> (Device, Device) {
    let mut a = device();
    let passphrase = register(&mut a.store, &server.url);
    let mut b = device();
    account::login(
        &mut b.store,
        &server.url,
        "Ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    (a, b)
}

#[test]
fn records_and_attachments_reach_the_other_device() {
    let (server, _dir) = server();
    let mut a = device();
    let folder = a.store.create_folder("Work", None).unwrap();
    let note = a
        .store
        .create_note(
            Some(&folder.id),
            &NoteDocument::from_plain_text("Groceries\nMilk\nEggs"),
        )
        .unwrap();
    let attachment = a
        .store
        .add_attachment(
            &note,
            b"\x89PNG fake image",
            "image/png",
            "milk.png",
            Some(4),
            Some(3),
        )
        .unwrap();
    a.store
        .save_smart_folder(None, "Weekend", &Default::default())
        .unwrap();
    let passphrase = register(&mut a.store, &server.url);
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(report.pushed, 4, "{report:?}");
    assert_eq!(report.blobs_uploaded, 1);
    assert_eq!(a.store.dirty_count().unwrap(), 0);
    // Nothing more to do on a second pass.
    let again = sync_once(&mut a.store).unwrap();
    assert_eq!((again.pushed, again.pulled), (0, 0), "{again:?}");

    let mut b = device();
    assert!(matches!(
        account::login(
            &mut b.store,
            &server.url,
            "ann",
            &opennotes_sync_client::opennotes_sync::keys::Passphrase::generate().text(),
            "phone",
            false
        ),
        Err(SyncError::WrongCredentials)
    ));
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    let report = sync_once(&mut b.store).unwrap();
    assert_eq!(report.blobs_downloaded, 1, "{report:?}");
    assert_eq!(texts(&b.store, &note), ["Groceries", "Milk", "Eggs"]);
    assert_eq!(b.store.folder(&folder.id).unwrap().name, "Work");
    assert_eq!(
        b.store.note_summary(&note).unwrap().folder_id,
        Some(folder.id.clone())
    );
    assert_eq!(
        b.store.attachment_bytes(&attachment.id).unwrap().unwrap(),
        b"\x89PNG fake image"
    );
    assert_eq!(b.store.smart_folders().unwrap().len(), 1);
    assert_eq!(b.store.dirty_count().unwrap(), 0);
    assert!(report.changed_notes().any(|id| id == note));
    // B's pass did not create new versions on the server.
    assert_eq!(sync_once(&mut a.store).unwrap().pulled, 0);
}

#[test]
fn edits_in_different_blocks_merge_and_same_block_keeps_a_copy() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let note = a
        .store
        .create_note(
            None,
            &NoteDocument::from_plain_text("Plan\nMonday\nTuesday"),
        )
        .unwrap();
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();

    // Different blocks, both offline.
    set_text(&mut a.store, &note, 1, "Monday 9:00");
    set_text(&mut b.store, &note, 2, "Tuesday 10:00");
    sync_once(&mut a.store).unwrap();
    let report = sync_once(&mut b.store).unwrap();
    assert_eq!(
        report.conflicts, 0,
        "B pulls first, merges, then pushes: {report:?}"
    );
    sync_once(&mut a.store).unwrap();
    assert_eq!(
        texts(&a.store, &note),
        ["Plan", "Monday 9:00", "Tuesday 10:00"]
    );
    assert_eq!(texts(&b.store, &note), texts(&a.store, &note));

    // The same block on both: the device that syncs later keeps its text, the other version
    // stays as a copy below – on both devices, exactly once.
    set_text(&mut a.store, &note, 0, "Plan (laptop)");
    set_text(&mut b.store, &note, 0, "Plan (phone)");
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    let expected = [
        "Plan (phone)",
        "Plan (laptop)",
        "Monday 9:00",
        "Tuesday 10:00",
    ];
    assert_eq!(texts(&b.store, &note), expected);
    assert_eq!(texts(&a.store, &note), expected);
    assert_eq!(a.store.dirty_count().unwrap(), 0);
    assert_eq!(b.store.dirty_count().unwrap(), 0);
}

#[test]
fn push_conflicts_are_merged_and_retried() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let parent = a.store.create_folder("Parent", None).unwrap();
    let folder = a.store.create_folder("Old", None).unwrap();
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    // B renames; A moves the folder without having seen the rename (its seq is current, its
    // base is not), so A's push hits compare-and-swap, merges and retries.
    b.store.rename_folder(&folder.id, "New").unwrap();
    sync_once(&mut b.store).unwrap();
    a.store.move_folder(&folder.id, Some(&parent.id)).unwrap();
    let seq = b.store.sync_account().unwrap().unwrap().last_seq;
    a.store.set_last_seq(seq).unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!((report.conflicts, report.pushed), (1, 1), "{report:?}");
    let merged = a.store.folder(&folder.id).unwrap();
    assert_eq!(
        (merged.name.as_str(), merged.parent_id.as_deref()),
        ("New", Some(parent.id.as_str()))
    );
    sync_once(&mut b.store).unwrap();
    assert_eq!(b.store.folder(&folder.id).unwrap(), {
        let mut f = merged.clone();
        f.revision = b.store.folder(&folder.id).unwrap().revision;
        f
    });
}

#[test]
fn deletions_propagate() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let keep = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Keep"))
        .unwrap();
    let gone = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Gone"))
        .unwrap();
    let attachment = a
        .store
        .add_attachment(&gone, b"bytes", "image/png", "x.png", None, None)
        .unwrap();
    // Never synced and deleted right away: never reaches the server.
    let draft = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Draft"))
        .unwrap();
    a.store.delete_note_permanently(&draft).unwrap();
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    assert!(b.store.note(&draft).is_err());
    assert!(b.store.attachment_bytes(&attachment.id).unwrap().is_some());

    b.store.trash_note(&gone).unwrap();
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    assert_eq!(a.store.notes(&NoteFilter::Trash).unwrap().len(), 1);

    a.store.delete_note_permanently(&gone).unwrap();
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    assert!(b.store.note(&gone).unwrap().deleted_at.is_some());
    assert!(
        b.store
            .attachment(&attachment.id)
            .unwrap()
            .deleted_at
            .is_some()
    );
    assert!(b.store.attachment_bytes(&attachment.id).unwrap().is_none());
    assert_eq!(texts(&b.store, &keep), ["Keep"]);
    assert_eq!(b.store.notes(&NoteFilter::All).unwrap().len(), 1);
}

#[test]
fn a_joining_device_brings_its_own_notes() {
    let (server, _dir) = server();
    let mut a = device();
    a.store
        .create_note(None, &NoteDocument::from_plain_text("From laptop"))
        .unwrap();
    let passphrase = register(&mut a.store, &server.url);
    sync_once(&mut a.store).unwrap();

    let mut b = device();
    let phone_note = b
        .store
        .create_note(None, &NoteDocument::from_plain_text("From phone"))
        .unwrap();
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    assert_eq!(a.store.notes(&NoteFilter::All).unwrap().len(), 2);
    assert_eq!(texts(&a.store, &phone_note), ["From phone"]);
    assert_eq!(b.store.notes(&NoteFilter::All).unwrap().len(), 2);
}

#[test]
fn editor_saves_merge_with_changes_applied_meanwhile() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("T\none\ntwo"))
        .unwrap();
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();

    // B's editor loaded the note, then sync applied A's change, then the editor saves.
    let loaded = b.store.document(&note).unwrap();
    set_text(&mut a.store, &note, 1, "one from laptop");
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    let mut edited = loaded.clone();
    if let Block::Text(t) = &mut edited.blocks[2] {
        t.content = RichText::plain("two typed on phone");
    }
    let merged = b
        .store
        .save_document_merging(&note, &loaded, &edited)
        .unwrap();
    assert!(merged.is_some());
    assert_eq!(
        texts(&b.store, &note),
        ["T", "one from laptop", "two typed on phone"]
    );
    // Without a change underneath it is a plain save.
    let now = b.store.document(&note).unwrap();
    assert_eq!(
        b.store.save_document_merging(&note, &now, &now).unwrap(),
        None
    );
}

#[test]
fn websocket_notifies_other_devices() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let account = b.store.sync_account().unwrap().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let (tx, rx) = mpsc::channel();
    let listener = {
        let stop = stop.clone();
        std::thread::spawn(move || {
            events::listen(&account.server_url, &account.token, &stop, |e| {
                let _ = tx.send(e);
            })
        })
    };
    let wait =
        |rx: &mpsc::Receiver<events::Event>| rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(wait(&rx), events::Event::Connected);
    assert_eq!(wait(&rx), events::Event::Seq(0));
    a.store
        .create_note(None, &NoteDocument::from_plain_text("Ping"))
        .unwrap();
    sync_once(&mut a.store).unwrap();
    assert_eq!(wait(&rx), events::Event::Seq(1));
    stop.store(true, Ordering::Relaxed);
    listener.join().unwrap();

    // A revoked token ends the listener (the phone leaves; the admin device can't while others
    // are there).
    account::logout(&mut b.store).unwrap();
    assert!(b.store.sync_account().unwrap().is_none());
    let (tx, rx) = mpsc::channel();
    let token = "not-a-token";
    events::listen(&server.url, token, &AtomicBool::new(false), |e| {
        let _ = tx.send(e);
    });
    assert_eq!(rx.try_recv().unwrap(), events::Event::Unauthorized);
}

#[test]
fn devices_can_be_listed_and_removed() {
    let (server, _dir) = server();
    let mut a = device();
    let passphrase = register(&mut a.store, &server.url);
    let mut b = device();
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    let devices = account::devices(&a.store).unwrap();
    assert_eq!(devices.len(), 2);
    let me = devices.iter().find(|d| d.current).unwrap();
    assert_eq!(me.name, "laptop");
    let phone = devices.iter().find(|d| !d.current).unwrap();
    assert_eq!(phone.name, "phone");
    assert!(me.admin && !phone.admin);
    // Nobody removes the administrator device; it can't leave while others are there.
    assert!(matches!(
        account::remove_device(&b.store, &me.id),
        Err(SyncError::AdminDevice(_))
    ));
    // Any device removes a normal one.
    let mut c = device();
    account::login(
        &mut c.store,
        &server.url,
        "ann",
        &passphrase,
        "tablet",
        false,
    )
    .unwrap();
    let tablet = account::devices(&b.store)
        .unwrap()
        .into_iter()
        .find(|d| d.name == "tablet")
        .unwrap();
    account::remove_device(&b.store, &tablet.id).unwrap();
    assert!(matches!(sync_once(&mut c.store), Err(SyncError::Removed)));
    assert!(matches!(
        account::logout(&mut a.store),
        Err(SyncError::AdminDevice(_))
    ));
    let note = b
        .store
        .create_note(None, &NoteDocument::from_plain_text("Still here"))
        .unwrap();
    account::remove_device(&a.store, &phone.id).unwrap();
    assert_eq!(account::devices(&a.store).unwrap().len(), 1);
    // The removed device learns it on its next pass and forgets its sync data, not its notes.
    assert!(matches!(sync_once(&mut b.store), Err(SyncError::Removed)));
    assert!(b.store.account().unwrap().is_none());
    assert_eq!(texts(&b.store, &note), ["Still here"]);
    sync_once(&mut a.store).unwrap();
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    sync_once(&mut b.store).unwrap();
    assert_eq!(account::devices(&a.store).unwrap().len(), 2);

    // Logging in with the passphrase can claim the administrator role right away.
    let mut d = device();
    account::login(&mut d.store, &server.url, "ann", &passphrase, "new", true).unwrap();
    let devices = account::devices(&d.store).unwrap();
    assert!(devices.iter().find(|d| d.current).unwrap().admin);
    assert!(!devices.iter().find(|d| d.name == "laptop").unwrap().admin);
}

#[test]
fn a_server_restored_from_a_backup_gets_everything_again() {
    fn copy_dir(from: &std::path::Path, to: &std::path::Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            if entry.file_type().unwrap().is_dir() {
                copy_dir(&entry.path(), &to.join(entry.file_name()));
            } else {
                std::fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let (data, backup) = (dir.path().join("data"), dir.path().join("backup"));
    let server = TestServer::start(testing::config(&data));
    let address = server.url.trim_start_matches("http://").to_owned();
    let mut a = device();
    let passphrase = register(&mut a.store, &server.url);
    let first = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("First\noriginal"))
        .unwrap();
    sync_once(&mut a.store).unwrap();
    drop(server);
    copy_dir(&data, &backup);

    // Work continues after the backup …
    let server = TestServer::start_at(testing::config(&data), &address);
    set_text(&mut a.store, &first, 1, "edited after the backup");
    let second = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Second"))
        .unwrap();
    sync_once(&mut a.store).unwrap();
    drop(server);

    // … then the server is restored from the backup.
    std::fs::remove_dir_all(&data).unwrap();
    copy_dir(&backup, &data);
    let server = TestServer::start_at(testing::config(&data), &address);
    let report = sync_once(&mut a.store).unwrap();
    assert!(
        report.problems.iter().any(|p| p.contains("back in time")),
        "{report:?}"
    );
    assert_eq!(a.store.dirty_count().unwrap(), 0);
    // Nothing typed is lost; without a common base the old version is kept as a copy.
    assert_eq!(
        texts(&a.store, &first),
        ["First", "edited after the backup", "original"]
    );

    // A new device gets everything from the restored server.
    let mut b = device();
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &passphrase,
        "phone",
        false,
    )
    .unwrap();
    sync_once(&mut b.store).unwrap();
    assert_eq!(texts(&b.store, &first), texts(&a.store, &first));
    assert_eq!(texts(&b.store, &second), ["Second"]);
}

/// Against a separately running server (e.g. the Docker image):
/// `OPENNOTES_TEST_SERVER=http://127.0.0.1:18080 OPENNOTES_TEST_INVITE=… cargo test -p opennotes-sync-client --test sync -- --ignored`
#[test]
#[ignore]
fn external_server() {
    let url = std::env::var("OPENNOTES_TEST_SERVER").expect("OPENNOTES_TEST_SERVER");
    let invite = std::env::var("OPENNOTES_TEST_INVITE").ok();
    let username = format!("test-{}", opennotes_core::new_id());
    let mut a = device();
    // Real parameters: the server enforces its minimum.
    let (_, passphrase) =
        account::register(&mut a.store, &url, &username, invite.as_deref(), "a").unwrap();
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Over Docker"))
        .unwrap();
    a.store
        .add_attachment(&note, &[7u8; 300_000], "image/png", "big.png", None, None)
        .unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(report.blobs_uploaded, 1);
    let mut b = device();
    account::login(
        &mut b.store,
        &url,
        &username,
        &passphrase.text(),
        "b",
        false,
    )
    .unwrap();
    let report = sync_once(&mut b.store).unwrap();
    assert_eq!(report.blobs_downloaded, 1, "{report:?}");
    assert_eq!(texts(&b.store, &note), ["Over Docker"]);
}

#[test]
fn large_uploads_are_split_and_oversized_notes_reported() {
    // Text that hardly compresses (random letters), so sizes stay what they are.
    fn noise(len: usize) -> String {
        const ALPHABET: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789+/";
        crypto::random_bytes(len)
            .into_iter()
            .map(|b| ALPHABET[(b % 64) as usize] as char)
            .collect()
    }
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    // 20 notes of ~1 MB: more than one 16 MB request.
    let ids: Vec<String> = (0..20)
        .map(|i| {
            a.store
                .create_note(
                    None,
                    &NoteDocument::from_plain_text(&format!("Big {i}\n{}", noise(1024 * 1024))),
                )
                .unwrap()
        })
        .collect();
    // One note above the 8 MB envelope limit even after compression …
    let huge = a
        .store
        .create_note(
            None,
            &NoteDocument::from_plain_text(&format!("Huge\n{}", noise(12 * 1024 * 1024))),
        )
        .unwrap();
    // … and one that is above it only before compression.
    let repetitive = a
        .store
        .create_note(
            None,
            &NoteDocument::from_plain_text(&format!("Long\n{}", "z".repeat(9 * 1024 * 1024))),
        )
        .unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(report.pushed, 21, "{:?}", report.problems);
    assert!(
        report
            .problems
            .iter()
            .any(|p| p.contains(&huge) && p.contains("too large")),
        "{:?}",
        report.problems
    );
    let report = sync_once(&mut b.store).unwrap();
    assert_eq!(report.changed_notes().count(), 21);
    assert_eq!(texts(&b.store, &ids[19])[0], "Big 19");
    assert_eq!(texts(&b.store, &repetitive)[1].len(), 9 * 1024 * 1024);
    assert!(b.store.note(&huge).is_err());
}

#[test]
fn clips_and_settings_sync_and_clips_expire() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    // b changed a setting before ever syncing: it must not reset a's other settings.
    a.store
        .update_settings(|s| s.clip_lifetime_minutes = Some(10))
        .unwrap();
    sync_once(&mut a.store).unwrap();
    b.store
        .update_settings(|s| s.show_subfolder_notes = Some(false))
        .unwrap();
    let clip = a.store.add_clip("https://example.org/x").unwrap();
    assert_eq!(clip.expires_at - clip.created_at, 10 * 60_000);
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    for store in [&a.store, &b.store] {
        let settings = store.settings().unwrap();
        assert_eq!(settings.clip_lifetime_minutes(), 10);
        assert!(!settings.show_subfolder_notes());
    }
    let on_b = b.store.clips().unwrap();
    assert_eq!(on_b.len(), 1);
    assert_eq!(on_b[0].text, "https://example.org/x");

    // Deleting on b removes it on a.
    b.store.delete_clip(&clip.id).unwrap();
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    assert!(a.store.clips().unwrap().is_empty());

    // An expired clip is neither pushed nor pulled.
    let mut old = opennotes_core::records::Clip::new("old".into(), 0, 1);
    old.id = "expired-clip".into();
    let json = serde_json::to_string(&old).unwrap();
    assert!(a.store.write_record("clip", &json, None, false).unwrap());
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(report.pushed, 0);
    assert_eq!(a.store.purge_expired_clips().unwrap(), 1);
}

#[test]
fn files_other_than_images_download_on_demand_and_file_clips_sync() {
    let (server, _dir) = server();
    let (mut a, mut b) = joined_pair(&server);
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Files"))
        .unwrap();
    let pdf = a
        .store
        .add_attachment(
            &note,
            b"%PDF report",
            "application/pdf",
            "r.pdf",
            None,
            None,
        )
        .unwrap();
    let png = a
        .store
        .add_attachment(&note, b"\x89PNG", "image/png", "p.png", Some(1), Some(1))
        .unwrap();
    let text_clip = a
        .store
        .add_file_clip(b"hello", "text/plain", "hello.txt", None, None)
        .unwrap();
    let image_clip = a
        .store
        .add_file_clip(b"GIF89a", "image/gif", "a.gif", Some(1), Some(1))
        .unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(report.blobs_uploaded, 4, "{report:?}");

    // Only images come along with a pass.
    let report = sync_once(&mut b.store).unwrap();
    assert_eq!(report.blobs_downloaded, 2, "{report:?}");
    assert!(b.store.has_attachment_bytes(&png.id).unwrap());
    assert!(b.store.has_attachment_bytes(&image_clip.id).unwrap());
    assert!(!b.store.has_attachment_bytes(&pdf.id).unwrap());
    assert!(!b.store.has_attachment_bytes(&text_clip.id).unwrap());
    let clips = b.store.clips().unwrap();
    let on_b = clips.iter().find(|c| c.id == text_clip.id).unwrap();
    assert_eq!(on_b.file.as_ref().unwrap().file_name, "hello.txt");
    assert_eq!(on_b.text, "");

    // The others when asked for.
    assert!(opennotes_sync_client::download_blob(&mut b.store, "attachment", &pdf.id).unwrap());
    assert_eq!(
        b.store.attachment_bytes(&pdf.id).unwrap().unwrap(),
        b"%PDF report"
    );
    assert_eq!(
        opennotes_sync_client::download_all_blobs(&mut b.store).unwrap(),
        1
    );
    assert_eq!(
        b.store.attachment_bytes(&text_clip.id).unwrap().unwrap(),
        b"hello"
    );

    // Deleting a file clip removes its bytes everywhere, the server's blob included.
    a.store.delete_clip(&text_clip.id).unwrap();
    assert!(!a.store.has_attachment_bytes(&text_clip.id).unwrap());
    sync_once(&mut a.store).unwrap();
    sync_once(&mut b.store).unwrap();
    assert!(!b.store.has_attachment_bytes(&text_clip.id).unwrap());
    let account = a.store.account().unwrap().unwrap();
    let client = opennotes_sync_client::HttpClient::new(&account.server_url, Some(&account.token));
    assert!(client.get_blob(&text_clip.id).unwrap().is_none());
    assert!(client.get_blob(&image_clip.id).unwrap().is_some());
}

#[test]
fn pairing_adds_a_device_in_both_directions() {
    use opennotes_sync_client::opennotes_sync::pairing::PairingInvite;
    use opennotes_sync_client::pairing::{Cancel, Guest, Host};
    let (server, _dir) = server();
    let mut a = device();
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Paired"))
        .unwrap();
    register(&mut a.store, &server.url);
    sync_once(&mut a.store).unwrap();

    // The laptop shows a code (QR); the phone scans it.
    let mut host = Host::offer(&a.store).unwrap();
    let shown = host.shown().unwrap().clone();
    assert_eq!(shown.code.len(), 9);
    let invite = PairingInvite::parse(&shown.qr_payload).unwrap();
    let url = server.url.clone();
    let phone = std::thread::spawn(move || {
        let mut b = device();
        let guest = Guest::join(&invite.server_url, &invite.username, &invite.code).unwrap();
        guest
            .complete(&mut b.store, "Pixel 8", &Cancel::default())
            .unwrap();
        let _ = url;
        b
    });
    let pending = host.wait_for_device(&Cancel::default()).unwrap();
    assert_eq!(pending.name, "Pixel 8");
    host.approve(&a.store).unwrap();
    let mut b = phone.join().unwrap();
    sync_once(&mut b.store).unwrap();
    assert_eq!(texts(&b.store, &note), ["Paired"]);
    assert_eq!(account::devices(&a.store).unwrap().len(), 2);

    // A PC without a camera shows its code; the phone types it.
    let guest = Guest::offer(&server.url, "ann").unwrap();
    let code = guest.shown().unwrap().code.clone();
    let pc = std::thread::spawn(move || {
        let mut c = device();
        guest
            .complete(&mut c.store, "Desktop", &Cancel::default())
            .unwrap();
        c
    });
    let mut host = Host::accept(&b.store, &code.to_lowercase()).unwrap();
    assert_eq!(
        host.wait_for_device(&Cancel::default()).unwrap().name,
        "Desktop"
    );
    host.approve(&b.store).unwrap();
    let mut c = pc.join().unwrap();
    sync_once(&mut c.store).unwrap();
    assert_eq!(texts(&c.store, &note), ["Paired"]);

    // A wrong code ends the pairing on both sides.
    let mut host = Host::offer(&a.store).unwrap();
    let wrong = std::thread::spawn({
        let url = server.url.clone();
        move || {
            let mut d = device();
            Guest::join(&url, "ann", "0000-0000").unwrap().complete(
                &mut d.store,
                "Thief",
                &Cancel::default(),
            )
        }
    });
    assert!(matches!(
        host.wait_for_device(&Cancel::default()),
        Err(SyncError::WrongCode)
    ));
    assert!(matches!(wrong.join().unwrap(), Err(SyncError::WrongCode)));
    assert_eq!(account::devices(&a.store).unwrap().len(), 3);

    // Cancelling stops a waiting device.
    let host = Host::offer(&a.store).unwrap();
    let cancel = Cancel::default();
    cancel.cancel();
    let mut waiting = host;
    assert!(matches!(
        waiting.wait_for_device(&cancel),
        Err(SyncError::Cancelled)
    ));
}

#[test]
fn regenerating_moves_everything_to_a_new_key() {
    let (server, _dir) = server();
    let mut a = device();
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Secret\nplan"))
        .unwrap();
    let attachment = a
        .store
        .add_attachment(&note, b"image bytes", "image/png", "p.png", None, None)
        .unwrap();
    let old_passphrase = register(&mut a.store, &server.url);
    sync_once(&mut a.store).unwrap();
    let mut b = device();
    account::login(
        &mut b.store,
        &server.url,
        "ann",
        &old_passphrase,
        "phone",
        false,
    )
    .unwrap();
    sync_once(&mut b.store).unwrap();
    let mut c = device();
    account::login(
        &mut c.store,
        &server.url,
        "ann",
        &old_passphrase,
        "stolen tablet",
        false,
    )
    .unwrap();
    sync_once(&mut c.store).unwrap();
    let tablet = account::devices(&a.store)
        .unwrap()
        .into_iter()
        .find(|d| d.name == "stolen tablet")
        .unwrap();

    // Only the admin device regenerates.
    assert!(matches!(
        account::regenerate_with_params(&mut b.store, &[], &FAST_KDF),
        Err(SyncError::AdminDevice(_))
    ));
    let new_passphrase =
        account::regenerate_with_params(&mut a.store, std::slice::from_ref(&tablet.id), &FAST_KDF)
            .unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert_eq!(
        report.reencrypted, 3,
        "note, attachment record and blob: {report:?}"
    );
    // Everything uses the new key, and old keys are dropped.
    let a_keys = a.store.account().unwrap().unwrap().keyring().unwrap();
    assert_eq!(a_keys.versions().collect::<Vec<_>>(), [2]);

    // The phone picks up the new key; the tablet is out; the old passphrase no longer works.
    set_text(&mut b.store, &note, 1, "plan B");
    sync_once(&mut b.store).unwrap();
    sync_once(&mut a.store).unwrap();
    assert_eq!(texts(&a.store, &note), ["Secret", "plan B"]);
    let b_keys = b.store.account().unwrap().unwrap().keyring().unwrap();
    assert_eq!(b_keys.versions().collect::<Vec<_>>(), [2]);
    assert!(matches!(sync_once(&mut c.store), Err(SyncError::Removed)));
    let mut d = device();
    assert!(matches!(
        account::login(
            &mut d.store,
            &server.url,
            "ann",
            &old_passphrase,
            "new",
            false
        ),
        Err(SyncError::WrongCredentials)
    ));
    account::login(
        &mut d.store,
        &server.url,
        "ann",
        &new_passphrase.text(),
        "new",
        false,
    )
    .unwrap();
    sync_once(&mut d.store).unwrap();
    assert_eq!(texts(&d.store, &note), ["Secret", "plan B"]);
    assert_eq!(
        d.store.attachment_bytes(&attachment.id).unwrap().unwrap(),
        b"image bytes"
    );

    // The phone takes the admin role over with the new passphrase.
    assert!(account::take_over_admin(&b.store, &old_passphrase).is_err());
    account::take_over_admin(&b.store, &new_passphrase.text()).unwrap();
    let devices = account::devices(&b.store).unwrap();
    assert!(devices.iter().find(|d| d.current).unwrap().admin);
}

#[test]
fn a_full_cloud_storage_keeps_changes_on_the_device() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(opennotes_server::config::Config {
        default_quota: Some(50_000),
        ..testing::config(dir.path())
    });
    let mut a = device();
    register(&mut a.store, &server.url);
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Small"))
        .unwrap();
    // A photo larger than the whole storage: its record and blob wait on the device.
    let photo = crypto::random_bytes(60_000);
    a.store
        .add_attachment(&note, &photo, "image/jpeg", "big.jpg", None, None)
        .unwrap();
    let report = sync_once(&mut a.store).unwrap();
    assert!(report.storage_full, "{report:?}");
    assert!(report.pushed >= 1, "the note went out: {report:?}");

    let usage = account::storage_usage(&a.store).unwrap();
    assert_eq!(usage.limit, Some(50_000));
    assert_eq!(usage.used.blobs, 0);
    assert!(usage.used.records > 0);
    assert!(a.store.dirty_count().unwrap() > 0, "the attachment is still to be sent");

    // Still full on the next pass, but nothing breaks.
    assert!(sync_once(&mut a.store).unwrap().storage_full);
}
