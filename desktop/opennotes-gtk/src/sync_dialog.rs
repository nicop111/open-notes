//! The sync dialog: set up sync (log in or create an account on a server) or, once set up, show
//! the account and its status with "Sync Now" and "Log Out".

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use opennotes_app::sync::{AccountInfo, DeviceInfo, SyncStatus};

use crate::window::Window;

pub struct SyncDialog {
    pub dialog: adw::Dialog,
    error: gtk::Label,
    spinner: adw::Spinner,
    inputs: Vec<gtk::Widget>,
    status_row: Option<adw::ActionRow>,
    /// The last action was "Create Account" (for the error hint).
    creating: std::cell::Cell<bool>,
    /// The account's devices (only when sync is set up).
    devices: Option<adw::PreferencesGroup>,
    device_rows: std::cell::RefCell<Vec<adw::ActionRow>>,
    window: std::rc::Weak<Window>,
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
        let mut devices = None;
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
                devices = Some(
                    adw::PreferencesGroup::builder()
                        .title("Devices")
                        .description("Removing a device logs it out; its notes stay on it.")
                        .build(),
                );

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
                    .description(
                        "If you forget the password, notes cannot be recovered on new devices.",
                    )
                    .visible(false)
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

                // One mode at a time, one action button: logging in and creating an account must
                // never be confused (a login to a server without the account fails confusingly).
                let login_mode = gtk::ToggleButton::with_mnemonic("_Log in");
                login_mode.set_active(true);
                let create_mode = gtk::ToggleButton::with_mnemonic("_New account");
                create_mode.set_group(Some(&login_mode));
                let modes = gtk::Box::builder()
                    .css_classes(["linked"])
                    .halign(gtk::Align::Center)
                    .homogeneous(true)
                    .build();
                modes.append(&login_mode);
                modes.append(&create_mode);
                content.prepend(&modes);
                let action = gtk::Button::builder()
                    .label("Log In")
                    .css_classes(["suggested-action"])
                    .build();
                {
                    let (action, new_group, error) =
                        (action.clone(), new_group.clone(), error.clone());
                    create_mode.connect_toggled(move |button| {
                        let creating = button.is_active();
                        new_group.set_visible(creating);
                        action.set_label(if creating { "Create Account" } else { "Log In" });
                        error.set_visible(false);
                    });
                }
                for widget in [
                    server.upcast_ref::<gtk::Widget>(),
                    username.upcast_ref(),
                    password.upcast_ref(),
                    repeat.upcast_ref(),
                    invite.upcast_ref(),
                    login_mode.upcast_ref(),
                    create_mode.upcast_ref(),
                    action.upcast_ref(),
                ] {
                    inputs.push(widget.clone());
                }
                // Enter in any field runs the action of the current mode.
                for row in [&server, &username, &invite] {
                    let action = action.clone();
                    row.connect_entry_activated(move |_| action.emit_clicked());
                }
                for row in [&password, &repeat] {
                    let action = action.clone();
                    row.connect_entry_activated(move |_| action.emit_clicked());
                }
                let fields = (server, username, password, repeat, invite, create_mode);
                let (w, handle) = (Rc::downgrade(window), this_weak.clone());
                action.connect_clicked(move |_| {
                    let (Some(w), Some(this)) = (
                        w.upgrade(),
                        handle.borrow().as_ref().and_then(|h| h.upgrade()),
                    ) else {
                        return;
                    };
                    let (server, username, password, repeat, invite, create_mode) = &fields;
                    if let Some(problem) = check(&server.text(), &username.text(), &password.text())
                    {
                        return this.show_error(problem);
                    }
                    if !create_mode.is_active() {
                        this.creating.set(false);
                        this.set_busy(true);
                        return w.sync_login(&server.text(), &username.text(), &password.text());
                    }
                    if password.text().chars().count() < 8 {
                        return this.show_error(
                            "Use a password with at least 8 characters for a new account.",
                        );
                    }
                    if password.text() != repeat.text() {
                        return this.show_error("The passwords do not match.");
                    }
                    this.creating.set(true);
                    this.set_busy(true);
                    let invite = invite.text();
                    w.sync_register(
                        &server.text(),
                        &username.text(),
                        &password.text(),
                        Some(invite.as_str()).filter(|i| !i.trim().is_empty()),
                    );
                });
                buttons.append(&action);
            }
        }
        content.append(&buttons);
        if let Some(group) = &devices {
            content.append(group);
        }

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
            creating: Default::default(),
            devices,
            device_rows: Default::default(),
            window: Rc::downgrade(window),
        });
        this.set_devices(&Ok(Vec::new()));
        *this_weak.borrow_mut() = Some(Rc::downgrade(&this));
        this.dialog.present(Some(&window.window));
        this
    }

    pub fn show_error(&self, message: &str) {
        self.set_busy(false);
        let message = if !self.creating.get() && message == "wrong username or password" {
            "Wrong username or password. No account on this server yet? Choose “New account” above."
                .to_owned()
        } else {
            message.to_owned()
        };
        self.error.set_label(&message);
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

    /// Shows the account's devices, each other device with a button to remove it.
    pub fn set_devices(&self, devices: &Result<Vec<DeviceInfo>, String>) {
        let Some(group) = &self.devices else { return };
        for row in self.device_rows.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let rows: Vec<adw::ActionRow> = match devices {
            Err(e) => vec![
                adw::ActionRow::builder()
                    .title("Could not load the devices")
                    .subtitle(e.as_str())
                    .build(),
            ],
            Ok(list) if list.is_empty() => {
                vec![adw::ActionRow::builder().title("Loading…").build()]
            }
            Ok(list) => {
                let mut list = list.clone();
                list.sort_by_key(|d| (!d.current, -d.last_seen_at));
                list.iter().map(|d| self.device_row(d)).collect()
            }
        };
        for row in rows {
            group.add(&row);
            self.device_rows.borrow_mut().push(row);
        }
    }

    fn device_row(&self, device: &DeviceInfo) -> adw::ActionRow {
        let subtitle = if device.current {
            "This device".to_owned()
        } else {
            let seen = glib::DateTime::from_unix_local(device.last_seen_at / 1000)
                .ok()
                .and_then(|d| d.format("%x %H:%M").ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            format!("Last seen {seen}")
        };
        // Desktop clients call themselves "Open Notes on <host>".
        let icon = if device.name.starts_with("Open Notes on") {
            "computer-symbolic"
        } else {
            "phone-symbolic"
        };
        let row = adw::ActionRow::builder()
            .title(&device.name)
            .subtitle(subtitle)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name(icon));
        if !device.current {
            let remove = gtk::Button::builder()
                .icon_name("list-remove-symbolic")
                .tooltip_text("Remove Device")
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let (id, name, window) = (device.id.clone(), device.name.clone(), self.window.clone());
            remove.connect_clicked(move |button| {
                let confirm = adw::AlertDialog::new(
                    Some(&format!("Remove “{name}”?")),
                    Some("The device is logged out and stops syncing. Its notes stay on it; it can join again with the account password."),
                );
                confirm.add_responses(&[("cancel", "_Cancel"), ("remove", "_Remove")]);
                confirm.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
                let (id, window) = (id.clone(), window.clone());
                confirm.connect_response(Some("remove"), move |_, _| {
                    if let Some(w) = window.upgrade() {
                        w.sync_remove_device(&id);
                    }
                });
                confirm.present(Some(button));
            });
            row.add_suffix(&remove);
        }
        row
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
