//! Full screen image viewer: the photo fitted to the screen on a dark background, with
//! "Crop", "Draw on Image", "Save As…" and close. Escape or a click on the background closes it. With several
//! images (all images of a note) the arrows at the sides, the arrow keys, Page Up/Down and the
//! scroll wheel move between them. Cropping switches to a [`CropView`] of the image with
//! Cancel / Apply; applying replaces the image.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::opennotes_core::imaging::{self, Corners};

use crate::crop::CropView;
use crate::images::decode_pixbuf;

/// Longer side the viewer decodes images at (enough for 4K screens).
const SCREEN_SIDE: i32 = 3840;

/// One image of the viewer, loaded when it is shown.
pub struct ViewerImage {
    /// The bytes and file name of the image as it is now (at full size).
    pub load: Box<dyn Fn() -> Option<(Vec<u8>, String)>>,
    /// Crops the image to the corners (replacing it); `None` when it can't be cropped (the
    /// note is read-only). Returns whether it worked (`load` then gives the new image).
    /// The work runs in the background; `finished` says whether the image was replaced.
    pub crop: Option<Box<dyn Fn(Corners, Box<dyn FnOnce(bool)>)>>,
    /// Opens the sketch pad over the image on top of the viewer window (decision 0016); the
    /// callback runs once the drawing replaced the image (`load` then gives the new image).
    /// `None` when the note is read-only.
    pub draw: Option<Box<dyn Fn(&gtk::Window, Box<dyn Fn()>)>>,
}

fn texture(bytes: &[u8]) -> Option<gdk::Texture> {
    let (pixbuf, _) = decode_pixbuf(bytes, Some(SCREEN_SIDE))?;
    Some(gdk::Texture::for_pixbuf(&pixbuf))
}

struct Viewer {
    window: gtk::Window,
    stack: gtk::Stack,
    picture: gtk::Picture,
    crop: gtk::Button,
    draw: gtk::Button,
    previous: gtk::Button,
    next: gtk::Button,
    position: gtk::Label,
    images: Vec<ViewerImage>,
    index: Cell<usize>,
    /// Bytes, texture and file name of the image on screen.
    shown: RefCell<Option<(Vec<u8>, gdk::Texture, String)>>,
}

