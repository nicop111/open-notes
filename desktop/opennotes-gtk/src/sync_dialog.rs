//! The sync dialog: set up sync (log in or create an account on a server) or, once set up, show
//! the account and its status with "Sync Now" and "Log Out".

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use opennotes_app::sync::{AccountInfo, SyncStatus};

use crate::window::Window;

pub struct SyncDialog {
    pub dialog: adw::Dialog,
    error: gtk::Label,
    spinner: adw::Spinner,
    inputs: Vec<gtk::Widget>,
    status_row: Option<adw::ActionRow>,
}

/// Human readable status, shared with the sidebar button's tooltip.
pub fn status_text(status: &SyncStatus) -> String {
    match status {
        SyncStatus::Off => "Sync is off".into(),
        SyncStatus::Syncing => "Syncing…".into(),
        SyncStatus::UpToDate(ms) => {
            let time = glib::DateTime::from_unix_local(ms / 1000)
                .ok()
                .and_then(|d| d.format("%H:%M").ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            format!("Up to date (last sync {time})")
        }
        SyncStatus::Offline(_) => "Offline – changes are kept and sent later".into(),
        SyncStatus::LoggedOut => "This device was logged out – log in again".into(),
        SyncStatus::Error(e) => format!("Sync failed: {e}"),
    }
}

impl SyncDialog {
    pub fn present(
        window: &Rc<Window>,
        account: Option<&AccountInfo>,
        status: &SyncStatus,
    ) -> Rc<SyncDialog> {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(18)
            .margin_top(12)
            .margin_bottom(24)
            .margin_start(24)
            .margin_end(24)
            .build();
        let error = gtk::Label::builder()
            .css_classes(["error"])
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        let spinner = adw::Spinner::builder().visible(false).build();
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::End)
            .build();
        buttons.append(&spinner);
        let mut inputs: Vec<gtk::Widget> = Vec::new();
        let mut status_row = None;
        let dialog = adw::Dialog::builder()
            .title("Sync")
            .content_width(460)
            .build();
        let this_weak: Rc<std::cell::RefCell<Option<std::rc::Weak<SyncDialog>>>> = Rc::default();

        match (account, status) {
            (Some(account), status) if *status != SyncStatus::LoggedOut => {
                let group = adw::PreferencesGroup::builder()
                    .title("Account")
                    .description("Notes are encrypted on this device before they are sent; the server cannot read them.")
                    .build();
                group.add(
                    &adw::ActionRow::builder()
                        .title(&account.username)
                        .subtitle(&account.server_url)
                        .css_classes(["property"])
                        .build(),
                );
                let row = adw::ActionRow::builder()
                    .title("Status")
                    .subtitle(status_text(status))
                    .css_classes(["property"])
                    .build();
                group.add(&row);
                status_row = Some(row);
                content.append(&group);
                content.append(&error);

                let sync_now = gtk::Button::with_mnemonic("_Sync Now");
                let w = Rc::downgrade(window);
                sync_now.connect_clicked(move |_| {
                    if let Some(w) = w.upgrade() {
                        w.sync_now();
                    }
                });
                let logout = gtk::Button::builder()
                    .label("_Log Out")
                    .use_underline(true)
                    .css_classes(["destructive-action"])
                    .build();
                let w = Rc::downgrade(window);
                logout.connect_clicked(move |button| {
                    let Some(w) = w.upgrade() else { return };
                    let confirm = adw::AlertDialog::new(
                        Some("Log Out of Sync?"),
                        Some("This device stops syncing. Its notes stay here; the other devices keep theirs."),
                    );
                    confirm.add_responses(&[("cancel", "_Cancel"), ("logout", "_Log Out")]);
                    confirm.set_response_appearance("logout", adw::ResponseAppearance::Destructive);
                    let w2 = Rc::downgrade(&w);
                    confirm.connect_response(Some("logout"), move |_, _| {
                        if let Some(w) = w2.upgrade() {
                            w.sync_logout();
                        }
                    });
                    confirm.present(Some(button));
                });
                buttons.append(&logout);
                buttons.append(&sync_now);
            }
            (account, _) => {
                let group = adw::PreferencesGroup::builder()
                    .title(if account.is_some() { "Log In Again" } else { "Sync Your Notes" })
                    .description(
                        "Your notes are encrypted on this device before they leave it – the server cannot read them. \
                         Use the same password on all your devices; it also becomes this device's encryption password.",
                    )
                    .build();
                let server = adw::EntryRow::builder().title("Server").build();
                let username = adw::EntryRow::builder().title("Username").build();
                if let Some(account) = account {
                    server.set_text(&account.server_url);
                    username.set_text(&account.username);
                }
                let password = adw::PasswordEntryRow::builder().title("Password").build();
                group.add(&server);
                group.add(&username);
                group.add(&password);
                content.append(&group);

                let new_group = adw::PreferencesGroup::builder()
                    .title("New Account")
                    .description("Only needed to create an account. If you forget the password, notes cannot be recovered on new devices.")
                    .build();
                let repeat = adw::PasswordEntryRow::builder()
                    .title("Repeat Password")
                    .build();
                let invite = adw::EntryRow::builder()
                    .title("Invite Code (if the server asks for one)")
                    .build();
                new_group.add(&repeat);
                new_group.add(&invite);
                content.append(&new_group);
                content.append(&error);

                let login = gtk::Button::builder()
                    .label("_Log In")
                    .use_underline(true)
                    .css_classes(["suggested-action"])
                    .build();
                let register = gtk::Button::with_mnemonic("_Create Account");
                for widget in [
                    server.upcast_ref::<gtk::Widget>(),
                    username.upcast_ref(),
                    password.upcast_ref(),
                    repeat.upcast_ref(),
                    invite.upcast_ref(),
                    login.upcast_ref(),
                    register.upcast_ref(),
                ] {
                    inputs.push(widget.clone());
                }
                let fields = (server.clone(), username.clone(), password.clone());
                let (w, handle) = (Rc::downgrade(window), this_weak.clone());
                login.connect_clicked(move |_| {
                    let (Some(w), Some(this)) = (
                        w.upgrade(),
                        handle.borrow().as_ref().and_then(|h| h.upgrade()),
                    ) else {
                        return;
                    };
                    let (server, username, password) = &fields;
                    if let Some(problem) = check(&server.text(), &username.text(), &password.text())
                    {
                        return this.show_error(problem);
                    }
                    this.set_busy(true);
                    w.sync_login(&server.text(), &username.text(), &password.text());
                });
                let fields = (server, username, password, repeat, invite);
                let (w, handle) = (Rc::downgrade(window), this_weak.clone());
                register.connect_clicked(move |_| {
                    let (Some(w), Some(this)) = (
                        w.upgrade(),
                        handle.borrow().as_ref().and_then(|h| h.upgrade()),
                    ) else {
                        return;
                    };
                    let (server, username, password, repeat, invite) = &fields;
                    if let Some(problem) = check(&server.text(), &username.text(), &password.text())
                    {
                        return this.show_error(problem);
                    }
                    if password.text().chars().count() < 8 {
                        return this.show_error(
                            "Use a password with at least 8 characters for a new account.",
                        );
                    }
                    if password.text() != repeat.text() {
                        return this.show_error("The passwords do not match.");
                    }
                    this.set_busy(true);
                    let invite = invite.text();
                    w.sync_register(
                        &server.text(),
                        &username.text(),
                        &password.text(),
                        Some(invite.as_str()).filter(|i| !i.trim().is_empty()),
                    );
                });
                buttons.append(&register);
                buttons.append(&login);
            }
        }
        content.append(&buttons);

        let toolbar = adw::ToolbarView::new();
        toolbar.add_top_bar(&adw::HeaderBar::new());
        toolbar.set_content(Some(&content));
        dialog.set_child(Some(&toolbar));
        let this = Rc::new(SyncDialog {
            dialog,
            error,
            spinner,
            inputs,
            status_row,
        });
        *this_weak.borrow_mut() = Some(Rc::downgrade(&this));
        this.dialog.present(Some(&window.window));
        this
    }

    pub fn show_error(&self, message: &str) {
        self.set_busy(false);
        self.error.set_label(message);
        self.error.set_visible(true);
    }

    pub fn set_busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        if busy {
            self.error.set_visible(false);
        }
        for input in &self.inputs {
            input.set_sensitive(!busy);
        }
    }

    pub fn set_status(&self, status: &SyncStatus) {
        if let Some(row) = &self.status_row {
            row.set_subtitle(&status_text(status));
        }
    }
}

fn check(server: &str, username: &str, password: &str) -> Option<&'static str> {
    if server.trim().is_empty() {
        Some("Enter the address of your sync server, e.g. notes.example.org.")
    } else if username.trim().is_empty() {
        Some("Enter a username.")
    } else if password.is_empty() {
        Some("Enter your password.")
    } else {
        None
    }
}
