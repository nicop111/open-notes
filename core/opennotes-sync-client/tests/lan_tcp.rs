//! LAN sync over real TCP connections on localhost: Noise handshake, roles, `seq`
//! notifications, devices of another group refused.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use opennotes_core::{NoteDocument, crypto};
use opennotes_store::{Store, SyncStorage};
use opennotes_sync::keys::{DeviceKey, Keyring};
use opennotes_sync::storage::SyncAccount;
use opennotes_sync_client::lan::{LanConfig, LanEvent, LanNode, Role};

struct Device {
    dir: tempfile::TempDir,
    data_key: Vec<u8>,
    store: Store,
    node: LanNode,
    events: mpsc::Receiver<LanEvent>,
}

fn open(dir: &PathBuf, key: &[u8]) -> Store {
    Store::open(dir, key).unwrap()
}

fn device(keyring: &Keyring, name: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let data_key = crypto::generate_data_key().to_vec();
    let mut store = open(&dir.path().to_path_buf(), &data_key);
    store
        .save_account(&SyncAccount {
            // A server account (never contacted here): membership is the app's `authorize`.
            server_url: "https://notes.example.invalid".into(),
            username: String::new(),
            account_id: "group".into(),
            device_id: name.into(),
            token: String::new(),
            secrets: SyncAccount::encode_secrets(keyring, &DeviceKey::generate()),
            last_seq: 0,
        })
        .unwrap();
    let (tx, rx) = mpsc::channel();
    let path = dir.path().to_path_buf();
    let factory_key = data_key.clone();
    let tx = std::sync::Mutex::new(tx);
    let node = LanNode::start(
        Box::new(move || Ok(Box::new(open(&path, &factory_key)) as Box<dyn SyncStorage + Send>)),
        LanConfig {
            device_name: name.into(),
            authorize: Box::new(|_| true),
            events: Box::new(move |e| {
                let _ = tx.lock().unwrap().send(e);
            }),
        },
    )
    .unwrap();
    Device {
        dir,
        data_key,
        store,
        node,
        events: rx,
    }
}

