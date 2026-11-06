//! LAN sync between devices without a server (spec/SYNC.md, "LAN sync and local groups"): the
//! client runs the engine against the host's request handlers, in process.

use opennotes_core::{Block, NoteDocument, RichText, crypto};
use opennotes_store::{Store, SyncStorage};
use opennotes_sync::keys::{DeviceKey, Keyring};
use opennotes_sync::protocol::{Envelope, PullResponse, PushResponse};
use opennotes_sync::storage::SyncAccount;
use opennotes_sync_client::lan::host;
use opennotes_sync_client::{Remote, Result, SyncReport, sync_with_peer};

struct Device {
    store: Store,
    key: String,
    _dir: tempfile::TempDir,
}

/// A device of the group with `keyring` (no server: empty URL and token).
fn device(keyring: &Keyring, name: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path(), &crypto::generate_data_key()).unwrap();
    let device_key = DeviceKey::generate();
    store
        .save_account(&SyncAccount {
            server_url: String::new(),
            username: String::new(),
            account_id: "group".into(),
            device_id: name.into(),
            token: String::new(),
            secrets: SyncAccount::encode_secrets(keyring, &device_key),
            last_seq: 0,
        })
        .unwrap();
    Device {
        store,
        key: device_key.public_base64(),
        _dir: dir,
    }
}

/// The host's request handlers as a [`Remote`].
struct Direct<'a> {
    host: &'a mut Store,
    key: Keyring,
}

impl<'a> Direct<'a> {
    fn new(host: &'a mut Store) -> Direct<'a> {
        let key = host.account().unwrap().unwrap().keyring().unwrap();
        Direct { host, key }
    }
}

impl Remote for Direct<'_> {
    fn pull(&mut self, after: i64) -> Result<PullResponse> {
        host::pull(self.host, &self.key, after, None)
    }
    fn push(&mut self, envelopes: Vec<Envelope>) -> Result<PushResponse> {
        host::push(self.host, &self.key, envelopes)
    }
    fn put_blob(&mut self, id: &str, blob: &[u8]) -> Result<()> {
        host::put_blob(self.host, &self.key, id, blob)
    }
    fn get_blob(&mut self, id: &str) -> Result<Option<Vec<u8>>> {
        host::get_blob(self.host, &self.key, id)
    }
}

