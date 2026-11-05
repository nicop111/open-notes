//! A local group connects a server and leaves it again (decision 0021, milestone 3).

use std::time::{Duration, Instant};

use opennotes_core::{NoteDocument, crypto};
use opennotes_server::testing::{self, FAST_KDF, TestServer};
use opennotes_store::{Store, SyncStorage};
use opennotes_sync_client::group::{self, GroupUpdate};
use opennotes_sync_client::lan::pairing::{self, Listening};
use opennotes_sync_client::lan::{LanConfig, LanNode};
use opennotes_sync_client::pairing::Cancel;
use opennotes_sync_client::{SyncError, account, server_link, sync_once};

struct Device {
    dir: tempfile::TempDir,
    key: Vec<u8>,
    store: Store,
}

fn device() -> Device {
    let dir = tempfile::tempdir().unwrap();
    let key = crypto::generate_data_key().to_vec();
    let store = Store::open(dir.path(), &key).unwrap();
    Device { dir, key, store }
}

impl Device {
    fn reopen(&mut self) {
        self.store = Store::open(self.dir.path(), &self.key).unwrap();
    }

    fn node(&self) -> LanNode {
        let (path, key) = (self.dir.path().to_path_buf(), self.key.clone());
        LanNode::start(
            Box::new(move || {
                Ok(Box::new(Store::open(&path, &key).unwrap()) as Box<dyn SyncStorage + Send>)
            }),
            LanConfig {
                device_name: "device".into(),
                authorize: Box::new(|_| true),
                events: Box::new(|_| {}),
            },
        )
        .unwrap()
    }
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

fn pair(member: &Device, new: &Device) {
    let listening = Listening::open().unwrap();
    let (code, id) = (listening.code.clone(), listening.pairing_id.clone());
    let addr = format!("127.0.0.1:{}", listening.port()).parse().unwrap();
    let mut member_store = Store::open(member.dir.path(), &member.key).unwrap();
    let (member_code, member_id) = (code.clone(), id.clone());
    let thread = std::thread::spawn(move || {
        let stream = listening.accept(&Cancel::default()).unwrap();
        pairing::member(
            stream,
            &mut member_store,
            &member_code,
            &member_id,
            &Cancel::default(),
            |_| true,
        )
        .unwrap();
    });
    let mut new_store = Store::open(new.dir.path(), &new.key).unwrap();
    let stream = pairing::connect(addr).unwrap();
    pairing::new_device(
        stream,
        &mut new_store,
        &code,
        &id,
        "phone",
        &Cancel::default(),
    )
    .unwrap();
    thread.join().unwrap();
}

fn wait(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "timed out: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn pass(d: &mut Device) -> opennotes_sync_client::SyncReport {
    let report = sync_once(&mut d.store).unwrap();
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    report
}

fn lan_passes(pairs: [(&LanNode, &mut Store); 2]) {
    for (node, store) in pairs {
        for (_, result) in node.sync_hosts(store) {
            result.unwrap();
        }
    }
}

#[test]
fn a_local_group_connects_a_server_and_leaves_it() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let mut laptop = device();
    let mut phone = device();
    let passphrase = group::create(&mut laptop.store, "laptop", &FAST_KDF).unwrap();
    pair(&laptop, &phone);
    laptop.reopen();
    phone.reopen();
    let note = laptop
        .store
        .create_note(None, &NoteDocument::from_plain_text("Before the server"))
        .unwrap();

    // A wrong passphrase is refused; the group's own connects.
    let wrong = opennotes_sync::keys::Passphrase::generate();
    assert!(matches!(
        server_link::connect(
            &mut laptop.store,
            &server.url,
            "ann",
            None,
            &wrong.text(),
            "laptop"
        ),
        Err(SyncError::WrongCredentials)
    ));
    server_link::connect(
        &mut laptop.store,
        &server.url,
        "ann",
        None,
        &passphrase.text(),
        "laptop",
    )
    .unwrap();
    assert!(!laptop.store.account().unwrap().unwrap().is_local());
    pass(&mut laptop);

    // The phone learns of the server from the new epoch (a peer passes it on).
    let state = group::state(&laptop.store).unwrap().unwrap();
    assert_eq!(
        group::receive(&mut phone.store, &state).unwrap(),
        GroupUpdate::JoinedServer
    );
    assert!(!phone.store.account().unwrap().unwrap().is_local());
    pass(&mut phone);
    assert_eq!(texts(&phone.store, &note), ["Before the server"]);
    assert_eq!(account::devices(&phone.store).unwrap().len(), 2);

    // Leaving: the administrator device downloads everything and takes the group off.
    let on_server = phone
        .store
        .create_note(
            None,
            &NoteDocument::from_plain_text("Written on the server"),
        )
        .unwrap();
    pass(&mut phone);
    server_link::leave(&mut laptop.store, None, "laptop").unwrap();
    assert!(laptop.store.account().unwrap().unwrap().is_local());
    assert_eq!(texts(&laptop.store, &on_server), ["Written on the server"]);
    let report = pass(&mut phone);
    assert!(report.left_server);
    assert!(phone.store.account().unwrap().unwrap().is_local());
    assert_eq!(group::devices(&phone.store).unwrap().len(), 2);

    // And the two keep syncing over the LAN.
    let (laptop_node, phone_node) = (laptop.node(), phone.node());
    phone_node.connect(format!("127.0.0.1:{}", laptop_node.port()).parse().unwrap());
    wait("connected", || {
        laptop_node.has_peers() && phone_node.has_peers()
    });
    let after = laptop
        .store
        .create_note(None, &NoteDocument::from_plain_text("Local again"))
        .unwrap();
    lan_passes([
        (&laptop_node, &mut laptop.store),
        (&phone_node, &mut phone.store),
    ]);
    lan_passes([
        (&laptop_node, &mut laptop.store),
        (&phone_node, &mut phone.store),
    ]);
    assert_eq!(texts(&phone.store, &after), ["Local again"]);
}

#[test]
fn an_account_created_on_the_server_can_leave() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let mut laptop = device();
    let mut phone = device();
    let (_, passphrase) = account::register_with_params(
        &mut laptop.store,
        &server.url,
        "bob",
        None,
        "laptop",
        &FAST_KDF,
    )
    .unwrap();
    account::login(
        &mut phone.store,
        &server.url,
        "bob",
        &passphrase.text(),
        "phone",
        false,
    )
    .unwrap();
    let note = phone
        .store
        .create_note(None, &NoteDocument::from_plain_text("Synced"))
        .unwrap();
    pass(&mut phone);
    pass(&mut laptop);
    // Only the administrator device can take the group off the server.
    assert!(matches!(
        server_link::leave(&mut phone.store, None, "phone"),
        Err(SyncError::WrongCredentials)
    ));
    server_link::leave(&mut laptop.store, None, "laptop").unwrap();
    let report = pass(&mut phone);
    assert!(report.left_server);
    assert!(phone.store.account().unwrap().unwrap().is_local());
    assert_eq!(texts(&laptop.store, &note), ["Synced"]);
}
