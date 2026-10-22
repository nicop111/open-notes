//! Password dialogs.

use std::rc::Rc;

use adw::prelude::*;

use crate::window::Window;

type PasswordCallback = Rc<dyn Fn(&Rc<Window>, &str) -> bool>;

/// Asks for a password; `f` returns false for a wrong password, which asks again.
pub fn ask_password(
    window: &Rc<Window>,
    title: &str,
    body: &str,
    f: impl Fn(&Rc<Window>, &str) -> bool + 'static,
) {
    let f = Rc::new(f);
    present_password(window, title, body, None, f);
}

fn present_password(
    window: &Rc<Window>,
    title: &str,
    body: &str,
    error: Option<&str>,
    f: PasswordCallback,
) {
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    content.append(&entry);
    if let Some(error) = error {
        content.append(
            &gtk::Label::builder()
                .label(error)
                .css_classes(["error"])
                .xalign(0.0)
                .build(),
        );
    }
    let dialog = adw::AlertDialog::new(Some(title), Some(body));
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", "_Cancel"), ("ok", "_Open")]);
    dialog.set_default_response(Some("ok"));
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    let w = Rc::downgrade(window);
    let (title, body) = (title.to_owned(), body.to_owned());
    dialog.connect_response(Some("ok"), move |_, _| {
        let Some(w) = w.upgrade() else { return };
        if !f(&w, &entry.text()) {
            present_password(&w, &title, &body, Some("Wrong password"), f.clone());
        }
    });
    dialog.present(Some(&window.window));
}

/// Asks for a new password (twice) and an optional hint, e.g. for an encrypted backup.
pub fn new_password(
    window: &Rc<Window>,
    title: &str,
    body: &str,
    f: impl Fn(&Rc<Window>, &str, Option<&str>) + 'static,
) {
    let new = gtk::PasswordEntry::builder()
        .placeholder_text("Password")
        .show_peek_icon(true)
        .build();
    let repeat = gtk::PasswordEntry::builder()
        .placeholder_text("Repeat password")
        .show_peek_icon(true)
        .activates_default(true)
        .build();
    let hint = gtk::Entry::builder()
        .placeholder_text("Hint (optional, stored unencrypted)")
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    content.append(&new);
    content.append(&repeat);
    content.append(&hint);
    let dialog = adw::AlertDialog::new(Some(title), Some(body));
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", "_Cancel"), ("ok", "_Continue")]);
    dialog.set_default_response(Some("ok"));
    dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("ok", false);
    let update = {
        let (new, repeat, d) = (new.clone(), repeat.clone(), dialog.downgrade());
        move || {
            if let Some(d) = d.upgrade() {
                d.set_response_enabled(
                    "ok",
                    new.text().chars().count() >= 8 && new.text() == repeat.text(),
                );
            }
        }
    };
    new.connect_changed({
        let update = update.clone();
        move |_| update()
    });
    repeat.connect_changed(move |_| update());
    let w = Rc::downgrade(window);
    dialog.connect_response(Some("ok"), move |_, _| {
        let Some(w) = w.upgrade() else { return };
        let hint = hint.text();
        f(
            &w,
            &new.text(),
            Some(hint.as_str()).filter(|h| !h.trim().is_empty()),
        );
    });
    dialog.present(Some(&window.window));
}
