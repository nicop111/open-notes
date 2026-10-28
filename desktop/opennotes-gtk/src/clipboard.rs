//! The clipboard pinboard (spec/FORMAT.md, "Clip"): boxes of text that expire, newest first.
//! A click copies a box, a long press or right click offers "Push to Top" and "Delete". Text is
//! added with the entry, the Paste button, or Ctrl+V anywhere on the page outside the entry.
//!
//! The page only shows clips and reports what the user did (callbacks); the window does the
//! store work and calls [`ClipboardPage::set_clips`] / [`ClipboardPage::tick`].

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::opennotes_core::records::Clip;

/// Lifetimes offered in Settings (minutes), from the core: 1 minute to 1 month.
pub use opennotes_app::opennotes_core::records::CLIP_LIFETIME_CHOICES as LIFETIMES;

/// A lifetime as a title-case label: "5 Minutes", "1 Hour", "3 Days", "2 Weeks", "1 Month".
pub fn lifetime_label(minutes: i32) -> String {
    const DAY: i32 = 24 * 60;
    let (n, unit) = match minutes {
        m if m >= 30 * DAY && m % (30 * DAY) == 0 => (m / (30 * DAY), "Month"),
        m if m >= 7 * DAY && m % (7 * DAY) == 0 => (m / (7 * DAY), "Week"),
        m if m >= DAY && m % DAY == 0 => (m / DAY, "Day"),
        m if m >= 60 && m % 60 == 0 => (m / 60, "Hour"),
        m => (m, "Minute"),
    };
    if n == 1 {
        format!("1 {unit}")
    } else {
        format!("{n} {unit}s")
    }
}

/// Time left as shown on a box: "45 s", "12 min", "2 h 5 min", "3 d 4 h".
pub fn countdown(ms_left: i64) -> String {
    let seconds = (ms_left.max(0) + 999) / 1000;
    let minutes = (seconds + 59) / 60;
    if seconds < 60 {
        format!("{seconds} s")
    } else if minutes < 60 {
        format!("{minutes} min")
    } else if minutes < 24 * 60 {
        match minutes % 60 {
            0 => format!("{} h", minutes / 60),
            m => format!("{} h {m} min", minutes / 60),
        }
    } else {
        let hours = (minutes + 59) / 60;
        match hours % 24 {
            0 => format!("{} d", hours / 24),
            h => format!("{} d {h} h", hours / 24),
        }
    }
}

/// "Snippets disappear after 1 hour" for the header.
pub fn lifetime_text(minutes: i32) -> String {
    format!(
        "Snippets disappear after {}",
        lifetime_label(minutes).to_lowercase()
    )
}

/// Most lines a box shows before it ends with "…".
const PREVIEW_LINES: i32 = 8;
/// Widest a box's text gets, in characters.
const PREVIEW_CHARS: i32 = 36;

/// The start of `text` that fits in `lines` lines (split at line breaks) of at most `chars`
/// characters each – a cheap first cut before the real layout, so huge clips stay fast.
pub fn rough_preview(text: &str, lines: usize, chars: usize) -> &str {
    let mut left = lines;
    for (i, line) in text.split_inclusive('\n').scan(0, |at, l| {
        let start = *at;
        *at += l.len();
        Some((start, l))
    }) {
        let wrapped = line
            .trim_end_matches('\n')
            .chars()
            .count()
            .div_ceil(chars)
            .max(1);
        if wrapped >= left {
            let end = line
                .char_indices()
                .nth(left * chars)
                .map_or(line.len(), |(j, _)| j);
            return text[..i + end].trim_end_matches('\n');
        }
        left -= wrapped;
    }
    text
}

