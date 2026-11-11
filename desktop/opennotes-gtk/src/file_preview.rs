//! The preview of a file in a note or on the clipboard (spec/FORMAT.md, "Files"; decision 0018):
//! its name, type, size and date, the content of text files, and "Download" (save a copy) and
//! "Open". With sync, files other than images are only on this device once downloaded; both
//! buttons fetch them first, and text files up to 100 KB are fetched as the preview opens.
//!
//! The dialog only shows and asks: loading, fetching, saving and opening are the window's
//! callbacks ([`Actions`]).

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::files;

/// What the preview shows about the file.
pub struct FileInfo {
    pub name: String,
    pub mime_type: String,
    pub byte_size: i64,
    /// When it was added (ms since the epoch).
    pub added_at: i64,
}

/// Called once the bytes were fetched: `Ok(true)` = on this device now, `Ok(false)` = the
/// server does not have them (yet).
pub type Fetched = Box<dyn FnOnce(Result<bool, String>)>;

pub struct Actions {
    /// The bytes, if they are on this device.
    pub load: Box<dyn Fn() -> Option<Vec<u8>>>,
    /// Downloads the bytes from the sync server; `None` without sync.
    pub fetch: Option<Box<dyn Fn(Fetched)>>,
    /// Saves a copy where the user chooses.
    pub save: Box<dyn Fn(Vec<u8>)>,
    /// Opens the file with the system's default app.
    pub open: Box<dyn Fn(Vec<u8>)>,
}

/// "PDF document · 52.1 kB · Added 30 Oct 2026".
pub fn details(info: &FileInfo) -> String {
    let content_type = gio::content_type_from_mime_type(&info.mime_type);
    let kind = content_type
        .as_ref()
        .map(|t| gio::content_type_get_description(t))
        .map(|d| d.to_string())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| "File".into());
    let mut parts = vec![
        kind,
        glib::format_size(info.byte_size.max(0) as u64).to_string(),
    ];
    if let Ok(date) = glib::DateTime::from_unix_local(info.added_at / 1000)
        && let Ok(text) = date.format("Added %e %b %Y, %H:%M")
    {
        parts.push(text.replace("  ", " "));
    }
    parts.join(" · ")
}

/// The symbolic icon of a MIME type.
pub fn icon(mime_type: &str) -> gio::Icon {
    gio::content_type_from_mime_type(mime_type)
        .map(|t| gio::content_type_get_symbolic_icon(&t))
        .unwrap_or_else(|| gio::ThemedIcon::new("text-x-generic-symbolic").upcast())
}

struct Preview {
    dialog: adw::Dialog,
    info: FileInfo,
    actions: Actions,
    stack: gtk::Stack,
    text: gtk::TextView,
    truncated: gtk::Label,
    message: adw::StatusPage,
    buttons: gtk::Box,
}

