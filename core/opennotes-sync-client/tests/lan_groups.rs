//! Local groups without a server (decision 0021): creating one, pairing over a direct
//! connection, syncing, removing a device (new key), taking over the administrator role.

use std::net::SocketAddr;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use opennotes_core::{NoteDocument, crypto};
use opennotes_store::{Store, SyncStorage};
use opennotes_sync::keys::KdfParams;
use opennotes_sync_client::SyncError;
use opennotes_sync_client::group::{self, GroupUpdate};
use opennotes_sync_client::lan::pairing::{self, Listening};
use opennotes_sync_client::lan::{LanConfig, LanEvent, LanNode, Role};
use opennotes_sync_client::pairing::Cancel;

const FAST: KdfParams = KdfParams {
    memory_kib: 64,
    passes: 1,
    parallelism: 1,
};

struct Device {
    dir: tempfile::TempDir,
    key: Vec<u8>,
    store: Store,
    name: String,
}

fn device(name: &str) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let key = crypto::generate_data_key().to_vec();
    let store = Store::open(dir.path(), &key).unwrap();
    Device {
        dir,
        key,
        store,
        name: name.into(),
    }
}

impl Device {
    fn open(&self) -> Store {
        Store::open(self.dir.path(), &self.key).unwrap()
    }

    fn node(&self) -> (LanNode, mpsc::Receiver<LanEvent>) {
        let (tx, rx) = mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        let (path, key) = (self.dir.path().to_path_buf(), self.key.clone());
        let node = LanNode::start(
            Box::new(move || {
                Ok(Box::new(Store::open(&path, &key).unwrap()) as Box<dyn SyncStorage + Send>)
            }),
            LanConfig {
                device_name: self.name.clone(),
                authorize: Box::new(|_| false),
                events: Box::new(move |e| {
                    let _ = tx.lock().unwrap().send(e);
                }),
            },
        )
        .unwrap();
        (node, rx)
    }

