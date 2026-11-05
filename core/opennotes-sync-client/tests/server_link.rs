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

#[test]
fn a_device_the_server_refused_waits_for_its_group_and_learns_it_was_removed() {
    use opennotes_sync::keys::public_key_bytes;
    use std::collections::HashSet;
    use std::sync::{Arc, Mutex};

    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let mut laptop = device();
    let mut phone = device();
    let passphrase = group::create(&mut laptop.store, "laptop", &FAST_KDF).unwrap();
    pair(&laptop, &phone);
    laptop.reopen();
    phone.reopen();
    server_link::connect(
        &mut laptop.store,
        &server.url,
        "eve",
        None,
        &passphrase.text(),
        "laptop",
    )
    .unwrap();
    let state = group::state(&laptop.store).unwrap().unwrap();
    group::receive(&mut phone.store, &state).unwrap();
    pass(&mut laptop);
    pass(&mut phone);
    let note = phone
        .store
        .create_note(None, &NoteDocument::from_plain_text("Phone note"))
        .unwrap();

    // The laptop removes the phone on the server (without regenerating).
    let phone_id = phone.store.account().unwrap().unwrap().device_id;
    account::remove_device(&laptop.store, &phone_id).unwrap();
    let report = sync_once(&mut phone.store).unwrap();
    assert!(report.left_server, "the phone waits as a local group");
    let waiting = phone.store.account().unwrap().unwrap();
    assert!(waiting.is_local());
    assert!(waiting.orphaned_at().unwrap().is_some());

    // The laptop's node accepts only the server's devices: the phone is told and forgets.
    let allowed: Arc<Mutex<HashSet<[u8; 32]>>> = Arc::new(Mutex::new(
        account::devices(&laptop.store)
            .unwrap()
            .iter()
            .map(|d| public_key_bytes(&d.public_key).unwrap())
            .collect(),
    ));
    let (path, key) = (laptop.dir.path().to_path_buf(), laptop.key.clone());
    let check = allowed.clone();
    let laptop_node = LanNode::start(
        Box::new(move || {
            Ok(Box::new(Store::open(&path, &key).unwrap()) as Box<dyn SyncStorage + Send>)
        }),
        LanConfig {
            device_name: "laptop".into(),
            authorize: Box::new(move |k| check.lock().unwrap().contains(k)),
            events: Box::new(|_| {}),
        },
    )
    .unwrap();
    let phone_node = phone.node();
    phone_node.connect(format!("127.0.0.1:{}", laptop_node.port()).parse().unwrap());
    wait("the phone forgets the group", || {
        Store::open(phone.dir.path(), &phone.key)
            .unwrap()
            .account()
            .unwrap()
            .is_none()
    });
    phone.reopen();
    assert_eq!(texts(&phone.store, &note), ["Phone note"], "notes stay");
}

#[test]
fn a_waiting_device_gives_up_after_30_days() {
    let mut laptop = device();
    group::create(&mut laptop.store, "laptop", &FAST_KDF).unwrap();
    let now = 1_800_000_000_000;
    // (A local group's account stands in for one the server refused.)
    assert!(group::orphan(&mut laptop.store, now).unwrap());
    assert!(!group::expire_orphaned(&mut laptop.store, now + 29 * 86_400_000).unwrap());
    assert!(laptop.store.account().unwrap().is_some());
    assert!(group::expire_orphaned(&mut laptop.store, now + 31 * 86_400_000).unwrap());
    assert!(laptop.store.account().unwrap().is_none());
}