/// One pass of `client` against `host`.
fn sync(client: &mut Device, host: &mut Device) -> SyncReport {
    let report = sync_with_peer(
        &mut client.store,
        &mut Direct::new(&mut host.store),
        &host.key,
    )
    .unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    report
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

/// Every record of both devices, without the local `revision`.
fn records(store: &Store) -> Vec<String> {
    let mut out = Vec::new();
    for change in store.changed_since(0, 10_000).unwrap() {
        let local = store
            .record(&change.record_type, &change.id)
            .unwrap()
            .unwrap();
        let mut value: serde_json::Value = serde_json::from_str(&local.json).unwrap();
        value.as_object_mut().unwrap().remove("revision");
        out.push(format!("{} {}", change.record_type, value));
    }
    out.sort();
    out
}

#[test]
fn notes_travel_both_ways_and_settle() {
    let keyring = Keyring::generate();
    let mut a = device(&keyring, "a");
    let mut b = device(&keyring, "b");
    let folder = a.store.create_folder("Work", None).unwrap();
    let on_a = a
        .store
        .create_note(
            Some(&folder.id),
            &NoteDocument::from_plain_text("Groceries\nMilk"),
        )
        .unwrap();
    let on_b = b
        .store
        .create_note(None, &NoteDocument::from_plain_text("Trip\nTickets"))
        .unwrap();

    let first = sync(&mut a, &mut b);
    assert!(first.pushed >= 2, "{first:?}");
    assert_eq!(texts(&b.store, &on_a), ["Groceries", "Milk"]);
    assert_eq!(texts(&a.store, &on_b), ["Trip", "Tickets"]);
    assert_eq!(b.store.folder(&folder.id).unwrap().name, "Work");
    assert_eq!(records(&a.store), records(&b.store));

    // Nothing left to do on either side.
    let again = sync(&mut a, &mut b);
    assert_eq!((again.pushed, again.pulled), (0, 0), "{again:?}");

    // A change on the host reaches the client with the next pass, and back.
    set_text(&mut b.store, &on_a, 1, "Oat milk");
    let pass = sync(&mut a, &mut b);
    assert_eq!((pass.pulled, pass.pushed), (1, 0), "{pass:?}");
    assert_eq!(texts(&a.store, &on_a), ["Groceries", "Oat milk"]);
    set_text(&mut a.store, &on_b, 0, "Trip to Rome");
    let pass = sync(&mut a, &mut b);
    assert_eq!((pass.pulled, pass.pushed), (0, 1), "{pass:?}");
    assert_eq!(texts(&b.store, &on_b), ["Trip to Rome", "Tickets"]);
    assert_eq!(records(&a.store), records(&b.store));
}

#[test]
fn concurrent_edits_merge() {
    let keyring = Keyring::generate();
    let mut a = device(&keyring, "a");
    let mut b = device(&keyring, "b");
    let note = a
        .store
        .create_note(
            None,
            &NoteDocument::from_plain_text("Meeting\nAgenda\nNotes"),
        )
        .unwrap();
    sync(&mut a, &mut b);

    // Different paragraphs: both changes survive.
    set_text(&mut a.store, &note, 1, "Agenda: budget");
    set_text(&mut b.store, &note, 2, "Notes: approved");
    sync(&mut a, &mut b);
    assert_eq!(
        texts(&a.store, &note),
        ["Meeting", "Agenda: budget", "Notes: approved"]
    );
    assert_eq!(texts(&b.store, &note), texts(&a.store, &note));

    // The same paragraph: the client's version wins, the host's stays as a conflict copy.
    set_text(&mut a.store, &note, 0, "Meeting (a)");
    set_text(&mut b.store, &note, 0, "Meeting (b)");
    let report = sync(&mut a, &mut b);
    assert_eq!(
        report.conflicts, 0,
        "the pull merged before the push: {report:?}"
    );
    let merged = texts(&a.store, &note);
    assert_eq!(&merged[..2], ["Meeting (a)", "Meeting (b)"]);
    assert_eq!(texts(&b.store, &note), merged);
    assert_eq!(records(&a.store), records(&b.store));
}

#[test]
fn a_write_between_pull_and_push_is_a_conflict_that_merges() {
    let keyring = Keyring::generate();
    let mut a = device(&keyring, "a");
    let mut b = device(&keyring, "b");
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("One\nTwo"))
        .unwrap();
    sync(&mut a, &mut b);
    set_text(&mut a.store, &note, 0, "One (a)");
    // The client pushes with a base the host already moved past.
    set_text(&mut b.store, &note, 1, "Two (b)");
    let mut remote = Direct::new(&mut b.store);
    let report = {
        // Push only: no pull first, so the host's change is unknown to the client.
        struct PushFirst<'a, 'b>(&'a mut Direct<'b>, bool);
        impl Remote for PushFirst<'_, '_> {
            fn pull(&mut self, after: i64) -> Result<PullResponse> {
                if !self.1 {
                    self.1 = true;
                    return Ok(PullResponse {
                        envelopes: vec![],
                        seq: after,
                        more: false,
                        key_version: self.0.key.current_version(),
                    });
                }
                self.0.pull(after)
            }
            fn push(&mut self, envelopes: Vec<Envelope>) -> Result<PushResponse> {
                self.0.push(envelopes)
            }
            fn put_blob(&mut self, id: &str, blob: &[u8]) -> Result<()> {
                self.0.put_blob(id, blob)
            }
            fn get_blob(&mut self, id: &str) -> Result<Option<Vec<u8>>> {
                self.0.get_blob(id)
            }
        }
        sync_with_peer(&mut a.store, &mut PushFirst(&mut remote, false), &b.key).unwrap()
    };
    assert_eq!(report.conflicts, 1, "{report:?}");
    assert_eq!(texts(&a.store, &note), ["One (a)", "Two (b)"]);
    assert_eq!(texts(&b.store, &note), ["One (a)", "Two (b)"]);
}