/// Shows the preview of a file over `parent`.
pub fn show(parent: &impl IsA<gtk::Widget>, info: FileInfo, actions: Actions) {
    let is_text = files::is_text_file(&info.mime_type, &info.name);
    let dialog = adw::Dialog::builder()
        .title(&info.name)
        .content_width(if is_text { 720 } else { 440 })
        .content_height(if is_text { 600 } else { -1 })
        .build();

    let image = gtk::Image::from_gicon(&icon(&info.mime_type));
    image.set_pixel_size(48);
    image.add_css_class("dim-label");
    let name = gtk::Label::builder()
        .label(&info.name)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .xalign(0.0)
        .css_classes(["title-3"])
        .build();
    let about = gtk::Label::builder()
        .label(details(&info))
        .wrap(true)
        .xalign(0.0)
        .css_classes(["dim-label"])
        .build();
    let labels = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(4)
        .valign(gtk::Align::Center)
        .build();
    labels.append(&name);
    labels.append(&about);
    let top = gtk::Box::builder()
        .spacing(16)
        .margin_start(18)
        .margin_end(18)
        .margin_top(6)
        .margin_bottom(12)
        .build();
    top.append(&image);
    top.append(&labels);

    let text = gtk::TextView::builder()
        .editable(false)
        .cursor_visible(false)
        .monospace(true)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(12)
        .bottom_margin(12)
        .left_margin(12)
        .right_margin(12)
        .build();
    let truncated = gtk::Label::builder()
        .label("The file is longer – this shows its first megabyte.")
        .css_classes(["caption", "dim-label"])
        .margin_top(6)
        .visible(false)
        .build();
    let text_page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let scroller = gtk::ScrolledWindow::builder()
        .child(&text)
        .vexpand(true)
        .css_classes(["card"])
        .margin_start(12)
        .margin_end(12)
        .build();
    text_page.append(&scroller);
    text_page.append(&truncated);
    let message = adw::StatusPage::builder().css_classes(["compact"]).build();
    let spinner = adw::Spinner::builder()
        .width_request(32)
        .height_request(32)
        .halign(gtk::Align::Center)
        .build();
    let loading = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .valign(gtk::Align::Center)
        .margin_top(24)
        .margin_bottom(24)
        .build();
    loading.append(&spinner);
    loading.append(&gtk::Label::new(Some("Downloading…")));
    let stack = gtk::Stack::builder()
        .vexpand(is_text)
        // Room for the status message in the small dialog of other files.
        .height_request(if is_text { -1 } else { 260 })
        .transition_type(gtk::StackTransitionType::Crossfade)
        .build();
    stack.add_named(&text_page, Some("text"));
    stack.add_named(&message, Some("message"));
    stack.add_named(&loading, Some("loading"));

    let open = gtk::Button::with_mnemonic("_Open");
    open.add_css_class("pill");
    let download = gtk::Button::with_mnemonic("_Download");
    download.add_css_class("pill");
    download.add_css_class("suggested-action");
    let buttons = gtk::Box::builder()
        .spacing(12)
        .halign(gtk::Align::Center)
        .margin_top(12)
        .margin_bottom(18)
        .build();
    buttons.append(&open);
    buttons.append(&download);

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.append(&top);
    content.append(&stack);
    content.append(&buttons);
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&content));
    dialog.set_child(Some(&view));

    let preview = Rc::new(Preview {
        dialog,
        info,
        actions,
        stack,
        text,
        truncated,
        message,
        buttons,
    });
    preview.refresh();
    // Small text files come along by themselves, so the preview can show them (decision 0019).
    if preview.actions.fetch.is_some()
        && files::downloads_for_preview(
            &preview.info.mime_type,
            &preview.info.name,
            preview.info.byte_size.max(0) as u64,
        )
        && (preview.actions.load)().is_none()
    {
        preview.with_bytes(|_, _| {});
    }
    let p = preview.clone();
    download.connect_clicked(move |_| p.with_bytes(|p, bytes| (p.actions.save)(bytes)));
    let p = preview.clone();
    open.connect_clicked(move |_| p.with_bytes(|p, bytes| (p.actions.open)(bytes)));
    preview.dialog.present(Some(parent));
}

impl Preview {
    /// Shows the content (text files on this device) or a message.
    fn refresh(&self) {
        self.buttons.set_sensitive(true);
        let Some(bytes) = (self.actions.load)() else {
            let (title, description) = if self.actions.fetch.is_some() {
                (
                    "Not Downloaded Yet",
                    "This file is on your other devices and the sync server. Download it to open \
                     it here.",
                )
            } else {
                self.buttons.set_sensitive(false);
                ("File Missing", "This file is not on this device.")
            };
            self.message.set_icon_name(Some("folder-download-symbolic"));
            self.message.set_title(title);
            self.message.set_description(Some(description));
            self.stack.set_visible_child_name("message");
            return;
        };
        let preview = files::is_text_file(&self.info.mime_type, &self.info.name)
            .then(|| files::text_preview(&bytes))
            .flatten();
        match preview {
            Some(preview) => {
                self.text.buffer().set_text(&preview.text);
                self.truncated.set_visible(preview.truncated);
                self.stack.set_visible_child_name("text");
            }
            None => {
                self.message.set_icon_name(None);
                self.message.set_paintable(gtk::gdk::Paintable::NONE);
                self.message.set_title("");
                self.message.set_description(Some(
                    "There is no preview for this type of file. Open it with another app or \
                     download a copy.",
                ));
                self.stack.set_visible_child_name("message");
            }
        }
    }

    /// Runs `f` with the bytes, downloading them first if they are not on this device.
    fn with_bytes(self: &Rc<Self>, f: impl FnOnce(&Rc<Self>, Vec<u8>) + 'static) {
        if let Some(bytes) = (self.actions.load)() {
            return f(self, bytes);
        }
        let Some(fetch) = &self.actions.fetch else {
            return;
        };
        self.buttons.set_sensitive(false);
        self.stack.set_visible_child_name("loading");
        let this = Rc::downgrade(self);
        fetch(Box::new(move |result| {
            let Some(this) = this.upgrade() else { return };
            this.refresh();
            let problem = match result {
                Ok(true) => match (this.actions.load)() {
                    Some(bytes) => return f(&this, bytes),
                    None => "The file could not be stored on this device.".to_owned(),
                },
                Ok(false) => "The file is not on the server yet. Try again once the device it \
                              comes from has synced."
                    .to_owned(),
                Err(e) => e,
            };
            this.message.set_icon_name(Some("dialog-warning-symbolic"));
            this.message.set_title("Download Failed");
            this.message.set_description(Some(&problem));
            this.stack.set_visible_child_name("message");
        }));
    }
}
