//! The update icon in the real window (decision 0023): run a build that pretends to be old, so
//! GitHub's latest release counts as newer:
//! `OPENNOTES_VERSION=v20260101-0000000 cargo run -p opennotes-gtk --example update_tour -- <dir>`
//! (in a headless compositor, see README). Asks the real GitHub API; temporary data, in-memory key.

use std::cell::RefCell;
use std::path::PathBuf;

use adw::prelude::*;
use gtk::{gio, glib};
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

fn main() -> glib::ExitCode {
    let out = PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "update-tour".into()));
    std::fs::create_dir_all(&out).unwrap();
    println!("running {}", opennotes_version::VERSION);
    let app = adw::Application::new(
        Some("com.example.OpenNotes.UpdateTour"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let data = std::env::temp_dir().join(format!("opennotes-update-tour-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let Ok(Startup::Ready(session)) =
            opennotes_app::start(&AppPaths::in_dir(&data), &MemoryKeys::default())
        else {
            panic!("start")
        };
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();
        let out = out.clone();
        let app = app.clone();
        // The check runs at start; give GitHub a few seconds.
        glib::timeout_add_seconds_local_once(8, move || {
            window.test_snapshot(&out.join("01-icon.png"));
            println!("known update: {:?}", window.known_update());
            window.test_show_update_popover();
            glib::timeout_add_seconds_local_once(1, move || {
                window.test_snapshot(&out.join("02-popover.png"));
                window.test_action("settings");
                glib::timeout_add_seconds_local_once(1, move || {
                    if let Some(dialog) = window.window.visible_dialog() {
                        let page = dialog.downcast_ref::<adw::PreferencesDialog>().and_then(|d| d.visible_page());
                        if let Some(scroller) = page.and_then(|p| p.first_child()).and_downcast::<gtk::ScrolledWindow>() {
                            let adj = scroller.vadjustment();
                            adj.set_value(adj.upper());
                        }
                    }
                    glib::timeout_add_seconds_local_once(1, move || {
                        window.test_snapshot(&out.join("03-settings.png"));
                        app.quit();
                    });
                });
            });
        });
    });
    app.run_with_args::<&str>(&[])
}
