//! Registers through the real sync dialog (server and username typed, "Create an Account",
//! invite code, "Create Account") against an invite-mode server and shows the passphrase page:
//! `… -- target/debug/examples/sync_register_check <dir>`. `STALE=1` starts with an account the
//! server doesn't know (it must be dropped, not break the dialog).

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::{AppPaths, KeyStore, Startup};
use opennotes_gtk::window::Window;
use opennotes_server::config::Registration;
use opennotes_server::testing::{self, TestServer};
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

fn descendants(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    let mut child = widget.first_child();
    while let Some(c) = child {
        out.push(c.clone());
        descendants(&c, out);
        child = c.next_sibling();
    }
}

fn main() -> glib::ExitCode {
    let out = std::path::PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "register-check".into()),
    );
    std::fs::create_dir_all(&out).unwrap();
    let base =
        std::env::temp_dir().join(format!("opennotes-register-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let config = opennotes_server::config::Config {
        registration: Registration::Invite,
        min_kdf: opennotes_server::config::Config::with_data_dir(&base).min_kdf,
        ..testing::config(&base.join("server"))
    };
    let invite = {
        let storage =
            opennotes_server::storage::SqliteStorage::open(&config.database_path).unwrap();
        opennotes_server::api::create_invite_code(&storage, None, 1)
            .unwrap()
            .code
    };
    let server = TestServer::start(config);
    let url = server.url.clone();

    let app = adw::Application::new(
        Some("com.example.OpenNotes.RegisterCheck"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let paths = AppPaths::in_dir(&base.join("desktop"));
        let Ok(Startup::Ready(mut session)) = opennotes_app::start(&paths, &MemoryKeys::default())
        else {
            panic!()
        };
        if std::env::var("STALE").is_ok() {
            // A session from an earlier test: the server does not know this token.
            use opennotes_app::opennotes_store::SyncStorage;
            session
                .store
                .save_account(&opennotes_app::opennotes_store::SyncAccount {
                    server_url: url.clone(),
                    username: "alice".into(),
                    account_id: "old".into(),
                    device_id: "old".into(),
                    token: "stale-token".into(),
                    secrets: Zeroizing::new(vec![7; 32]),
                    last_seq: 0,
                })
                .unwrap();
        }
        let window = Window::new(app, session);
        window.window.present();
        let (url, invite, out, app) = (url.clone(), invite.clone(), out.clone(), app.clone());
        let step = Rc::new(std::cell::Cell::new(0));
        glib::timeout_add_local(std::time::Duration::from_millis(1500), move || {
            match step.get() {
                0 => {
                    println!("step 0: open dialog");
                    window.test_action("sync");
                }
                1 => {
                    window
                        .test_sync_dialog()
                        .expect("dialog")
                        .test_activate(Some((&url, "alice")), "Create an Account");
                }
                2 => {
                    let mut all = Vec::new();
                    descendants(window.window.upcast_ref(), &mut all);
                    for w in &all {
                        if let Some(row) = w.downcast_ref::<adw::EntryRow>()
                            && row.title().starts_with("Invite")
                        {
                            row.set_text(&invite);
                        }
                    }
                    let button = all
                        .iter()
                        .filter_map(|w| w.downcast_ref::<gtk::Button>())
                        .find(|b| b.label().as_deref() == Some("_Create Account") && b.is_mapped())
                        .unwrap_or_else(|| {
                            println!("step 2: no Create Account button");
                            std::process::exit(3)
                        })
                        .clone();
                    window.test_snapshot(&out.join("1-filled.png"));
                    println!("step 2: clicking Create Account");
                    button.emit_clicked();
                }
                3..=6 => {}
                7 => {
                    println!(
                        "server responses: {}",
                        std::process::Command::new("curl")
                            .args(["-s", &format!("{url}/metrics")])
                            .output()
                            .map(|o| String::from_utf8_lossy(&o.stdout)
                                .lines()
                                .filter(|l| l.contains("status="))
                                .collect::<Vec<_>>()
                                .join(" "))
                            .unwrap_or_default()
                    );
                }
                _ => {
                    window.test_snapshot(&out.join("2-result.png"));
                    let mut all = Vec::new();
                    descendants(window.window.upcast_ref(), &mut all);
                    for w in &all {
                        if let Some(l) = w.downcast_ref::<gtk::Label>()
                            && l.has_css_class("error")
                            && l.is_visible()
                        {
                            println!("dialog error: {}", l.label());
                        }
                    }
                    println!(
                        "account: {:?}",
                        window
                            .session()
                            .store
                            .sync_account()
                            .unwrap()
                            .map(|a| (a.username, a.account_id))
                    );
                    app.quit();
                    return glib::ControlFlow::Break;
                }
            }
            step.set(step.get() + 1);
            glib::ControlFlow::Continue
        });
    });
    let code = app.run_with_args::<&str>(&[]);
    drop(server);
    code
}
