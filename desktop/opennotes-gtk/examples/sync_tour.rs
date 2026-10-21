//! Sync through the real window, for visual checks: a local server runs in this process, a
//! headless second device ("phone") writes notes, and the window logs in and shows them live.
//! `dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
//!     target/debug/examples/sync_tour <screenshot dir>`

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use gtk::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::{Block, NoteDocument, RichText, crypto};
use opennotes_app::opennotes_store::{NoteFilter, Store};
use opennotes_app::opennotes_sync_client::{account, sync_once};
use opennotes_app::{AppPaths, KeyStore, Startup};
use opennotes_gtk::window::Window;
use opennotes_server::testing::{self, FAST_KDF, TestServer};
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

/// Runs `f` on the phone in the background (network calls must not block the main loop).
fn on_phone(phone: &Arc<Mutex<Store>>, f: impl FnOnce(&mut Store) + Send + 'static) {
    let phone = phone.clone();
    std::thread::spawn(move || f(&mut phone.lock().unwrap()));
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "sync-tour".into()));
    std::fs::create_dir_all(&out).unwrap();
    let base = std::env::temp_dir().join(format!("opennotes-sync-tour-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);

    let server = TestServer::start(testing::config(&base.join("server")));
    let server_url = server.url.clone();
    // The phone creates the account and a first note.
    let phone_dir = base.join("phone");
    let mut phone = Store::open(&phone_dir, &crypto::generate_data_key()).unwrap();
    phone
        .create_note(
            None,
            &NoteDocument::from_plain_text("Written on the phone\nBefore the laptop joined"),
        )
        .unwrap();
    account::register_with_params(
        &mut phone,
        &server.url,
        "ann",
        "correct-horse-1",
        None,
        "phone",
        &FAST_KDF,
    )
    .unwrap();
    sync_once(&mut phone).unwrap();
    let phone = Arc::new(Mutex::new(phone));

    let app = adw::Application::new(
        Some("com.example.OpenNotes.SyncTour"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    let live_note = Arc::new(Mutex::new(None::<String>));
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

        let url = server_url.clone();
        let (phone1, phone2, phone3) = (phone.clone(), phone.clone(), phone.clone());
        let phone_device = phone
            .lock()
            .unwrap()
            .sync_account()
            .unwrap()
            .unwrap()
            .device_id;
        let (live1, live2, live3) = (live_note.clone(), live_note.clone(), live_note.clone());
        let steps: Vec<Step> = vec![
            ("s01-sync-off", Box::new(|_| {})),
            ("s02-sync-dialog", Box::new(|w| w.test_action("sync"))),
            (
                "s03-logged-in",
                Box::new(move |w| w.sync_login(&url, "ann", "correct-horse-1")),
            ),
            ("s04-first-sync", Box::new(|_| {})),
            (
                "s05-live-from-phone",
                Box::new(move |_| {
                    let live = live1.clone();
                    on_phone(&phone1, move |p| {
                        let id = p
                            .create_note(
                                None,
                                &NoteDocument::from_plain_text(
                                    "Live from the phone\nfirst line\nsecond line",
                                ),
                            )
                            .unwrap();
                        *live.lock().unwrap() = Some(id);
                        sync_once(p).unwrap();
                    });
                }),
            ),
            (
                "s06-open-live-note",
                Box::new(|w| w.test_open_note("Live from the phone")),
            ),
            (
                "s07-edited-on-phone",
                Box::new(move |_| {
                    let id = live2.lock().unwrap().clone().unwrap();
                    on_phone(&phone2, move |p| {
                        let mut doc = p.document(&id).unwrap();
                        if let Block::Text(t) = &mut doc.blocks[2] {
                            t.content = RichText::plain("second line – edited on the phone");
                        }
                        p.save_document(&id, &doc).unwrap();
                        sync_once(p).unwrap();
                    });
                }),
            ),
            (
                "s08-typed-on-laptop",
                Box::new(|w| {
                    w.editor().move_to_end();
                    w.editor().type_text("\nthird line typed on the laptop");
                }),
            ),
            ("s08b-clipboard-open", Box::new(|w| w.test_select_sidebar("Clipboard"))),
            (
                "s08c-clip-from-phone",
                Box::new(move |_| {
                    on_phone(&phone3, |p| {
                        p.add_clip("https://example.org/sent-from-the-phone").unwrap();
                        sync_once(p).unwrap();
                    });
                }),
            ),
            ("s09-account-dialog", Box::new(|w| w.test_action("sync"))),
            (
                "s10-phone-removed",
                Box::new(move |w| w.sync_remove_device(&phone_device)),
            ),
        ];
        let index = Rc::new(Cell::new(0usize));
        let app = app.clone();
        let out = out.clone();
        let phone = phone.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(2000), move || {
            let i = index.get();
            if i > 0 {
                window.test_snapshot(&out.join(format!("{}.png", steps[i - 1].0)));
            }
            if i == steps.len() {
                // What each device ended up with.
                let laptop: Vec<String> = window
                    .session()
                    .store
                    .notes(&NoteFilter::All)
                    .unwrap()
                    .into_iter()
                    .map(|n| n.title)
                    .collect();
                println!("laptop notes: {laptop:?}");
                let mut p = phone.lock().unwrap();
                println!("phone after removal: {:?}", sync_once(&mut *p).err());
                let titles: Vec<String> = p
                    .notes(&NoteFilter::All)
                    .unwrap()
                    .into_iter()
                    .map(|n| n.title)
                    .collect();
                println!("phone notes: {titles:?}");
                if let Some(id) = live3.lock().unwrap().clone() {
                    let texts: Vec<String> = p
                        .document(&id)
                        .unwrap()
                        .blocks
                        .iter()
                        .filter_map(|b| b.as_text().map(|t| t.content.text.clone()))
                        .collect();
                    println!("live note on the phone: {texts:?}");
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
    let code = app.run_with_args::<&str>(&[]);
    drop(server);
    code
}