#[test]
fn deletions_and_files_travel() {
    let keyring = Keyring::generate();
    let mut a = device(&keyring, "a");
    let mut b = device(&keyring, "b");
    let note = a
        .store
        .create_note(None, &NoteDocument::from_plain_text("Photo"))
        .unwrap();
    let image = a
        .store
        .add_attachment(
            &note,
            b"\x89PNG fake image",
            "image/png",
            "a.png",
            Some(4),
            Some(3),
        )
        .unwrap();
    let report = sync(&mut a, &mut b);
    assert_eq!(report.blobs_uploaded, 1, "{report:?}");
    assert_eq!(
        b.store.attachment_bytes(&image.id).unwrap().unwrap(),
        b"\x89PNG fake image"
    );

    // An image added on the host is downloaded by the client.
    let other = b
        .store
        .create_note(None, &NoteDocument::from_plain_text("Scan"))
        .unwrap();
    let scan = b
        .store
        .add_attachment(
            &other,
            b"\x89PNG scan",
            "image/png",
            "s.png",
            Some(4),
            Some(3),
        )
        .unwrap();
    let report = sync(&mut a, &mut b);
    assert_eq!(report.blobs_downloaded, 1, "{report:?}");
    assert_eq!(
        a.store.attachment_bytes(&scan.id).unwrap().unwrap(),
        b"\x89PNG scan"
    );

    // Deleting for good leaves a tombstone that reaches the other device.
    b.store.delete_note_permanently(&note).unwrap();
    sync(&mut a, &mut b);
    let local = a.store.record("note", &note).unwrap().unwrap();
    let value: serde_json::Value = serde_json::from_str(&local.json).unwrap();
    assert!(value["deletedAt"].is_i64(), "{value}");
    assert_eq!(records(&a.store), records(&b.store));
}

#[test]
fn three_devices_converge() {
    let keyring = Keyring::generate();
    let mut devices: Vec<Device> = ["a", "b", "c"]
        .iter()
        .map(|n| device(&keyring, n))
        .collect();
    // Hosts are the devices with the higher key.
    devices.sort_by(|x, y| x.key.as_bytes().cmp(y.key.as_bytes()));
    let mut notes = Vec::new();
    for (i, d) in devices.iter_mut().enumerate() {
        notes.push(
            d.store
                .create_note(
                    None,
                    &NoteDocument::from_plain_text(&format!("Note {i}\nBody")),
                )
                .unwrap(),
        );
    }
    let [a, b, c] = &mut devices[..] else {
        unreachable!()
    };
    // a ↔ b, b ↔ c, then a ↔ c: everything everywhere.
    sync(a, b);
    sync(b, c);
    sync(a, c);
    sync(a, b);
    for d in [&*a, &*b, &*c] {
        for (i, note) in notes.iter().enumerate() {
            assert_eq!(texts(&d.store, note), [format!("Note {i}"), "Body".into()]);
        }
    }
    assert_eq!(records(&a.store), records(&b.store));
    assert_eq!(records(&b.store), records(&c.store));
    // Settled: further passes move nothing.
    for (x, y) in [(0, 1), (1, 2), (0, 2)] {
        let (left, right) = devices.split_at_mut(y);
        let report = sync(&mut left[x], &mut right[0]);
        assert_eq!(
            (report.pushed, report.pulled),
            (0, 0),
            "{x}↔{y}: {report:?}"
        );
    }
}

mod with_server {
    use super::*;
    use opennotes_server::testing::{self, FAST_KDF, TestServer};
    use opennotes_sync_client::{account, sync_once};

    fn server_device(
        server: &TestServer,
        passphrase: Option<&str>,
        name: &str,
    ) -> (Device, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::open(dir.path(), &crypto::generate_data_key()).unwrap();
        let passphrase = match passphrase {
            None => {
                let (_, p) = account::register_with_params(
                    &mut store,
                    &server.url,
                    "ann",
                    None,
                    name,
                    &FAST_KDF,
                )
                .unwrap();
                p.text().to_string()
            }
            Some(p) => {
                account::login(&mut store, &server.url, "ann", p, name, false).unwrap();
                p.to_owned()
            }
        };
        let key = store.account().unwrap().unwrap().device_key().unwrap();
        (
            Device {
                store,
                key: key.public_base64(),
                _dir: dir,
            },
            passphrase,
        )
    }

    /// Client/host by key order, like real devices.
    fn lan(x: &mut Device, y: &mut Device) -> SyncReport {
        if x.key.as_bytes() < y.key.as_bytes() {
            sync(x, y)
        } else {
            sync(y, x)
        }
    }

    fn server_pass(d: &mut Device) -> SyncReport {
        let report = sync_once(&mut d.store).unwrap();
        assert!(report.problems.is_empty(), "{:?}", report.problems);
        report
    }

