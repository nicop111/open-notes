//! Drives the work that runs on background threads through the real window and checks the
//! results: attaching files, pinning file clips, cropping, exporting and importing backups
//! (with a wrong password first). Also checks that the window keeps drawing meanwhile.
//!
//! ```bash
//! cargo build --release -p opennotes-gtk --example background_check
//! dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1400x900 -- \
//!     target/release/examples/background_check
//! ```

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk_pixbuf, gio, glib};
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

/// Runs the main loop until `done()` holds; returns how long it took and the longest gap
/// between two loop iterations (a frozen window shows as a long gap).
fn wait(done: impl Fn() -> bool) -> (Duration, Duration) {
    let context = glib::MainContext::default();
    let start = Instant::now();
    let mut last = Instant::now();
    let mut longest = Duration::ZERO;
    // A timer keeps the loop waking up, as frame updates would.
    let tick = glib::timeout_add_local(Duration::from_millis(10), || glib::ControlFlow::Continue);
    while !done() {
        context.iteration(true);
        longest = longest.max(last.elapsed());
        last = Instant::now();
        assert!(start.elapsed() < Duration::from_secs(120), "timed out");
    }
    tick.remove();
    (start.elapsed(), longest)
}

fn photo_jpeg(width: i32, height: i32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128]);
        }
    }
    gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(rgb),
        gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        width,
        height,
        width * 3,
    )
    .save_to_bufferv("jpeg", &[("quality", "90")])
    .unwrap()
}

fn main() -> glib::ExitCode {
    let app = adw::Application::new(
        Some("com.example.OpenNotes.BackgroundCheck"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(|app| {
        opennotes_gtk::install_resources();
        let data = std::env::temp_dir().join(format!("opennotes-bg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let Ok(Startup::Ready(session)) =
            opennotes_app::start(&AppPaths::in_dir(&data), &MemoryKeys::default())
        else {
            panic!("start")
        };
        let files = data.join("files");
        std::fs::create_dir_all(&files).unwrap();
        let big = files.join("big.bin");
        std::fs::write(&big, vec![42u8; 90 << 20]).unwrap();
        let photo = files.join("photo.jpg");
        std::fs::write(&photo, photo_jpeg(4000, 3000)).unwrap();

        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();
        wait(|| true);

        window.test_new_note();
        window.test_attach_paths(&[big.clone(), photo.clone()]);
        let (took, gap) = wait(|| !window.test_busy());
        println!("attach 90 MB + a 12 MP photo: {took:?}, longest pause of the window {gap:?}");
        assert_eq!(window.test_attachment_names(), ["big.bin", "photo.jpg"]);

        let result = Rc::new(RefCell::new(None));
        let r = result.clone();
        window.test_crop_last_image_in_background(
            [[200, 150], [3700, 300], [3800, 2800], [300, 2700]],
            move |outcome| *r.borrow_mut() = Some(outcome),
        );
        let (took, gap) = wait(|| result.borrow().is_some());
        println!("crop the photo: {took:?}, longest pause {gap:?}");
        assert!(
            result.borrow().as_ref().unwrap().is_ok(),
            "{:?}",
            result.borrow()
        );
        assert_eq!(
            window.test_attachment_names(),
            ["big.bin", "photo-cropped.jpg"]
        );

        window.test_add_file_clips(vec![big.clone()]);
        let (took, gap) = wait(|| !window.test_busy());
        println!("pin a 90 MB file clip: {took:?}, longest pause {gap:?}");
        assert_eq!(window.test_clip_names(), ["big.bin"]);

        let backup = files.join("backup.onbackup");
        window.test_export_backup(backup.clone(), Some("pw"));
        let (took, gap) = wait(|| !window.test_busy());
        println!("export an encrypted backup: {took:?}, longest pause {gap:?}");
        assert!(backup.exists());

        // Import into the same data: a wrong password asks again, the right one imports.
        window.test_import_backup(backup.clone(), Some("wrong"));
        wait(|| !window.test_busy());
        assert_eq!(
            window.test_dialog_title().as_deref(),
            Some("Encrypted Backup")
        );
        let before = window.test_note_count();
        let imported = Cell::new(false);
        window.test_import_backup(backup.clone(), Some("pw"));
        let (took, gap) = wait(|| {
            if !window.test_busy() {
                imported.set(true);
            }
            imported.get()
        });
        println!("import it: {took:?}, longest pause {gap:?}");
        assert_eq!(
            window.test_note_count(),
            before,
            "same notes, updated in place"
        );

        println!("background check passed");
        window.window.close();
        let _ = std::fs::remove_dir_all(&data);
    });
    app.run_with_args::<&str>(&[])
}
