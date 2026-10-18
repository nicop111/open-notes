//! Inline formulas (`math` spans): the widget that shows one in the text and the dialog to
//! write or change one. The core (`opennotes-math`, RaTeX) renders them to PNG; the widget draws
//! the image in its current CSS color, so formulas follow light/dark mode like the text.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene, pango};

/// Formulas are drawn a bit larger than the text around them, like KaTeX does (1.21 em).
pub const MATH_SCALE: f32 = 1.2;

/// A rendered formula in logical pixels.
#[derive(Clone)]
struct Rendered {
    texture: gdk::Texture,
    width: f32,
    height: f32,
    baseline: f32,
}

type ActivateHandler = Box<dyn Fn(&FormulaView)>;

/// Rendering is cheap, but a note is re-laid out often: keep the results.
type CacheKey = (String, u32, i32, u32);

thread_local! {
    static CACHE: RefCell<HashMap<CacheKey, Option<Rendered>>> = RefCell::new(HashMap::new());
}

fn argb(color: &gdk::RGBA) -> u32 {
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    byte(color.alpha()) << 24
        | byte(color.red()) << 16
        | byte(color.green()) << 8
        | byte(color.blue())
}

/// `None` if the source is not valid LaTeX.
fn render(source: &str, font_px: f32, scale: i32, color: &gdk::RGBA) -> Option<Rendered> {
    let key = (
        source.to_owned(),
        (font_px * 100.0) as u32,
        scale,
        argb(color),
    );
    CACHE.with_borrow_mut(|cache| {
        if cache.len() > 500 {
            cache.clear();
        }
        cache
            .entry(key)
            .or_insert_with(|| {
                let scale_f = scale.max(1) as f32;
                let f = opennotes_math::render(source, font_px * scale_f, argb(color)).ok()?;
                let texture = gdk::Texture::from_bytes(&glib::Bytes::from_owned(f.png)).ok()?;
                Some(Rendered {
                    texture,
                    width: f.width as f32 / scale_f,
                    height: f.height as f32 / scale_f,
                    baseline: f.baseline as f32 / scale_f,
                })
            })
            .clone()
    })
}

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct FormulaView {
        pub source: RefCell<String>,
        pub font_px: Cell<f32>,
        pub on_activate: RefCell<Option<ActivateHandler>>,
        pub dark_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FormulaView {
        const NAME: &'static str = "OpenNotesFormulaView";
        type Type = super::FormulaView;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_css_name("formula");
        }
    }

    impl ObjectImpl for FormulaView {
        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            let click = gtk::GestureClick::new();
            click.set_button(gdk::BUTTON_PRIMARY);
            let this = obj.downgrade();
            click.connect_released(move |gesture, _, _, _| {
                if let Some(view) = this.upgrade()
                    && let Some(f) = view.imp().on_activate.borrow().as_ref()
                {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    f(&view);
                }
            });
            obj.add_controller(click);
            obj.connect_scale_factor_notify(|w| w.queue_resize());
            // The text color changes with the color scheme.
            let this = obj.downgrade();
            let handler = adw::StyleManager::default().connect_dark_notify(move |_| {
                if let Some(view) = this.upgrade() {
                    view.queue_draw();
                }
            });
            *self.dark_handler.borrow_mut() = Some(handler);
        }

        fn dispose(&self) {
            if let Some(handler) = self.dark_handler.take() {
                adw::StyleManager::default().disconnect(handler);
            }
        }
    }

    impl WidgetImpl for FormulaView {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            let (width, height, baseline) = self.obj().extent();
            match orientation {
                gtk::Orientation::Horizontal => {
                    let w = width.ceil() as i32;
                    (w, w, -1, -1)
                }
                _ => {
                    let h = height.ceil() as i32;
                    let b = baseline.round() as i32;
                    (h, h, b, b)
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let color = obj.color();
            match obj.rendered(&color) {
                Some(r) => snapshot.append_texture(
                    &r.texture,
                    &graphene::Rect::new(0.0, 0.0, r.width, r.height),
                ),
                // Invalid LaTeX: show the source, dimmed.
                None => snapshot.append_layout(
                    &obj.fallback_layout(),
                    &gdk::RGBA::new(color.red(), color.green(), color.blue(), 0.6),
                ),
            }
        }
    }
}

