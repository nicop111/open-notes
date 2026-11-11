//! Times the work that runs when attaching, cropping, exporting and importing, to see what
//! would block the window (no display needed):
//! `cargo run --release -p opennotes-gtk --example heavy_bench`

use std::cell::RefCell;
use std::time::Instant;

use gtk::{gdk_pixbuf, glib};
use opennotes_app::opennotes_core::{NoteDocument, imaging};
use opennotes_app::{AppPaths, KeyStore, Startup};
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

fn time<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let start = Instant::now();
    let result = f();
    println!("{label}: {:?}", start.elapsed());
    result
}

fn photo(width: i32, height: i32) -> Vec<u8> {
    let mut rgb = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        for x in 0..width {
            rgb.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8]);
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

fn main() {
    let dir = std::env::temp_dir().join(format!("opennotes-heavy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let Ok(Startup::Ready(mut session)) =
        opennotes_app::start(&AppPaths::in_dir(&dir), &MemoryKeys::default())
    else {
        panic!("start")
    };
    let note = session
        .store
        .create_note(None, &NoteDocument::from_plain_text("Big"))
        .unwrap();

    let file = vec![7u8; 100 << 20];
    let big = time("attach a 100 MB file (encrypt + write)", || {
        session
            .store
            .add_attachment(
                &note,
                &file,
                "application/octet-stream",
                "big.bin",
                None,
                None,
            )
            .unwrap()
    });
    time("read it back (decrypt)", || {
        session.store.attachment_bytes(&big.id).unwrap().unwrap()
    });

    let jpeg = photo(4000, 3000);
    let image = session
        .store
        .add_attachment(
            &note,
            &jpeg,
            "image/jpeg",
            "photo.jpg",
            Some(4000),
            Some(3000),
        )
        .unwrap();
    let bytes = session.store.attachment_bytes(&image.id).unwrap().unwrap();
    let (pixbuf, _) = time("decode a 12 MP photo", || {
        opennotes_gtk::images::decode_pixbuf(&bytes, None).unwrap()
    });
    let pixbuf = pixbuf.add_alpha(false, 0, 0, 0).unwrap();
    let corners = [[200, 150], [3700, 300], [3800, 2800], [300, 2700]];
    let (pixels, w, h) = time("crop it (perspective warp)", || {
        imaging::warp_rgba(
            &pixbuf.read_pixel_bytes(),
            4000,
            3000,
            pixbuf.rowstride() as usize,
            &corners,
        )
        .unwrap()
    });
    time("encode the crop as JPEG", || {
        let rgb: Vec<u8> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from_owned(rgb),
            gdk_pixbuf::Colorspace::Rgb,
            false,
            8,
            w as i32,
            h as i32,
            w as i32 * 3,
        )
        .save_to_bufferv("jpeg", &[("quality", "90")])
        .unwrap()
    });

    for i in 0..300 {
        session
            .store
            .create_note(
                None,
                &NoteDocument::from_plain_text(&format!("Note {i}\ntext")),
            )
            .unwrap();
    }
    for _ in 0..10 {
        session
            .store
            .add_attachment(
                &note,
                &jpeg,
                "image/jpeg",
                "photo.jpg",
                Some(4000),
                Some(3000),
            )
            .unwrap();
    }
    let backup = dir.join("backup.onbackup");
    time(
        "export a backup (300 notes, 12 photos, the 100 MB file)",
        || session.export_backup(&backup, None).unwrap(),
    );
    let other = dir.join("other");
    let Ok(Startup::Ready(mut fresh)) =
        opennotes_app::start(&AppPaths::in_dir(&other), &MemoryKeys::default())
    else {
        panic!("start")
    };
    time("import it on a new device", || {
        fresh.import_backup(&backup, None).unwrap()
    });
    let _ = std::fs::remove_dir_all(&dir);
}