fn addr(d: &Device) -> SocketAddr {
    format!("127.0.0.1:{}", d.node.port()).parse().unwrap()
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

/// (client, host) of a connected pair.
fn connected_pair(keyring: &Keyring) -> (Device, Device) {
    let a = device(keyring, "laptop");
    let b = device(keyring, "phone");
    a.node.connect(addr(&b));
    wait("connected", || {
        !a.node.peers().is_empty() && !b.node.peers().is_empty()
    });
    if a.node.peers()[0].role == Role::Host {
        (a, b)
    } else {
        (b, a)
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

fn sync(client: &mut Device) {
    for (peer, result) in client.node.sync_hosts(&mut client.store) {
        let report = result.unwrap_or_else(|e| panic!("{peer}: {e}"));
        assert!(report.problems.is_empty(), "{:?}", report.problems);
    }
}

#[test]
fn devices_sync_over_tcp_with_notifications() {
    let keyring = Keyring::generate();
    let (mut client, mut host) = connected_pair(&keyring);
    assert_eq!(
        client.node.peers()[0].name,
        if host.node.peers()[0].name == "laptop" {
            "phone"
        } else {
            "laptop"
        }
    );
    assert_eq!(host.node.peers()[0].role, Role::Client);

    // Client → host, with an image.
    let note = client
        .store
        .create_note(None, &NoteDocument::from_plain_text("Groceries\nMilk"))
        .unwrap();
    let image = client
        .store
        .add_attachment(
            &note,
            &vec![7u8; 3 * 1024 * 1024],
            "image/png",
            "big.png",
            Some(4),
            Some(3),
        )
        .unwrap();
    sync(&mut client);
    assert_eq!(texts(&host.store, &note), ["Groceries", "Milk"]);
    assert_eq!(
        host.store
            .attachment_bytes(&image.id)
            .unwrap()
            .unwrap()
            .len(),
        3 * 1024 * 1024
    );
    // The host reported what the client wrote.
    wait("written event", || {
        host.events
            .try_iter()
            .any(|e| matches!(e, LanEvent::Written { records } if records.iter().any(|(_, id)| id == &note)))
    });

    // Host → client: a save on the host, a notification, a pull.
    while client.events.try_recv().is_ok() {}
    let on_host = host
        .store
        .create_note(None, &NoteDocument::from_plain_text("From the phone"))
        .unwrap();
    let start = Instant::now();
    host.node.notify_changed();
    wait("host changed", || {
        client
            .events
            .try_iter()
            .any(|e| matches!(e, LanEvent::HostChanged { .. }))
    });
    sync(&mut client);
    let latency = start.elapsed();
    assert_eq!(texts(&client.store, &on_host), ["From the phone"]);
    assert!(latency < Duration::from_millis(500), "took {latency:?}");

    // Host → client: an image (the client downloads it in its pass).
    let photo = host
        .store
        .add_attachment(
            &on_host,
            &vec![9u8; 5 * 1024 * 1024 + 17],
            "image/jpeg",
            "photo.jpg",
            Some(4),
            Some(3),
        )
        .unwrap();
    host.node.notify_changed();
    sync(&mut client);
    assert_eq!(
        client
            .store
            .attachment_bytes(&photo.id)
            .unwrap()
            .map(|b| b.len()),
        Some(5 * 1024 * 1024 + 17)
    );
    let _ = (&client.dir, &client.data_key, &host.dir, &host.data_key);
}

#[test]
fn another_group_cannot_connect() {
    let a = device(&Keyring::generate(), "mine");
    let b = device(&Keyring::generate(), "stranger");
    a.node.connect(addr(&b));
    std::thread::sleep(Duration::from_millis(500));
    assert!(a.node.peers().is_empty());
    assert!(b.node.peers().is_empty());
}

#[test]
fn both_sides_connecting_keep_one_connection() {
    let keyring = Keyring::generate();
    let a = device(&keyring, "a");
    let b = device(&keyring, "b");
    a.node.connect(addr(&b));
    b.node.connect(addr(&a));
    wait("connected", || {
        a.node.peers().len() == 1 && b.node.peers().len() == 1
    });
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(a.node.peers().len(), 1);
    assert_eq!(b.node.peers().len(), 1);
    // Still working after the duplicate was closed.
    let roles = (a.node.peers()[0].role, b.node.peers()[0].role);
    assert!(
        matches!(
            roles,
            (Role::Host, Role::Client) | (Role::Client, Role::Host)
        ),
        "{roles:?}"
    );
}

/// Real mDNS on this machine's network interfaces (needs multicast; run with
/// `cargo test -p opennotes-sync-client --features mdns --test lan_tcp -- --ignored`).
#[cfg(feature = "mdns")]
#[test]
#[ignore]
fn devices_find_each_other_via_mdns() {
    use opennotes_sync_client::lan::discovery::Discovery;
    let keyring = Keyring::generate();
    let a = device(&keyring, "a");
    let b = device(&keyring, "b");
    let stranger = device(&Keyring::generate(), "stranger");
    let start = |d: &Device, keyring: &Keyring| {
        let found = std::sync::Arc::new(std::sync::Mutex::new(Vec::<SocketAddr>::new()));
        let sink = found.clone();
        let discovery = Discovery::start(keyring.clone(), d.node.port(), move |addr| {
            sink.lock().unwrap().push(addr)
        })
        .unwrap();
        (discovery, found)
    };
    let (_da, found_a) = start(&a, &keyring);
    let (_db, _found_b) = start(&b, &keyring);
    let (_ds, _) = start(&stranger, &Keyring::generate());
    wait("found b", || {
        found_a
            .lock()
            .unwrap()
            .iter()
            .any(|addr| addr.port() == b.node.port())
    });
    assert!(
        !found_a
            .lock()
            .unwrap()
            .iter()
            .any(|addr| addr.port() == stranger.node.port()),
        "another group's device must not match"
    );
    let addr = *found_a
        .lock()
        .unwrap()
        .iter()
        .find(|a| a.port() == b.node.port())
        .unwrap();
    a.node.connect(addr);
    wait("connected", || !a.node.peers().is_empty());
}