glib::wrapper! {
    /// One formula inside the note text; aligned on the text baseline.
    pub struct FormulaView(ObjectSubclass<imp::FormulaView>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FormulaView {
    pub fn new(source: &str, font_px: f32) -> FormulaView {
        let view: FormulaView = glib::Object::new();
        view.imp().font_px.set(font_px);
        view.set_source(source);
        view.set_cursor_from_name(Some("pointer"));
        view
    }

    pub fn source(&self) -> String {
        self.imp().source.borrow().clone()
    }

    pub fn set_source(&self, source: &str) {
        *self.imp().source.borrow_mut() = source.to_owned();
        self.set_tooltip_text(Some(&format!("{source}\nClick to edit")));
        self.update_property(&[gtk::accessible::Property::Label(&format!(
            "Formula {source}"
        ))]);
        self.queue_resize();
    }

    /// Pixels per em of the text around the formula (before [`MATH_SCALE`]).
    pub fn set_font_px(&self, font_px: f32) {
        if (self.imp().font_px.get() - font_px).abs() > 0.01 {
            self.imp().font_px.set(font_px);
            self.queue_resize();
        }
    }

    /// How far the formula reaches below the baseline, in logical pixels.
    pub fn descent(&self) -> i32 {
        let (_, height, baseline) = self.extent();
        (height - baseline).round().max(0.0) as i32
    }

    /// Called when the formula is clicked.
    pub fn connect_activate(&self, f: impl Fn(&FormulaView) + 'static) {
        *self.imp().on_activate.borrow_mut() = Some(Box::new(f));
    }

    fn rendered(&self, color: &gdk::RGBA) -> Option<Rendered> {
        render(
            &self.imp().source.borrow(),
            self.imp().font_px.get() * MATH_SCALE,
            self.scale_factor(),
            color,
        )
    }

    fn fallback_layout(&self) -> pango::Layout {
        let layout = self.create_pango_layout(Some(&format!("${}$", self.imp().source.borrow())));
        let mut font = pango::FontDescription::from_string("monospace");
        font.set_absolute_size(self.imp().font_px.get() as f64 * pango::SCALE as f64);
        layout.set_font_description(Some(&font));
        layout
    }

    /// Width, height and baseline in logical pixels (independent of the color).
    fn extent(&self) -> (f32, f32, f32) {
        match self.rendered(&gdk::RGBA::BLACK) {
            Some(r) => (r.width, r.height, r.baseline),
            None => {
                let layout = self.fallback_layout();
                let (w, h) = layout.pixel_size();
                (
                    w as f32,
                    h as f32,
                    (layout.baseline() / pango::SCALE) as f32,
                )
            }
        }
    }
}

/// What the formula dialog asks the editor to do.
pub enum FormulaResponse {
    Apply(String),
    Remove,
}

/// The dialog to write a formula (`existing` false) or change one: LaTeX source with a live
/// preview; Apply is only possible for valid, non-empty sources.
pub fn edit_dialog(
    parent: &impl IsA<gtk::Widget>,
    initial: &str,
    existing: bool,
    on_response: impl Fn(FormulaResponse) + 'static,
) -> adw::AlertDialog {
    let entry = gtk::Entry::builder()
        .placeholder_text(r"e^{i\pi} + 1 = 0")
        .activates_default(true)
        .css_classes(["monospace"])
        .width_chars(36)
        .text(initial)
        .build();
    let preview = FormulaView::new(initial, 22.0);
    preview.set_halign(gtk::Align::Center);
    preview.set_valign(gtk::Align::Center);
    preview.set_cursor_from_name(None);
    let preview_box = gtk::Box::builder()
        .height_request(96)
        .css_classes(["card", "formula-preview"])
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&preview)
        .hexpand(true)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(false)
        .build();
    preview_box.append(&scroller);
    let error = gtk::Label::builder()
        .css_classes(["error", "caption"])
        .wrap(true)
        .xalign(0.0)
        .build();
    let hint = gtk::Label::builder()
        .label(r"LaTeX math, e.g. \frac{a}{b}, x^2, \sqrt{x}, \alpha, \sum_{i=1}^n")
        .css_classes(["dim-label", "caption"])
        .wrap(true)
        .xalign(0.0)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .build();
    content.append(&entry);
    content.append(&preview_box);
    content.append(&error);
    content.append(&hint);

    let dialog = adw::AlertDialog::new(
        Some(if existing { "Edit Formula" } else { "Formula" }),
        None,
    );
    dialog.set_extra_child(Some(&content));
    dialog.add_response("cancel", "_Cancel");
    if existing {
        dialog.add_response("remove", "_Remove");
        dialog.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
    }
    let apply = if existing { "_Apply" } else { "_Insert" };
    dialog.add_response("apply", apply);
    dialog.set_default_response(Some("apply"));
    dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);

    let update = {
        let (dialog, preview, error) = (dialog.clone(), preview.clone(), error.clone());
        move |source: &str| {
            let source = source.trim();
            let problem = if source.is_empty() {
                None
            } else {
                opennotes_math::check(source).err().map(|e| e.to_string())
            };
            error.set_text(problem.as_deref().unwrap_or(""));
            error.set_visible(problem.is_some());
            preview.set_source(source);
            preview.set_visible(problem.is_none());
            dialog.set_response_enabled("apply", !source.is_empty() && problem.is_none());
        }
    };
    update(initial);
    entry.connect_changed(move |e| update(&e.text()));
    let source = entry.clone();
    dialog.connect_response(None, move |_, response| match response {
        "apply" => on_response(FormulaResponse::Apply(source.text().trim().to_owned())),
        "remove" => on_response(FormulaResponse::Remove),
        _ => {}
    });
    dialog.present(Some(parent));
    entry.grab_focus();
    dialog
}
