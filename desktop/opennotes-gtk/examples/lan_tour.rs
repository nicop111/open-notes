//! LAN sync through the real window (decision 0021), for visual checks: the window starts a local
//! group, shows a code, a headless second device ("phone") in this process types it – finding the
//! window's open pairing by mDNS on this machine's network – and joins; then both find each other
//! by mDNS (daily discovery tag) and sync notes in both directions without any server.
//! `dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
//!     target/debug/examples/lan_tour <screenshot dir>`

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::{NoteDocument, crypto};
use opennotes_app::opennotes_store::{NoteFilter, Store, SyncStorage};
use opennotes_app::opennotes_sync_client::lan::discovery::{Discovery, find_pairings};
use opennotes_app::opennotes_sync_client::lan::pairing;
use opennotes_app::opennotes_sync_client::lan::{LanConfig, LanNode};
use opennotes_app::opennotes_sync_client::pairing::Cancel;
use opennotes_app::{AppPaths, KeyStore, Startup};
use opennotes_gtk::window::Window;
use zeroize::Zeroizing;

#[derive(Default)]
struct MemoryKeys(RefCell<Option<Vec<u8>>>);

impl KeyStore for MemoryKeys {
    fn load(&self) -> opennotes_app::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(self.0.borrow().clone().map(Zeroizing::new))
    }
    fn save(&self, key: &[u8]) -> opennotes_app::Result<()> {
        *self.0.borrow_mut() = Some(key.to_vec());
        Ok(())
    }
}

