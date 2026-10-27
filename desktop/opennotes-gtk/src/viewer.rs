//! Full screen image viewer: the photo fitted to the screen on a dark background, with
//! "Crop", "Save As…" and close. Escape or a click on the background closes it. Cropping
//! switches to a [`CropView`] of the original with Cancel / Remove Crop / Apply.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::opennotes_core::imaging::Corners;

use crate::crop::CropView;
use crate::images::decode_pixbuf;

/// Longer side the viewer decodes images at (enough for 4K screens).
const SCREEN_SIDE: i32 = 3840;

/// What the viewer needs to crop an image of a note.
pub struct Cropping {
    /// The bytes of the original (the image before any crop).
    pub original: Box<dyn Fn() -> Option<Vec<u8>>>,
    /// The current crop, if the image is a cropped copy.
    pub corners: Option<Corners>,
    /// Applies new corners (`None`: removes the crop); returns the bytes now shown.
    pub apply: Box<dyn Fn(Option<Corners>) -> Option<Vec<u8>>>,
    /// Open in crop mode right away.
    pub start: bool,
}

fn texture(bytes: &[u8]) -> Option<gdk::Texture> {
    let (pixbuf, _) = decode_pixbuf(bytes, Some(SCREEN_SIDE))?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

pub fn show(
    parent: &impl IsA<gtk::Window>,
    bytes: Vec<u8>,
    file_name: &str,
    cropping: Option<Cropping>,
) -> Option<gtk::Window> {
    let texture = texture(&bytes)?;
    let window = gtk::Window::builder()
        .transient_for(parent)
        .modal(true)
        .title(file_name)
        .css_classes(["image-viewer"])
        .build();
    // The shown image changes when a crop is applied.
    let shown = Rc::new(RefCell::new((bytes, texture.clone())));
    let cropping = cropping.map(|c| Rc::new(RefCell::new(c)));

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
    let stack = gtk::Stack::new();
    stack.add_named(&overlay, Some("view"));

    let buttons = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(16)
        .margin_end(16)
        .build();
    let osd = |icon: &str, tooltip: &str| {
        gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .css_classes(["osd", "circular"])
            .build()
    };
    let crop = osd("crop-symbolic", "Crop");
    let save = osd("document-save-symbolic", "Save As…");
    let close = osd("window-close-symbolic", "Close (Esc)");
    if cropping.is_some() {
        buttons.append(&crop);
    }
    buttons.append(&save);
    buttons.append(&close);
    overlay.add_overlay(&buttons);
    window.set_child(Some(&stack));

    close.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    let name = file_name.to_owned();
    let shown_for_save = shown.clone();
    save.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| {
            let dialog = gtk::FileDialog::builder()
                .title("Save Image")
                .initial_name(&name)
                .modal(true)
                .build();
            let bytes = shown_for_save.borrow().0.clone();
            dialog.save(Some(&window), gio::Cancellable::NONE, move |result| {
                if let Some(path) = result.ok().and_then(|f| f.path()) {
                    let _ = std::fs::write(path, &bytes);
                }
            });
        }
    ));

    if let Some(cropping) = &cropping {
        let open_crop = {
            let (cropping, stack, picture, shown) =
                (cropping.clone(), stack.clone(), picture.clone(), shown.clone());
            let window = window.downgrade();
            Rc::new(move || {
                let Some(window) = window.upgrade() else { return };
                let page = crop_page(&window, &cropping, &stack, &picture, &shown);
                if let Some(page) = page {
                    if let Some(old) = stack.child_by_name("crop") {
                        stack.remove(&old);
                    }
                    stack.add_named(&page, Some("crop"));
                    stack.set_visible_child_name("crop");
                }
            })
        };
        let open = open_crop.clone();
        crop.connect_clicked(move |_| open());
        if cropping.borrow().start {
            glib::idle_add_local_once(move || open_crop());
        }
    }

    // Escape leaves crop mode, then closes; so does a click outside the photo.
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed(glib::clone!(
        #[weak]
        window,
        #[weak]
        stack,
        #[upgrade_or]
        glib::Propagation::Proceed,
        move |_, key, _, _| {
            if key == gdk::Key::Escape {
                if stack.visible_child_name().as_deref() == Some("crop") {
                    stack.set_visible_child_name("view");
                } else {
                    window.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    ));
    window.add_controller(keys);
    let click = gtk::GestureClick::new();
    let shown_for_click = shown.clone();
    click.connect_released(glib::clone!(
        #[weak]
        window,
        #[weak]
        picture,
        move |_, _, x, y| {
            let Some(bounds) = picture.compute_bounds(&window) else {
                return;
            };
            let texture = shown_for_click.borrow().1.clone();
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

/// The crop mode: the original with handles and a bar with the mode, Cancel, Remove Crop and
/// Apply. Applying shows the result in the viewer.
fn crop_page(
    window: &gtk::Window,
    cropping: &Rc<RefCell<Cropping>>,
    stack: &gtk::Stack,
    picture: &gtk::Picture,
    shown: &Rc<RefCell<(Vec<u8>, gdk::Texture)>>,
) -> Option<gtk::Widget> {
    let original = (cropping.borrow().original)()?;
    let (pixbuf, natural) = decode_pixbuf(&original, Some(SCREEN_SIDE))?;
    let view = CropView::new(
        &gdk::Texture::for_pixbuf(&pixbuf),
        natural,
        cropping.borrow().corners,
    );
    let page = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    view.widget.set_vexpand(true);
    page.append(&view.widget);

    let bar = gtk::CenterBox::builder()
        .margin_top(8)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();
    let cancel = gtk::Button::builder()
        .label("Cancel")
        .css_classes(["osd", "pill"])
        .build();
    bar.set_start_widget(Some(&cancel));
    let modes = gtk::Box::builder().css_classes(["linked"]).build();
    let rectangle = gtk::ToggleButton::builder()
        .label("Rectangle")
        .css_classes(["osd"])
        .active(view.is_rectangle())
        .build();
    let perspective = gtk::ToggleButton::builder()
        .label("Perspective")
        .css_classes(["osd"])
        .group(&rectangle)
        .active(!view.is_rectangle())
        .tooltip_text("Drag the four corners onto those of a page")
        .build();
    let reset = gtk::Button::builder()
        .label("Whole Image")
        .css_classes(["osd"])
        .margin_start(12)
        .build();
    modes.append(&rectangle);
    modes.append(&perspective);
    let middle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    middle.append(&modes);
    middle.append(&reset);
    bar.set_center_widget(Some(&middle));
    let actions = gtk::Box::builder().spacing(8).build();
    if cropping.borrow().corners.is_some() {
        let remove = gtk::Button::builder()
            .label("Remove Crop")
            .css_classes(["osd", "pill"])
            .build();
        let (cropping, stack, picture, shown) =
            (cropping.clone(), stack.clone(), picture.clone(), shown.clone());
        remove.connect_clicked(move |_| {
            apply(&cropping, None, &stack, &picture, &shown);
        });
        actions.append(&remove);
    }
    let done = gtk::Button::builder()
        .label("Apply")
        .css_classes(["suggested-action", "pill"])
        .build();
    actions.append(&done);
    bar.set_end_widget(Some(&actions));
    page.append(&bar);

    let v = view.clone();
    rectangle.connect_toggled(move |b| v.set_rectangle(b.is_active()));
    let v = view.clone();
    reset.connect_clicked(move |_| v.reset());
    let s = stack.clone();
    cancel.connect_clicked(move |_| s.set_visible_child_name("view"));
    let (cropping, stack, picture, shown) =
        (cropping.clone(), stack.clone(), picture.clone(), shown.clone());
    let window = window.downgrade();
    done.connect_clicked(move |_| {
        let Some(corners) = view.corners() else {
            return;
        };
        // The whole image is no crop.
        let whole = opennotes_app::opennotes_core::imaging::full_corners(
            natural.0 as u32,
            natural.1 as u32,
        );
        let corners = (corners != whole).then_some(corners);
        if let Some(window) = window.upgrade() {
            window.set_cursor_from_name(Some("wait"));
        }
        apply(&cropping, corners, &stack, &picture, &shown);
        if let Some(window) = window.upgrade() {
            window.set_cursor_from_name(None);
        }
    });
    Some(page.upcast())
}

fn apply(
    cropping: &Rc<RefCell<Cropping>>,
    corners: Option<Corners>,
    stack: &gtk::Stack,
    picture: &gtk::Picture,
    shown: &Rc<RefCell<(Vec<u8>, gdk::Texture)>>,
) {
    let result = (cropping.borrow().apply)(corners);
    if let Some(bytes) = result
        && let Some(texture) = texture(&bytes)
    {
        picture.set_paintable(Some(&texture));
        *shown.borrow_mut() = (bytes, texture);
        cropping.borrow_mut().corners = corners;
    }
    stack.set_visible_child_name("view");
}
