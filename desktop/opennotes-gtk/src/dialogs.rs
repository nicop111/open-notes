//! Password dialogs and "Confirm It's You".

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;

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

/// [`ask_password`] after a wrong password (the answer came back later, e.g. from a
/// background import): shows "Wrong password" right away.
pub fn ask_password_again(
    window: &Rc<Window>,
    title: &str,
    body: &str,
    f: impl Fn(&Rc<Window>, &str) -> bool + 'static,
) {
    present_password(window, title, body, Some("Wrong password"), Rc::new(f));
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

/// "Confirm It's You" before a sensitive sync action (like the fingerprint / screen lock prompt
/// on Android): the fingerprint or the user's password (`opennotes_app::auth`). `action` names
/// what is confirmed ("Add a Device"); `f` runs once it is confirmed.
pub fn confirm_identity(parent: &impl IsA<gtk::Widget>, action: &str, f: impl FnOnce() + 'static) {
    use opennotes_app::auth::{self, FingerEvent};

    let icon = gtk::Image::builder()
        .icon_name("auth-fingerprint-symbolic")
        .pixel_size(64)
        .css_classes(["accent"])
        .build();
    let heading = gtk::Label::builder()
        .label(action)
        .css_classes(["title-2"])
        .wrap(true)
        .build();
    let body = gtk::Label::builder()
        .label(format!(
            "Touch the fingerprint reader or enter the password of “{}”.",
            auth::user_name()
        ))
        .wrap(true)
        .justify(gtk::Justification::Center)
        .build();
    let password = adw::PasswordEntryRow::builder().title("Password").build();
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    list.append(&password);
    let status = gtk::Label::builder()
        .css_classes(["dim-label"])
        .wrap(true)
        .visible(false)
        .build();
    let spinner = adw::Spinner::builder().visible(false).build();
    let confirm = gtk::Button::builder()
        .label("_Confirm")
        .use_underline(true)
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build();
    for widget in [
        icon.upcast_ref::<gtk::Widget>(),
        heading.upcast_ref(),
        body.upcast_ref(),
        list.upcast_ref(),
        status.upcast_ref(),
        spinner.upcast_ref(),
        confirm.upcast_ref(),
    ] {
        content.append(widget);
    }
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&content));
    let dialog = adw::Dialog::builder()
        .title("Confirm It’s You")
        .content_width(400)
        .child(&toolbar)
        .build();

    // Runs `f` once, whichever way confirms first.
    let action_once = Rc::new(RefCell::new(Some(f)));
    let done = {
        let (dialog, action_once) = (dialog.downgrade(), action_once.clone());
        move || {
            if let Some(dialog) = dialog.upgrade() {
                dialog.close();
            }
            if let Some(f) = action_once.borrow_mut().take() {
                f();
            }
        }
    };

    let (finger_tx, finger_rx) = async_channel::unbounded();
    let check = auth::start_fingerprint(move |event| {
        let _ = finger_tx.send_blocking(event);
    });
    glib::spawn_future_local({
        let (done, icon, body, status) = (done.clone(), icon.clone(), body.clone(), status.clone());
        async move {
            while let Ok(event) = finger_rx.recv().await {
                match event {
                    FingerEvent::Ready => {}
                    FingerEvent::NoMatch => {
                        status.set_label("Fingerprint not recognized – try again");
                        status.set_visible(true);
                    }
                    FingerEvent::Matched => return done(),
                    FingerEvent::Unavailable => {
                        icon.set_icon_name(Some("dialog-password-symbolic"));
                        body.set_label(&format!("Enter the password of “{}”.", auth::user_name()));
                    }
                }
            }
        }
    });
    // Closing the dialog stops the fingerprint reader.
    let check = RefCell::new(Some(check));
    dialog.connect_closed(move |_| {
        check.borrow_mut().take();
    });

    let submit = {
        let (password, confirm, spinner, status, done) = (
            password.clone(),
            confirm.clone(),
            spinner.clone(),
            status.clone(),
            done.clone(),
        );
        move || {
            let text = password.text().to_string();
            if text.is_empty() || !confirm.is_sensitive() {
                return;
            }
            confirm.set_sensitive(false);
            password.set_sensitive(false);
            spinner.set_visible(true);
            status.set_visible(false);
            let (password, confirm, spinner, status, done) = (
                password.clone(),
                confirm.clone(),
                spinner.clone(),
                status.clone(),
                done.clone(),
            );
            glib::spawn_future_local(async move {
                let ok = gtk::gio::spawn_blocking(move || auth::check_password(&text))
                    .await
                    .unwrap_or(false);
                spinner.set_visible(false);
                if ok {
                    return done();
                }
                confirm.set_sensitive(true);
                password.set_sensitive(true);
                password.set_text("");
                password.grab_focus();
                status.set_label("Wrong password");
                status.set_visible(true);
            });
        }
    };
    let submit2 = submit.clone();
    confirm.connect_clicked(move |_| submit2());
    password.connect_entry_activated(move |_| submit());
    dialog.present(Some(parent));
    password.grab_focus();
}
