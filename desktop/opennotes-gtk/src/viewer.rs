//! Full screen image viewer: the photo fitted to the screen on a dark background, with
//! "Save As…" and close. Escape or a click on the background closes it.

use adw::prelude::*;
use gtk::{gdk, gio, glib};

pub fn show(
    parent: &impl IsA<gtk::Window>,
    bytes: Vec<u8>,
    file_name: &str,
) -> Option<gtk::Window> {
    let texture = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)).ok()?;
    let window = gtk::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(file_name)
        .css_classes(["image-viewer"])
        .build();

    let picture = gtk::Picture::builder()
        .paintable(&texture)
        .can_shrink(true)
        .content_fit(gtk::ContentFit::ScaleDown)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    let overlay = gtk::Overlay::builder().child(&picture).build();

    let buttons = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(16)
        .margin_end(16)
        .build();
    let save = gtk::Button::builder()
        .icon_name("document-save-symbolic")
        .tooltip_text("Save As…")
        .css_classes(["osd", "circular"])
        .build();
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text("Close (Esc)")
        .css_classes(["osd", "circular"])
        .build();
    buttons.append(&save);
    buttons.append(&close);
    overlay.add_overlay(&buttons);
    window.set_child(Some(&overlay));

    close.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    let name = file_name.to_owned();
    save.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| {
            let dialog = gtk::FileDialog::builder()
                .title("Save Image")
                .initial_name(&name)
                .modal(true)
                .build();
            let bytes = bytes.clone();
            dialog.save(Some(&window), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|f| f.path()) {
                    let _ = std::fs::write(path, &bytes);
                }
            });
        }
    ));

    // Escape closes; so does a click outside the photo.
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if key == gdk::Key::Escape {
                window.close();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    ));
    window.add_controller(keys);
    let click = gtk::GestureClick::new();
    click.connect_released(glib::clone!(
        #[weak]
        window,
        #[weak]
        picture,
        move |_, _, x, y| {
            let Some(bounds) = picture.compute_bounds(&window) else {
                return;
            };
            // The texture is drawn centered with its aspect ratio inside the picture's bounds.
            let (bw, bh) = (bounds.width() as f64, bounds.height() as f64);
            let scale = (bw / texture.width() as f64)
                .min(bh / texture.height() as f64)
                .min(1.0);
            let (w, h) = (
                texture.width() as f64 * scale,
                texture.height() as f64 * scale,
            );
            let left = bounds.x() as f64 + (bw - w) / 2.0;
            let top = bounds.y() as f64 + (bh - h) / 2.0;
            if x < left || x > left + w || y < top || y > top + h {
                window.close();
            }
        }
    ));
    overlay.add_controller(click);

    window.fullscreen();
    window.present();
    Some(window)
}