/// `text` cut to [`PREVIEW_LINES`] lines as `label` lays it out at its widest, ending with "…"
/// when something was cut. (A label's own `lines` limit counts per paragraph, so text with
/// many line breaks would still grow without end.)
fn preview(label: &gtk::Label, text: &str) -> String {
    let text = text.trim_end();
    let rough = rough_preview(text, PREVIEW_LINES as usize, PREVIEW_CHARS as usize);
    let layout = label.create_pango_layout(Some(rough));
    let metrics = label.pango_context().metrics(None, None);
    let char_width = metrics
        .approximate_char_width()
        .max(metrics.approximate_digit_width());
    layout.set_width(char_width * PREVIEW_CHARS);
    layout.set_wrap(gtk::pango::WrapMode::WordChar);
    let cut = if layout.line_count() > PREVIEW_LINES {
        layout
            .line_readonly(PREVIEW_LINES - 1)
            .map(|line| (line.start_index() + line.length()) as usize)
    } else {
        None
    };
    match cut {
        Some(end) => format!("{}…", rough[..end.min(rough.len())].trim_end()),
        None if rough.len() < text.len() => format!("{}…", rough.trim_end()),
        None => rough.to_string(),
    }
}

/// Pango markup of `shown` (the start of `full`, maybe ending with "…") with the web addresses
/// as links; a link cut by the preview still opens the whole address.
fn with_links(shown: &str, full: &str) -> String {
    let mut out = String::new();
    let mut last = 0;
    for link in opennotes_app::opennotes_core::links::detect_links(full) {
        let start = opennotes_app::opennotes_core::text::byte_index(full, link.start);
        let end = opennotes_app::opennotes_core::text::byte_index(full, link.end);
        // The preview is a prefix of the text (trimmed, maybe with "…" appended).
        let shown_end = shown.trim_end_matches('…').len();
        if start >= shown_end || !shown.is_char_boundary(start) {
            break;
        }
        let end = end.min(shown_end);
        out.push_str(&glib::markup_escape_text(&shown[last..start]));
        out.push_str(&format!(
            "<a href=\"{}\">{}</a>",
            glib::markup_escape_text(&link.url),
            glib::markup_escape_text(&shown[start..end])
        ));
        last = end;
    }
    out.push_str(&glib::markup_escape_text(&shown[last..]));
    out
}

/// Called with a clip's text (copy) or id (push, delete).
type ClipCallback = Option<Box<dyn Fn(&str)>>;

#[derive(Default)]
pub struct Callbacks {
    pub copy: ClipCallback,
    pub push: ClipCallback,
    pub delete: ClipCallback,
    pub add: Option<Box<dyn Fn(String)>>,
}

pub struct ClipboardPage {
    pub widget: adw::ToolbarView,
    title: adw::WindowTitle,
    stack: gtk::Stack,
    flow: gtk::FlowBox,
    entry: gtk::Entry,
    /// Clips on screen with their countdown labels.
    shown: RefCell<Vec<(Clip, gtk::Label)>>,
    pub callbacks: RefCell<Callbacks>,
    /// Bottom bar with the "Show Folders" button (revealed while the folders column is away).
    pub show_folders: gtk::Button,
}

impl ClipboardPage {
    pub fn new() -> Rc<ClipboardPage> {
        let title = adw::WindowTitle::new("Clipboard", "");
        let header = adw::HeaderBar::builder().title_widget(&title).build();

        let entry = gtk::Entry::builder()
            .placeholder_text("Add text and press Enter")
            .hexpand(true)
            .build();
        let paste = gtk::Button::builder()
            .icon_name("edit-paste-symbolic")
            .tooltip_text("Paste from the System Clipboard (Ctrl+V)")
            .build();
        let add_row = gtk::Box::builder()
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .margin_bottom(6)
            .build();
        add_row.append(&entry);
        add_row.append(&paste);

        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .min_children_per_line(1)
            .max_children_per_line(4)
            .column_spacing(10)
            .row_spacing(10)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(12)
            .valign(gtk::Align::Start)
            .activate_on_single_click(true)
            .css_classes(["clip-board"])
            .build();
        let empty = adw::StatusPage::builder()
            .icon_name("edit-paste-symbolic")
            .title("No Snippets")
            .description(
                "Paste a link or some text to have it on your other devices. Click a snippet to copy it.",
            )
            .build();
        empty.add_css_class("compact");
        let stack = gtk::Stack::new();
        stack.add_named(
            &gtk::ScrolledWindow::builder()
                .child(&flow)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .vexpand(true)
                .build(),
            Some("clips"),
        );
        stack.add_named(&empty, Some("empty"));
        let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
        content.append(&add_row);
        content.append(&stack);

        let show_folders = gtk::Button::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show Folders")
            .halign(gtk::Align::Start)
            .margin_start(6)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let widget = adw::ToolbarView::new();
        widget.add_css_class("notes-pane");
        widget.add_top_bar(&header);
        widget.set_content(Some(&content));
        widget.add_bottom_bar(&show_folders);

        let page = Rc::new(ClipboardPage {
            widget,
            title,
            stack,
            flow,
            entry,
            shown: RefCell::new(Vec::new()),
            callbacks: RefCell::new(Callbacks::default()),
            show_folders,
        });
        page.connect(&paste);
        page
    }