type Step = (&'static str, Box<dyn Fn(&Rc<Window>)>);

/// The headless phone: its store directory and key, and (once joined) its LAN node.
struct Phone {
    dir: PathBuf,
    key: Vec<u8>,
    node: Option<(Arc<LanNode>, Discovery)>,
}

impl Phone {
    fn store(&self) -> Store {
        Store::open(&self.dir, &self.key).unwrap()
    }

    /// Starts the node and mDNS discovery like the apps do.
    fn start_lan(&mut self) {
        let (dir, key) = (self.dir.clone(), self.key.clone());
        let node = Arc::new(
            LanNode::start(
                Box::new(move || {
                    Ok(Box::new(Store::open(&dir, &key).unwrap()) as Box<dyn SyncStorage + Send>)
                }),
                LanConfig {
                    device_name: "phone".into(),
                    authorize: Box::new(|_| false),
                    events: Box::new(|e| println!("phone event: {e:?}")),
                },
            )
            .unwrap(),
        );
        let keyring = self.store().account().unwrap().unwrap().keyring().unwrap();
        let weak = Arc::downgrade(&node);
        let discovery = Discovery::start(keyring, node.port(), move |addr| {
            if let Some(node) = weak.upgrade() {
                node.connect(addr);
            }
        })
        .unwrap();
        self.node = Some((node, discovery));
    }

    fn sync(&self) {
        if let Some((node, _)) = &self.node {
            let mut store = self.store();
            for (peer, result) in node.sync_hosts(&mut store) {
                if let Err(e) = result {
                    println!("phone pass with {peer}: {e}");
                }
            }
            node.notify_changed();
        }
    }
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "lan-tour".into()));
    std::fs::create_dir_all(&out).unwrap();
    let base = std::env::temp_dir().join(format!("opennotes-lan-tour-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let phone_dir = base.join("phone");
    std::fs::create_dir_all(&phone_dir).unwrap();
    let phone = Arc::new(Mutex::new(Phone {
        dir: phone_dir,
        key: crypto::generate_data_key().to_vec(),
        node: None,
    }));
    phone
        .lock()
        .unwrap()
        .store()
        .create_note(
            None,
            &NoteDocument::from_plain_text("Written on the phone\nBefore joining"),
        )
        .unwrap();

    let app = adw::Application::new(
        Some("com.example.OpenNotes.LanTour"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let paths = AppPaths::in_dir(&base.join("laptop"));
        let Ok(Startup::Ready(mut session)) = opennotes_app::start(&paths, &MemoryKeys::default())
        else {
            panic!("start")
        };
        session
            .store
            .create_note(
                None,
                &NoteDocument::from_plain_text("Laptop note\nAlready here"),
            )
            .unwrap();
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();

        let (phone1, phone2, phone3) = (phone.clone(), phone.clone(), phone.clone());
        let steps: Vec<Step> = vec![
            ("l01-sync-dialog", Box::new(|w| w.test_action("sync"))),
            (
                "l02-local-group-passphrase",
                Box::new(|w| {
                    w.test_sync_dialog()
                        .unwrap()
                        .test_activate(None, "Sync My Devices");
                }),
            ),
            (
                "l03-local-group",
                Box::new(|w| {
                    if let Some(d) = w.test_sync_dialog() {
                        d.dialog.force_close();
                    }
                    w.test_action("sync");
                }),
            ),
            (
                "l04-code-shown",
                Box::new(|w| w.test_sync_dialog().unwrap().test_add_device()),
            ),
            (
                "l05-add-phone",
                Box::new(move |w| {
                    let code = w
                        .test_sync_dialog()
                        .and_then(|d| d.test_code())
                        .expect("code");
                    let phone = phone1.clone();
                    // The phone types the code: it finds the open pairing by mDNS.
                    std::thread::spawn(move || {
                        let found = find_pairings(Duration::from_secs(3)).unwrap();
                        println!("phone found pairings: {found:?}");
                        let target = found.first().expect("an open pairing nearby");
                        let stream = pairing::connect(target.addr).unwrap();
                        let mut store = phone.lock().unwrap().store();
                        pairing::new_device(
                            stream,
                            &mut store,
                            &code,
                            &target.pairing_id,
                            "phone",
                            &Cancel::default(),
                        )
                        .unwrap();
                        println!("phone joined the group");
                    });
                }),
            ),
            (
                "l06-phone-added",
                Box::new(|w| w.with_sync(|s| s.answer_pairing(true))),
            ),
            (
                "l07-nearby",
                Box::new(move |w| {
                    phone2.lock().unwrap().start_lan();
                    if let Some(d) = w.test_sync_dialog() {
                        d.dialog.force_close();
                    }
                }),
            ),
            ("l08-connected", Box::new(|w| w.test_action("sync"))),
            (
                "l09-phone-notes-arrived",
                Box::new(move |w| {
                    if let Some(d) = w.test_sync_dialog() {
                        d.dialog.force_close();
                    }
                    let phone = phone3.lock().unwrap();
                    phone
                        .store()
                        .create_note(
                            None,
                            &NoteDocument::from_plain_text("Live from the phone\nover the LAN"),
                        )
                        .unwrap();
                    phone.sync();
                    w.test_select_sidebar("All Notes");
                }),
            ),
            (
                "l10-typed-on-laptop",
                Box::new(|w| {
                    w.test_new_note();
                    w.editor()
                        .type_text("Typed on the laptop\nreaches the phone");
                }),
            ),
            ("l11-settled", Box::new(|w| w.sync_now())),
        ];
        let index = Rc::new(Cell::new(0usize));
        let app = app.clone();
        let out = out.clone();
        let phone = phone.clone();
        glib::timeout_add_local(Duration::from_millis(2500), move || {
            // The phone keeps syncing like an app with a peer would.
            if let Ok(p) = phone.try_lock() {
                p.sync();
            }
            let i = index.get();
            if i > 0 {
                window.test_snapshot(&out.join(format!("{}.png", steps[i - 1].0)));
            }
            if i == steps.len() {
                let laptop: Vec<String> = window
                    .session()
                    .store
                    .notes(&NoteFilter::All)
                    .unwrap()
                    .into_iter()
                    .map(|n| n.title)
                    .collect();
                println!("laptop notes: {laptop:?}");
                let p = phone.lock().unwrap();
                let titles: Vec<String> = p
                    .store()
                    .notes(&NoteFilter::All)
                    .unwrap()
                    .into_iter()
                    .map(|n| n.title)
                    .collect();
                println!("phone notes: {titles:?}");
                if let Some((node, _)) = &p.node {
                    println!("phone peers: {:?}", node.peers());
                }
                window.window.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            (steps[i].1)(&window);
            index.set(i + 1);
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args::<&str>(&[])
}
