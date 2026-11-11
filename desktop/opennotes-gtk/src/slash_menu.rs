//! The slash menu's popup (core `slash`): a list of commands under the cursor. It never takes
//! the keyboard – the editor keeps typing (which filters the list) and forwards Up, Down,
//! Enter, Tab and Escape (`Editor::update_slash_menu`, `apply_slash`); a click chooses too.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, pango};
use opennotes_app::opennotes_core::slash::SlashCommand;

/// The symbolic icon of a command (the same as in the text options where there is one).
fn icon(id: &str) -> &'static str {
    match id {
        "text" => "format-text-plaintext-symbolic",
        "title" | "heading" | "subheading" => "format-text-rich-symbolic",
        "checklist" => "checkbox-checked-symbolic",
        "bullet" => "view-list-bullet-symbolic",
        "dashed" => "list-dashed-symbolic",
        "numbered" => "view-list-ordered-symbolic",
        "quote" => "quote-symbolic",
        "code" => "code-symbolic",
        "divider" => "divider-symbolic",
        "table" => "table-symbolic",
        "image" => "image-x-generic-symbolic",
        "file" => "mail-attachment-symbolic",
        "drawing" => "draw-symbolic",
        "formula" => "formula-symbolic",
        "link" => "insert-link-symbolic",
        _ => "view-more-symbolic",
    }
}

pub struct SlashMenu {
    popover: gtk::Popover,
    list: gtk::ListBox,
    shown: Rc<RefCell<Vec<&'static SlashCommand>>>,
}

impl SlashMenu {
    pub fn new(parent: &impl IsA<gtk::Widget>) -> SlashMenu {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .focusable(false)
            .css_classes(["navigation-sidebar", "slash-menu"])
            .build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(320)
            .child(&list)
            .width_request(300)
            .build();
        let popover = gtk::Popover::builder()
            .child(&scroller)
            .autohide(false)
            .has_arrow(false)
            .focusable(false)
            .can_focus(false)
            .position(gtk::PositionType::Bottom)
            .build();
        popover.set_parent(parent);
        SlashMenu {
            popover,
            list,
            shown: Rc::default(),
        }
    }

    /// `f` runs when a command is clicked.
    pub fn connect_choose(&self, f: impl Fn(&'static SlashCommand) + 'static) {
        // The list is rebuilt per query; rows are looked up by index at click time.
        let shown = self.shown.clone();
        self.list.connect_row_activated(move |_, row| {
            let command = shown.borrow().get(row.index() as usize).copied();
            if let Some(command) = command {
                f(command);
            }
        });
    }

    pub fn is_visible(&self) -> bool {
        self.popover.is_visible()
    }

    /// Shows `commands` pointing at `at` (widget coordinates of the parent), the first one
    /// selected; hides the menu when there are none.
    pub fn show(&self, commands: Vec<&'static SlashCommand>, at: gdk::Rectangle) {
        if commands.is_empty() {
            return self.hide();
        }
        let same = *self.shown.borrow() == commands;
        if !same {
            while let Some(row) = self.list.row_at_index(0) {
                self.list.remove(&row);
            }
            for command in &commands {
                self.list.append(&row(command));
            }
            *self.shown.borrow_mut() = commands;
            self.list.select_row(self.list.row_at_index(0).as_ref());
        }
        self.popover.set_pointing_to(Some(&at));
        if !self.popover.is_visible() {
            self.popover.popup();
        }
    }

    pub fn hide(&self) {
        if self.popover.is_visible() {
            self.popover.popdown();
        }
    }

    /// Moves the selection down (`delta` 1) or up (-1), around the ends.
    pub fn step(&self, delta: i32) {
        let count = self.shown.borrow().len() as i32;
        if count == 0 {
            return;
        }
        let current = self.list.selected_row().map_or(0, |r| r.index());
        let next = (current + delta).rem_euclid(count);
        if let Some(row) = self.list.row_at_index(next) {
            self.list.select_row(Some(&row));
            // Keep the selected row visible in the scroller.
            if let Some(adjustment) = self
                .list
                .parent()
                .and_then(|p| p.parent())
                .and_downcast::<gtk::ScrolledWindow>()
                .map(|s| s.vadjustment())
                && let Some(bounds) = row.compute_bounds(&self.list)
            {
                let (top, bottom) = (bounds.y() as f64, (bounds.y() + bounds.height()) as f64);
                if top < adjustment.value() {
                    adjustment.set_value(top);
                } else if bottom > adjustment.value() + adjustment.page_size() {
                    adjustment.set_value(bottom - adjustment.page_size());
                }
            }
        }
    }

    /// The ids of the commands shown (for tests).
    #[doc(hidden)]
    pub fn test_shown(&self) -> Vec<&'static str> {
        if !self.is_visible() {
            return Vec::new();
        }
        self.shown.borrow().iter().map(|c| c.id).collect()
    }

    /// Renders the popup into a PNG (it has its own surface, so window shots miss it).
    #[doc(hidden)]
    pub fn test_snapshot(&self, path: &std::path::Path) {
        crate::snapshot(self.popover.upcast_ref(), path);
    }

    pub fn selected(&self) -> Option<&'static SlashCommand> {
        let index = self.list.selected_row()?.index() as usize;
        self.shown.borrow().get(index).copied()
    }
}

impl Drop for SlashMenu {
    fn drop(&mut self) {
        self.popover.unparent();
    }
}

fn row(command: &SlashCommand) -> gtk::ListBoxRow {
    let line = gtk::Box::builder()
        .spacing(12)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    line.append(
        &gtk::Image::builder()
            .icon_name(icon(command.id))
            .pixel_size(18)
            .css_classes(["slash-icon"])
            .build(),
    );
    let text = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .build();
    text.append(
        &gtk::Label::builder()
            .label(command.label)
            .xalign(0.0)
            .build(),
    );
    text.append(
        &gtk::Label::builder()
            .label(command.description)
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::End)
            .css_classes(["caption", "dim-label"])
            .build(),
    );
    line.append(&text);
    gtk::ListBoxRow::builder()
        .child(&line)
        .focusable(false)
        .build()
}