    fn connect(self: &Rc<Self>, paste: &gtk::Button) {
        let this = Rc::downgrade(self);
        self.entry.connect_activate(move |entry| {
            let Some(this) = this.upgrade() else { return };
            let text = entry.text().to_string();
            if !text.trim().is_empty() {
                entry.set_text("");
                this.add(text);
            }
        });
        let this = Rc::downgrade(self);
        paste.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.paste();
            }
        });
        // Ctrl+V outside the entry pins the system clipboard right away (the entry handles its
        // own Ctrl+V first).
        let keys = gtk::EventControllerKey::new();
        let this = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if state.contains(gdk::ModifierType::CONTROL_MASK)
                && matches!(key, gdk::Key::v | gdk::Key::V)
            {
                this.paste();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.widget.add_controller(keys);
        let this = Rc::downgrade(self);
        self.flow.connect_child_activated(move |_, child| {
            let Some(this) = this.upgrade() else { return };
            let text = this
                .shown
                .borrow()
                .get(child.index() as usize)
                .map(|(c, _)| c.text.clone());
            if let (Some(text), Some(copy)) = (text, this.callbacks.borrow().copy.as_ref()) {
                copy(&text);
            }
        });
        let actions = gio::SimpleActionGroup::new();
        for (name, push) in [("push", true), ("delete", false)] {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let this = Rc::downgrade(self);
            action.connect_activate(move |_, id| {
                let (Some(this), Some(id)) = (this.upgrade(), id.and_then(|v| v.str())) else {
                    return;
                };
                let callbacks = this.callbacks.borrow();
                let callback = if push {
                    callbacks.push.as_ref()
                } else {
                    callbacks.delete.as_ref()
                };
                if let Some(callback) = callback {
                    callback(id);
                }
            });
            actions.add_action(&action);
        }
        self.flow.insert_action_group("clip", Some(&actions));
    }

    fn add(&self, text: String) {
        if let Some(add) = self.callbacks.borrow().add.as_ref() {
            add(text);
        }
    }

    /// Pins the text of the system clipboard.
    fn paste(self: &Rc<Self>) {
        let clipboard = self.widget.clipboard();
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let text = clipboard.read_text_future().await;
            if let (Some(this), Ok(Some(text))) = (this.upgrade(), text)
                && !text.trim().is_empty()
            {
                this.add(text.to_string());
            }
        });
    }

    pub fn set_lifetime(&self, minutes: i32) {
        self.title.set_subtitle(&lifetime_text(minutes));
    }

    pub fn focus_entry(&self) {
        self.entry.grab_focus();
    }

    /// Shows `clips` (newest first) with their time left at `now`.
    pub fn set_clips(&self, clips: Vec<Clip>, now: i64) {
        self.flow.remove_all();
        let mut shown = Vec::with_capacity(clips.len());
        for clip in clips {
            let text = gtk::Label::builder()
                .xalign(0.0)
                .yalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(PREVIEW_LINES)
                .width_chars(24)
                .max_width_chars(PREVIEW_CHARS)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .vexpand(true)
                .build();
            text.set_markup(&with_links(&preview(&text, &clip.text), &clip.text));
            let time = gtk::Label::builder()
                .label(countdown(clip.expires_at - now))
                .css_classes(["caption", "dim-label", "numeric"])
                .build();
            let footer = gtk::Box::builder()
                .spacing(4)
                .halign(gtk::Align::End)
                .build();
            let icon = gtk::Image::from_icon_name("alarm-symbolic");
            icon.add_css_class("dim-label");
            icon.set_pixel_size(12);
            footer.append(&icon);
            footer.append(&time);
            let card = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(8)
                .css_classes(["clip-card"])
                .tooltip_text("Click to copy")
                .build();
            card.append(&text);
            card.append(&footer);
            let child = gtk::FlowBoxChild::builder().child(&card).build();
            child.set_cursor_from_name(Some("pointer"));
            self.attach_menu(&child, &clip.id);
            self.flow.append(&child);
            shown.push((clip, time));
        }
        self.stack
            .set_visible_child_name(if shown.is_empty() { "empty" } else { "clips" });
        *self.shown.borrow_mut() = shown;
    }

    /// Updates the countdowns.
    pub fn tick(&self, now: i64) {
        for (clip, label) in self.shown.borrow().iter() {
            label.set_label(&countdown(clip.expires_at - now));
        }
    }

    pub fn clip_count(&self) -> usize {
        self.shown.borrow().len()
    }

    /// Long press or right click: "Push to Top" and "Delete".
    fn attach_menu(&self, child: &gtk::FlowBoxChild, id: &str) {
        let menu = gio::Menu::new();
        let target = glib::Variant::from(id);
        for (label, action) in [("Push to Top", "clip.push"), ("Delete", "clip.delete")] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some(action), Some(&target));
            menu.append_item(&item);
        }
        let open = move |child: &gtk::FlowBoxChild, x: f64, y: f64| {
            // Created on demand and unparented when closed, so the board can be rebuilt freely.
            let popover = gtk::PopoverMenu::from_model(Some(&menu));
            popover.set_parent(child);
            popover.set_has_arrow(false);
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            popover.connect_closed(|p| {
                let p = p.clone();
                glib::idle_add_local_once(move || p.unparent());
            });
            popover.popup();
        };
        let right = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let open_right = open.clone();
        right.connect_pressed(move |gesture, _, x, y| {
            if let Some(child) = gesture.widget().and_downcast::<gtk::FlowBoxChild>() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                open_right(&child, x, y);
            }
        });
        child.add_controller(right);
        // Claiming the long press cancels the click, so it does not copy as well.
        let long = gtk::GestureLongPress::new();
        long.connect_pressed(move |gesture, x, y| {
            if let Some(child) = gesture.widget().and_downcast::<gtk::FlowBoxChild>() {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                open(&child, x, y);
            }
        });
        child.add_controller(long);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdowns() {
        assert_eq!(countdown(44_200), "45 s");
        assert_eq!(countdown(60_000), "1 min");
        assert_eq!(countdown(61_000), "2 min");
        assert_eq!(countdown(3_600_000), "1 h");
        assert_eq!(countdown(3_598_000), "1 h");
        assert_eq!(countdown(3_539_000), "59 min");
        assert_eq!(countdown(3_600_000 + 5 * 60_000), "1 h 5 min");
        assert_eq!(countdown(-5), "0 s");
        assert_eq!(countdown(24 * 3_600_000), "1 d");
        assert_eq!(countdown(26 * 3_600_000 + 1), "1 d 3 h");
        assert_eq!(lifetime_text(60), "Snippets disappear after 1 hour");
        assert_eq!(lifetime_text(1440), "Snippets disappear after 1 day");
        assert_eq!(lifetime_label(5), "5 Minutes");
        assert_eq!(lifetime_label(14 * 1440), "2 Weeks");
        assert_eq!(lifetime_label(30 * 1440), "1 Month");
    }

    #[test]
    fn rough_previews() {
        assert_eq!(rough_preview("short", 8, 36), "short");
        let many = (1..=20)
            .map(|i| i.to_string())
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(rough_preview(&many, 8, 36), "1\n2\n3\n4\n5\n6\n7\n8");
        let long = "x".repeat(1000);
        assert_eq!(rough_preview(&long, 8, 36).len(), 8 * 36);
        let mixed = format!("a\n{}\nb", "y".repeat(100));
        assert_eq!(
            rough_preview(&mixed, 3, 36),
            format!("a\n{}", "y".repeat(72))
        );
        assert_eq!(rough_preview("ä\nö\n", 1, 36), "ä");
    }
}
