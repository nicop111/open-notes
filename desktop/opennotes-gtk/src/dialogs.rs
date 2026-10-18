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

/// Sets or changes the encryption password.
pub fn password_settings(window: &Rc<Window>) {
    let has_password = window.session().has_password();
    let new = gtk::PasswordEntry::builder()
        .placeholder_text("New password")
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
    if let Some(h) = window.session().password_hint() {
        hint.set_text(&h);
    }
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .build();
    content.append(&new);
    content.append(&repeat);
    content.append(&hint);
    let dialog = adw::AlertDialog::new(
        Some(if has_password {
            "Change Encryption Password"
        } else {
            "Set Encryption Password"
        }),
        Some(
            "Your notes are always encrypted. This password protects the key for encrypted backups and lets you \
             recover your notes if the system keyring is lost. If you forget it, those cannot be opened anymore.",
        ),
    );
    dialog.set_extra_child(Some(&content));
    dialog.add_responses(&[("cancel", "_Cancel"), ("save", "_Save")]);
    dialog.set_default_response(Some("save"));
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_response_enabled("save", false);
    let update = {
        let (new, repeat, d) = (new.clone(), repeat.clone(), dialog.downgrade());
        move || {
            if let Some(d) = d.upgrade() {
                d.set_response_enabled(
                    "save",
                    new.text().chars().count() >= 6 && new.text() == repeat.text(),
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
    dialog.connect_response(Some("save"), move |_, _| {
        let Some(w) = w.upgrade() else { return };
        let hint = hint.text();
        let result = w.session().set_password(
            &new.text(),
            Some(hint.as_str()).filter(|h| !h.trim().is_empty()),
        );
        match result {
            Ok(()) => w.toast("Encryption password saved"),
            Err(e) => w.toast(&e.to_string()),
        }
    });
    dialog.present(Some(&window.window));
}
