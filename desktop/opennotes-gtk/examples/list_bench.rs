//! Times the notes list with many notes in the real window (headless compositor):
//!
//! ```bash
//! cargo build --release -p opennotes-gtk --example list_bench
//! dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1600x1000 -- \
//!     target/release/examples/list_bench [notes] [folders]
//! ```
//!
//! Prints the time of a list rebuild (refresh, as after a sync), of an autosave in an open note
//! (save + rebuild) and of the frame that lays the list out afterwards.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::NoteDocument;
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

/// Runs the main loop until nothing is pending (layout and drawing of the last change).
fn settle() -> Duration {
    let start = Instant::now();
    let context = glib::MainContext::default();
    let quiet = Instant::now() + Duration::from_millis(60);
    while Instant::now() < quiet || context.pending() {
        context.iteration(false);
    }
    start.elapsed().saturating_sub(Duration::from_millis(60))
}

fn median(mut v: Vec<Duration>) -> Duration {
    v.sort();
    v[v.len() / 2]
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let notes: usize = args.get(1).and_then(|a| a.parse().ok()).unwrap_or(3000);
    let folders: usize = args.get(2).and_then(|a| a.parse().ok()).unwrap_or(30);
    let app = adw::Application::new(
        Some("com.example.OpenNotes.ListBench"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let data = std::env::temp_dir().join(format!("opennotes-bench-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let Ok(Startup::Ready(mut session)) =
            opennotes_app::start(&AppPaths::in_dir(&data), &MemoryKeys::default())
        else {
            panic!("start")
        };
        let seeding = Instant::now();
        let mut ids = Vec::new();
        for f in 0..folders {
            let parent = (f % 3 != 0).then(|| ids.last().cloned()).flatten();
            let folder = session
                .store
                .create_folder(&format!("Folder {f}"), parent.as_deref())
                .unwrap();
            ids.push(folder.id);
        }
        for n in 0..notes {
            let text = format!(
                "Note {n}\nSome text about milk and project {n}, with a few words.\nAnother line {n}"
            );
            let folder = (n % (folders + 1) < folders).then(|| ids[n % (folders + 1)].as_str());
            session
                .store
                .create_note(folder, &NoteDocument::from_plain_text(&text))
                .unwrap();
        }
        println!("seeded {notes} notes in {folders} folders in {:?}", seeding.elapsed());

        let start = Instant::now();
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();
        let first = settle();
        println!("window with the list: {:?} (+ first frame {:?})", start.elapsed() - first, first);

        let run = |label: &str, f: &dyn Fn(&Rc<Window>)| {
            let mut work = Vec::new();
            let mut frame = Vec::new();
            for _ in 0..5 {
                let t = Instant::now();
                f(&window);
                work.push(t.elapsed());
                frame.push(settle());
            }
            println!("{label}: {:?} (+ frame {:?}), median of 5", median(work), median(frame));
        };
        run("list rebuild", &|w| w.test_refresh_list());
        window.test_open_note("Note 1");
        settle();
        run("autosave in an open note", &|w| w.test_type_and_save(" x"));
        run("search \"milk\"", &|w| {
            w.test_search("");
            w.test_search("milk");
        });
        window.window.close();
        let _ = std::fs::remove_dir_all(&data);
    });
    app.run_with_args::<&str>(&[])
}