/// Opens the viewer on `images[index]`, in crop mode if `start_cropping`.
pub fn show(
    parent: &impl IsA<gtk::Window>,
    images: Vec<ViewerImage>,
    index: usize,
    start_cropping: bool,
) -> Option<gtk::Window> {
    if index >= images.len() {
        return None;
    }
    let window = gtk::Window::builder()
        .transient_for(parent)
        .modal(true)
        .css_classes(["image-viewer"])
        .build();
    let picture = gtk::Picture::builder()
        .can_shrink(true)
        .content_fit(gtk::ContentFit::ScaleDown)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(72)
        .margin_end(72)
        .build();
    let overlay = gtk::Overlay::builder().child(&picture).build();
    let stack = gtk::Stack::new();
    stack.add_named(&overlay, Some("view"));
    window.set_child(Some(&stack));

    let osd = |icon: &str, tooltip: &str| {
        gtk::Button::builder()
            .icon_name(icon)
            .tooltip_text(tooltip)
            .css_classes(["osd", "circular"])
            .build()
    };
    let buttons = gtk::Box::builder()
        .spacing(8)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(16)
        .margin_end(16)
        .build();
    let crop = osd("crop-symbolic", "Crop");
    let draw = osd("draw-symbolic", "Draw on Image");
    let save = osd("document-save-symbolic", "Save As…");
    let close = osd("window-close-symbolic", "Close (Esc)");
    buttons.append(&crop);
    buttons.append(&draw);
    buttons.append(&save);
    buttons.append(&close);
    overlay.add_overlay(&buttons);
    let previous = osd("go-previous-symbolic", "Previous Image (←)");
    let next = osd("go-next-symbolic", "Next Image (→)");
    for (button, align) in [(&previous, gtk::Align::Start), (&next, gtk::Align::End)] {
        button.set_halign(align);
        button.set_valign(gtk::Align::Center);
        button.set_margin_start(16);
        button.set_margin_end(16);
        overlay.add_overlay(button);
    }
    let position = gtk::Label::builder()
        .halign(gtk::Align::Center)
        .valign(gtk::Align::End)
        .margin_bottom(16)
        .css_classes(["osd", "viewer-position"])
        .build();
    overlay.add_overlay(&position);

    let viewer = Rc::new(Viewer {
        window: window.clone(),
        stack: stack.clone(),
        picture: picture.clone(),
        crop: crop.clone(),
        draw: draw.clone(),
        previous: previous.clone(),
        next: next.clone(),
        position,
        images,
        index: Cell::new(index),
        shown: RefCell::new(None),
    });
    if !viewer.show_image(index) {
        return None;
    }

    close.connect_clicked(glib::clone!(
        #[weak]
        window,
        move |_| window.close()
    ));
    let v = Rc::downgrade(&viewer);
    save.connect_clicked(move |_| {
        if let Some(v) = v.upgrade() {
            v.save();
        }
    });
    let v = Rc::downgrade(&viewer);
    crop.connect_clicked(move |_| {
        if let Some(v) = v.upgrade() {
            v.open_crop();
        }
    });
    let v = Rc::downgrade(&viewer);
    draw.connect_clicked(move |_| {
        if let Some(v) = v.upgrade() {
            v.open_drawing();
        }
    });
    for (button, step) in [(&previous, -1), (&next, 1)] {
        let v = Rc::downgrade(&viewer);
        button.connect_clicked(move |_| {
            if let Some(v) = v.upgrade() {
                v.step(step);
            }
        });
    }

    // Escape leaves crop mode, then closes; arrows and Page Up/Down move between images.
    let keys = gtk::EventControllerKey::new();
    let v = Rc::downgrade(&viewer);
    keys.connect_key_pressed(move |_, key, _, _| {
        let Some(v) = v.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let cropping = v.stack.visible_child_name().as_deref() == Some("crop");
        match key {
            gdk::Key::Escape if cropping => v.stack.set_visible_child_name("view"),
            gdk::Key::Escape => v.window.close(),
            gdk::Key::Left | gdk::Key::Up | gdk::Key::Page_Up if !cropping => v.step(-1),
            gdk::Key::Right | gdk::Key::Down | gdk::Key::Page_Down if !cropping => v.step(1),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    // The scroll wheel (or a two-finger swipe) moves one image per step.
    let scroll = gtk::EventControllerScroll::new(
        gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE,
    );
    let v = Rc::downgrade(&viewer);
    scroll.connect_scroll(move |_, dx, dy| {
        let Some(v) = v.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let delta = if dx.abs() > dy.abs() { dx } else { dy };
        if delta != 0.0 {
            v.step(if delta > 0.0 { 1 } else { -1 });
        }
        glib::Propagation::Stop
    });
    overlay.add_controller(scroll);
    // A click outside the photo closes the viewer.
    let click = gtk::GestureClick::new();
    let v = Rc::downgrade(&viewer);
    click.connect_released(move |_, _, x, y| {
        if let Some(v) = v.upgrade()
            && !v.on_image(x, y)
        {
            v.window.close();
        }
    });
    overlay.add_controller(click);

    if start_cropping {
        let v = Rc::downgrade(&viewer);
        glib::idle_add_local_once(move || {
            if let Some(v) = v.upgrade() {
                v.open_crop();
            }
        });
    }
    // The handlers hold the viewer weakly; the window keeps it alive until it goes.
    let keep = RefCell::new(Some(viewer));
    window.connect_destroy(move |_| drop(keep.take()));
    window.fullscreen();
    window.present();
    Some(window)
}

impl Viewer {
    /// Shows image `index`; false if it could not be loaded.
    fn show_image(&self, index: usize) -> bool {
        let Some(image) = self.images.get(index) else {
            return false;
        };
        let Some((bytes, name)) = (image.load)() else {
            return false;
        };
        let Some(texture) = texture(&bytes) else {
            return false;
        };
        self.index.set(index);
        self.picture.set_paintable(Some(&texture));
        self.window.set_title(Some(&name));
        *self.shown.borrow_mut() = Some((bytes, texture, name));
        let count = self.images.len();
        self.crop.set_visible(image.crop.is_some());
        self.draw.set_visible(image.draw.is_some());
        self.previous.set_visible(count > 1);
        self.next.set_visible(count > 1);
        self.previous.set_sensitive(index > 0);
        self.next.set_sensitive(index + 1 < count);
        self.position.set_visible(count > 1);
        self.position.set_label(&format!("{} / {count}", index + 1));
        true
    }

    /// Moves `step` images on (images that fail to load are skipped).
    fn step(&self, step: isize) {
        let mut index = self.index.get() as isize;
        loop {
            index += step;
            if index < 0 || index as usize >= self.images.len() {
                return;
            }
            if self.show_image(index as usize) {
                return;
            }
        }
    }

    /// Whether (`x`, `y`) in the window lies on the photo (drawn centered inside the picture).
    fn on_image(&self, x: f64, y: f64) -> bool {
        let (Some(bounds), Some(texture)) = (
            self.picture.compute_bounds(&self.window),
            self.shown.borrow().as_ref().map(|s| s.1.clone()),
        ) else {
            return false;
        };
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
        x >= left && x <= left + w && y >= top && y <= top + h
    }

    fn save(&self) {
        let Some((bytes, _, name)) = self.shown.borrow().clone() else {
            return;
        };
        let dialog = gtk::FileDialog::builder()
            .title("Save Image")
            .initial_name(&name)
            .modal(true)
            .build();
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let Some(path) = result.ok().and_then(|f| f.path()) {
                let _ = std::fs::write(path, &bytes);
            }
        });
    }

    /// "Draw on Image": the sketch pad over the image; the result replaces it on screen.
    fn open_drawing(self: &Rc<Self>) {
        let index = self.index.get();
        let Some(draw) = &self.images[index].draw else {
            return;
        };
        let v = Rc::downgrade(self);
        draw(
            &self.window,
            Box::new(move || {
                if let Some(v) = v.upgrade() {
                    v.show_image(index);
                }
            }),
        );
    }

    /// The crop mode: the image with handles and a bar with the mode, Cancel and Apply.
    /// Applying shows the result in the viewer.
    fn open_crop(self: &Rc<Self>) {
        if self.images[self.index.get()].crop.is_none() {
            return;
        }
        let Some(bytes) = self.shown.borrow().as_ref().map(|s| s.0.clone()) else {
            return;
        };
        let Some((pixbuf, natural)) = decode_pixbuf(&bytes, Some(SCREEN_SIDE)) else {
            return;
        };
        let view = CropView::new(&gdk::Texture::for_pixbuf(&pixbuf), natural, None);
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
        let done = gtk::Button::builder()
            .label("Apply")
            .css_classes(["suggested-action", "pill"])
            .build();
        bar.set_end_widget(Some(&done));
        page.append(&bar);

        let v = view.clone();
        rectangle.connect_toggled(move |b| v.set_rectangle(b.is_active()));
        let v = view.clone();
        reset.connect_clicked(move |_| v.reset());
        let s = self.stack.clone();
        cancel.connect_clicked(move |_| s.set_visible_child_name("view"));
        let this = Rc::downgrade(self);
        done.connect_clicked(move |_| {
            let (Some(this), Some(corners)) = (this.upgrade(), view.corners()) else {
                return;
            };
            // The whole image is no crop.
            if corners == imaging::full_corners(natural.0 as u32, natural.1 as u32) {
                return this.stack.set_visible_child_name("view");
            }
            let index = this.index.get();
            let Some(crop) = this.images[index].crop.as_ref() else {
                return this.stack.set_visible_child_name("view");
            };
            // The crop page stays (not clickable) until the new image is stored.
            this.window.set_cursor_from_name(Some("progress"));
            this.stack.set_sensitive(false);
            let viewer = Rc::downgrade(&this);
            crop(
                corners,
                Box::new(move |cropped| {
                    let Some(this) = viewer.upgrade() else { return };
                    this.window.set_cursor_from_name(None);
                    this.stack.set_sensitive(true);
                    if cropped {
                        this.show_image(index);
                    }
                    this.stack.set_visible_child_name("view");
                }),
            );
        });

        if let Some(old) = self.stack.child_by_name("crop") {
            self.stack.remove(&old);
        }
        self.stack.add_named(&page, Some("crop"));
        self.stack.set_visible_child_name("crop");
    }
}
