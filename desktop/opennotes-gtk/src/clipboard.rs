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

/// Lifetimes offered in the menu (minutes).
pub const LIFETIMES: [(i32, &str); 9] = [
    (1, "1 Minute"),
    (5, "5 Minutes"),
    (15, "15 Minutes"),
    (30, "30 Minutes"),
    (60, "1 Hour"),
    (120, "2 Hours"),
    (360, "6 Hours"),
    (720, "12 Hours"),
    (1440, "24 Hours"),
];

/// Time left as shown on a box: "45 s", "12 min", "2 h 5 min".
pub fn countdown(ms_left: i64) -> String {
    let seconds = (ms_left.max(0) + 999) / 1000;
    let minutes = (seconds + 59) / 60;
    if seconds < 60 {
        format!("{seconds} s")
    } else if minutes < 60 {
        format!("{minutes} min")
    } else {
        match minutes % 60 {
            0 => format!("{} h", minutes / 60),
            m => format!("{} h {m} min", minutes / 60),
        }
    }
}

/// "Snippets disappear after 1 hour" for the header.
pub fn lifetime_text(minutes: i32) -> String {
    let label = LIFETIMES
        .iter()
        .find(|(m, _)| *m == minutes)
        .map(|(_, l)| l.to_lowercase())
        .unwrap_or_else(|| format!("{minutes} minutes"));
    format!("Snippets disappear after {label}")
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
        let lifetime_menu = gio::Menu::new();
        for (minutes, label) in LIFETIMES {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(
                Some("win.clip-lifetime"),
                Some(&minutes.to_string().to_variant()),
            );
            lifetime_menu.append_item(&item);
        }
        let section = gio::Menu::new();
        section.append_section(Some("Keep Snippets For"), &lifetime_menu);
        header.pack_end(
            &gtk::MenuButton::builder()
                .icon_name("alarm-symbolic")
                .menu_model(&section)
                .tooltip_text("Lifetime of Snippets")
                .build(),
        );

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
                .label(clip.text.trim_end())
                .xalign(0.0)
                .yalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(8)
                .width_chars(24)
                .max_width_chars(36)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .vexpand(true)
                .build();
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
        assert_eq!(lifetime_text(60), "Snippets disappear after 1 hour");
    }
}