    fn public_key(&self) -> String {
        self.store
            .account()
            .unwrap()
            .unwrap()
            .device_key()
            .unwrap()
            .public_base64()
    }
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

fn local(listening: &Listening) -> SocketAddr {
    format!("127.0.0.1:{}", listening.port()).parse().unwrap()
}

/// `member` shows the code, `new` enters it (or the other way round with `new_shows`).
fn pair(member: &Device, new: &Device, new_shows: bool) -> Result<(), SyncError> {
    pair_with_code(member, new, new_shows, None)
}

fn pair_with_code(
    member: &Device,
    new: &Device,
    new_shows: bool,
    typed: Option<&str>,
) -> Result<(), SyncError> {
    let listening = Listening::open().unwrap();
    let (code, id, addr) = (
        listening.code.clone(),
        listening.pairing_id.clone(),
        local(&listening),
    );
    let entered = typed.map(str::to_owned).unwrap_or_else(|| code.clone());
    let (mut member_store, mut new_store) = (member.open(), new.open());
    let new_name = new.name.clone();
    let (show_id, enter_id) = (id.clone(), id);
    let shower = std::thread::spawn(move || {
        let stream = listening.accept(&Cancel::default())?;
        if new_shows {
            pairing::new_device(
                stream,
                &mut new_store,
                &code,
                &show_id,
                &new_name,
                &Cancel::default(),
            )
        } else {
            pairing::member(
                stream,
                &mut member_store,
                &code,
                &show_id,
                &Cancel::default(),
                |_| true,
            )
            .map(|_| ())
        }
    });
    let stream = pairing::connect(addr)?;
    let entering = if new_shows {
        pairing::member(
            stream,
            &mut member.open(),
            &entered,
            &enter_id,
            &Cancel::default(),
            |name| name == new.name,
        )
        .map(|_| ())
    } else {
        pairing::new_device(
            stream,
            &mut new.open(),
            &entered,
            &enter_id,
            &new.name,
            &Cancel::default(),
        )
    };
    let shown = shower.join().unwrap();
    entering.and(shown)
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

fn connect(a: &LanNode, b: &LanNode) {
    a.connect(format!("127.0.0.1:{}", b.port()).parse().unwrap());
    wait("connected", || a.has_peers() && b.has_peers());
}

/// Runs passes on whichever side is the client.
fn sync(pairs: &mut [(&LanNode, &mut Store)]) {
    for (node, store) in pairs.iter_mut() {
        for (peer, result) in node.sync_hosts(&mut **store) {
            let report = result.unwrap_or_else(|e| panic!("{peer}: {e}"));
            assert!(report.problems.is_empty(), "{:?}", report.problems);
        }
    }
}

#[test]
fn a_local_group_pairs_syncs_and_removes_a_device() {
    let mut laptop = device("laptop");
    let mut phone = device("phone");
    let mut tablet = device("tablet");
    let note = laptop
        .store
        .create_note(None, &NoteDocument::from_plain_text("Groceries\nMilk"))
        .unwrap();
    let passphrase = group::create(&mut laptop.store, "laptop", &FAST).unwrap();
    assert!(group::is_admin(&laptop.store).unwrap());

    // The laptop shows the code, the phone enters it; then the tablet shows one for the phone.
    pair(&laptop, &phone, false).unwrap();
    // The phone's store changed on the pairing thread's connection: read it again.
    phone.store = phone.open();
    laptop.store = laptop.open();
    assert_eq!(group::devices(&phone.store).unwrap().len(), 2);
    pair(&phone, &tablet, true).unwrap();
    tablet.store = tablet.open();
    phone.store = phone.open();
    assert_eq!(group::devices(&tablet.store).unwrap().len(), 3);
    // A wrong code ends the pairing on both sides.
    let stranger = device("stranger");
    assert!(matches!(
        pair_with_code(&laptop, &stranger, false, Some("AAAA-AAAA")),
        Err(SyncError::WrongCode)
    ));
    assert!(stranger.open().account().unwrap().is_none());

    // Laptop and tablet don't know each other yet; the phone's group state reaches them.
    let (laptop_node, _laptop_events) = laptop.node();
    let (phone_node, _phone_events) = phone.node();
    let (tablet_node, tablet_events) = tablet.node();
    connect(&laptop_node, &phone_node);
    connect(&tablet_node, &phone_node);
    wait("laptop learns the tablet", || {
        group::devices(&laptop.open()).unwrap().len() == 3
    });
    connect(&laptop_node, &tablet_node);
    sync(&mut [
        (&laptop_node, &mut laptop.store),
        (&phone_node, &mut phone.store),
        (&tablet_node, &mut tablet.store),
    ]);
    sync(&mut [
        (&laptop_node, &mut laptop.store),
        (&phone_node, &mut phone.store),
        (&tablet_node, &mut tablet.store),
    ]);
    assert_eq!(texts(&tablet.store, &note), ["Groceries", "Milk"]);
    let roles: Vec<Role> = phone_node.peers().iter().map(|p| p.role).collect();
    assert_eq!(roles.len(), 2);

    // Only the administrator removes devices; the phone can't.
    assert!(matches!(
        group::remove_device(&mut phone.store, &tablet.public_key(), &FAST),
        Err(SyncError::AdminDevice(_))
    ));
    let tablet_key = tablet.public_key();
    let new_passphrase = group::remove_device(&mut laptop.store, &tablet_key, &FAST).unwrap();
    assert_ne!(new_passphrase.text().as_str(), passphrase.text().as_str());
    laptop_node.share_group();
    wait("the phone gets the new key", || {
        phone
            .open()
            .account()
            .unwrap()
            .unwrap()
            .keyring()
            .unwrap()
            .current_version()
            == 2
    });
    wait("the tablet learns it was removed", || {
        tablet_events
            .try_iter()
            .any(|e| e == LanEvent::GroupChanged(GroupUpdate::Removed))
    });
    assert!(tablet.open().account().unwrap().is_none());
    // Its notes stay.
    assert_eq!(texts(&tablet.open(), &note), ["Groceries", "Milk"]);
    drop(tablet_node);

    // The others keep syncing with the new key (new connections use it).
    drop((laptop_node, phone_node));
    laptop.store = laptop.open();
    phone.store = phone.open();
    let (laptop_node, _e1) = laptop.node();
    let (phone_node, _e2) = phone.node();
    connect(&laptop_node, &phone_node);
    let fresh = phone
        .store
        .create_note(None, &NoteDocument::from_plain_text("After the removal"))
        .unwrap();
    phone_node.notify_changed();
    sync(&mut [
        (&laptop_node, &mut laptop.store),
        (&phone_node, &mut phone.store),
    ]);
    assert_eq!(texts(&laptop.store, &fresh), ["After the removal"]);

    // The phone takes the administrator role with the new passphrase.
    assert!(matches!(
        group::take_over(&mut phone.store, &passphrase.text()),
        Err(SyncError::WrongCredentials)
    ));
    group::take_over(&mut phone.store, &new_passphrase.text()).unwrap();
    assert!(group::is_admin(&phone.store).unwrap());
    phone_node.share_group();
    wait("the laptop hands the role over", || {
        !group::is_admin(&laptop.open()).unwrap()
    });
}