    #[test]
    fn server_and_lan_together_settle() {
        let dir = tempfile::tempdir().unwrap();
        let server = TestServer::start(testing::config(dir.path()));
        let (mut a, passphrase) = server_device(&server, None, "laptop");
        let (mut b, _) = server_device(&server, Some(&passphrase), "phone");

        let note = a
            .store
            .create_note(None, &NoteDocument::from_plain_text("Shared\nText"))
            .unwrap();
        // Over the LAN first, then both talk to the server.
        lan(&mut a, &mut b);
        assert_eq!(texts(&b.store, &note), ["Shared", "Text"]);
        server_pass(&mut a);
        server_pass(&mut b);

        // Edits on both sides, spread over both paths in a mixed order.
        set_text(&mut a.store, &note, 0, "Shared (laptop)");
        set_text(&mut b.store, &note, 1, "Text (phone)");
        server_pass(&mut b);
        lan(&mut a, &mut b);
        server_pass(&mut a);
        server_pass(&mut b);
        lan(&mut a, &mut b);
        for d in [&a, &b] {
            assert_eq!(texts(&d.store, &note), ["Shared (laptop)", "Text (phone)"]);
        }
        assert_eq!(records(&a.store), records(&b.store));

        // Settled: no more traffic on either path, no conflict copies.
        for _ in 0..2 {
            for d in [&mut a, &mut b] {
                let r = server_pass(d);
                assert_eq!(
                    (r.pushed, r.pulled, r.conflicts),
                    (0, 0, 0),
                    "server: {r:?}"
                );
            }
            let r = lan(&mut a, &mut b);
            assert_eq!((r.pushed, r.pulled), (0, 0), "lan: {r:?}");
        }
        assert_eq!(a.store.dirty_count().unwrap(), 0);
        assert_eq!(b.store.dirty_count().unwrap(), 0);
        assert_eq!(texts(&a.store, &note).len(), 2, "no conflict copies");
    }

    #[test]
    fn a_photo_from_a_nearby_device_is_uploaded_once() {
        let dir = tempfile::tempdir().unwrap();
        let server = TestServer::start(testing::config(dir.path()));
        let (mut a, passphrase) = server_device(&server, None, "laptop");
        let (mut b, _) = server_device(&server, Some(&passphrase), "phone");
        server_pass(&mut a);
        server_pass(&mut b);

        let note = a
            .store
            .create_note(None, &NoteDocument::from_plain_text("Photo"))
            .unwrap();
        let photo = a
            .store
            .add_attachment(
                &note,
                &vec![5u8; 7 * 1024 * 1024],
                "image/jpeg",
                "p.jpg",
                None,
                None,
            )
            .unwrap();
        lan(&mut a, &mut b);
        assert!(b.store.has_attachment_bytes(&photo.id).unwrap());

        // The phone got it from the laptop: the photo waits (2 s + 1 s per 2 MB, here 5.5 s)
        // instead of going to the server a second time. (The note's 2 s may already be over:
        // the 7 MB took a while in a debug build.)
        let r = server_pass(&mut b);
        assert_eq!(r.blobs_uploaded, 0, "{r:?}");
        assert!(r.retry_in_ms.is_some_and(|w| w <= 5_500), "{r:?}");

        // The laptop uploads; the phone's next pass only learns that it is there.
        let r = server_pass(&mut a);
        assert_eq!(r.blobs_uploaded, 1, "{r:?}");
        let r = server_pass(&mut b);
        assert_eq!((r.blobs_uploaded, r.conflicts), (0, 0), "{r:?}");
        assert_eq!(r.retry_in_ms, None);
        assert_eq!(b.store.dirty_count().unwrap(), 0);
    }

    #[test]
    fn a_change_from_a_nearby_device_goes_out_after_the_wait_if_its_device_does_not() {
        let dir = tempfile::tempdir().unwrap();
        let server = TestServer::start(testing::config(dir.path()));
        let (mut a, passphrase) = server_device(&server, None, "laptop");
        let (mut b, _) = server_device(&server, Some(&passphrase), "phone");
        server_pass(&mut a);
        server_pass(&mut b);

        let note = a
            .store
            .create_note(None, &NoteDocument::from_plain_text("Written offline"))
            .unwrap();
        lan(&mut a, &mut b);
        // The laptop never reaches the server.
        let r = server_pass(&mut b);
        assert_eq!(r.pushed, 0, "{r:?}");
        std::thread::sleep(std::time::Duration::from_millis(
            r.retry_in_ms.unwrap() as u64 + 50,
        ));
        let r = server_pass(&mut b);
        assert!(r.pushed >= 1, "{r:?}");

        // Edited on the phone meanwhile: its own change goes out at once.
        let other = a
            .store
            .create_note(None, &NoteDocument::from_plain_text("Shared"))
            .unwrap();
        lan(&mut a, &mut b);
        set_text(&mut b.store, &other, 0, "Shared, edited on the phone");
        let r = server_pass(&mut b);
        assert!(r.pushed >= 1 && r.retry_in_ms.is_none(), "{r:?}");
        let _ = note;
    }
}
