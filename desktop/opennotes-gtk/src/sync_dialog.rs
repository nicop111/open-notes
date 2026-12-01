//! The sync dialog (spec/SYNC.md, decision 0011). Without sync: add this device to an account
//! (type the code a synced device shows, show a code for it to type, or use the recovery
//! passphrase) or create an account. With sync: the account and its status, the devices (any
//! device removes the others except the administrator device, which also hands its role on),
//! adding a device, regenerating the
//! passphrase and key, and logging out.
//!
//! Pages live in an `adw::NavigationView`; the worker's answers come in through
//! [`SyncDialog::on_pairing`], [`SyncDialog::show_passphrase`] and friends.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use opennotes_app::opennotes_sync_client::opennotes_sync::protocol::StorageResponse;
use opennotes_app::sync::{AccountInfo, DeviceInfo, PairingCode, PairingEvent, SyncStatus};

use crate::window::Window;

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
        SyncStatus::StorageFull(_) => {
            "Cloud storage is full – new changes stay on this device".into()
        }
        SyncStatus::Offline(_) => "Offline – changes are kept and sent later".into(),
        SyncStatus::LoggedOut => "This device was logged out – add it again".into(),
        SyncStatus::Removed => "This device was removed from sync – its notes stay here".into(),
        SyncStatus::Error(e) => format!("Sync failed: {e}"),
    }
}

/// A size as GNOME shows it, e.g. "1.2 MB".
fn size(bytes: u64) -> String {
    glib::format_size(bytes).to_string()
}

/// "1 file", "37 files".
fn count(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {many}")
    }
}

/// "12 notes · 27 other entries (…)" for the Text row. The server counts every record: also
/// folders, settings, image details and markers of deleted items; older servers don't say how
/// many of them are notes.
fn records_text(records: u64, notes: Option<u64>) -> String {
    match notes {
        Some(notes) => {
            let others = records.saturating_sub(notes);
            let notes = count(notes, "note", "notes");
            if others == 0 {
                notes
            } else {
                format!(
                    "{notes} · {} (folders, settings, deleted items…)",
                    count(others, "other entry", "other entries")
                )
            }
        }
        None => count(records, "note or other entry", "notes and other entries"),
    }
}

#[derive(Clone, Copy)]
enum StorageColor {
    Text,
    Files,
    Free,
}

impl StorageColor {
    fn rgba(self) -> gtk::gdk::RGBA {
        let dark = adw::StyleManager::default().is_dark();
        let hex = match self {
            StorageColor::Text => crate::palette::primary(dark),
            StorageColor::Files => crate::palette::tertiary(dark),
            StorageColor::Free => crate::palette::surface_container_highest(dark),
        };
        gtk::gdk::RGBA::parse(hex).unwrap_or(gtk::gdk::RGBA::BLACK)
    }
}

/// A small dot in a legend row.
fn color_dot(color: StorageColor) -> gtk::Widget {
    let dot = gtk::DrawingArea::builder()
        .content_width(12)
        .content_height(12)
        .valign(gtk::Align::Center)
        .build();
    dot.set_draw_func(move |_, cr, w, h| {
        let c = color.rgba();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 1.0);
        cr.arc(
            w as f64 / 2.0,
            h as f64 / 2.0,
            6.0,
            0.0,
            std::f64::consts::TAU,
        );
        let _ = cr.fill();
    });
    dot.upcast()
}

/// The usage bar: text, then images and files, on a track that stands for the limit (or for
/// the total without a limit). Tiny parts still get a sliver so they can be seen.
fn storage_bar(usage: &StorageResponse) -> gtk::Widget {
    let (text, files) = (usage.used.records as f64, usage.used.blobs as f64);
    let whole = usage
        .limit
        .map_or(text + files, |l| (l as f64).max(text + files))
        .max(1.0);
    let bar = gtk::DrawingArea::builder()
        .content_height(14)
        .hexpand(true)
        .build();
    bar.set_draw_func(move |_, cr, w, h| {
        let (w, h) = (w as f64, h as f64);
        let r = h / 2.0;
        // Rounded track; the parts are clipped to it.
        cr.new_sub_path();
        cr.arc(
            w - r,
            r,
            r,
            -std::f64::consts::FRAC_PI_2,
            std::f64::consts::FRAC_PI_2,
        );
        cr.arc(
            r,
            r,
            r,
            std::f64::consts::FRAC_PI_2,
            3.0 * std::f64::consts::FRAC_PI_2,
        );
        cr.close_path();
        cr.clip();
        let fill = |cr: &gtk::cairo::Context, color: StorageColor, x: f64, width: f64| {
            let c = color.rgba();
            cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 1.0);
            cr.rectangle(x, 0.0, width, h);
            let _ = cr.fill();
        };
        fill(cr, StorageColor::Free, 0.0, w);
        let part = |bytes: f64| {
            if bytes > 0.0 {
                (bytes / whole * w).max(3.0)
            } else {
                0.0
            }
        };
        let text_w = part(text).min(w);
        fill(cr, StorageColor::Text, 0.0, text_w);
        fill(cr, StorageColor::Files, text_w, part(files).min(w - text_w));
    });
    bar.upcast()
}

/// "4:12" for the time left until `expires_at` (Unix ms).
pub fn time_left(expires_at: i64) -> String {
    let now = glib::real_time() / 1000;
    let seconds = ((expires_at - now).max(0) + 999) / 1000;
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

pub struct SyncDialog {
    pub dialog: adw::Dialog,
    nav: adw::NavigationView,
    error: gtk::Label,
    spinner: adw::Spinner,
    inputs: RefCell<Vec<gtk::Widget>>,
    status_row: Option<adw::ActionRow>,
    devices: Option<adw::PreferencesGroup>,
    device_rows: RefCell<Vec<adw::ActionRow>>,
    /// A local group (no server).
    local: Cell<bool>,
    /// "Local Network": the switch and the devices connected directly (decision 0021).
    lan: Option<adw::PreferencesGroup>,
    lan_rows: RefCell<Vec<adw::ActionRow>>,
    /// This device is the admin device (from the last device list).
    admin: Cell<bool>,
    admin_group: Option<adw::PreferencesGroup>,
    admin_rows: RefCell<Vec<adw::ActionRow>>,
    /// "Cloud Storage": usage on the server and the limit (spec/SYNC.md, "Storage and quotas").
    storage: Option<adw::PreferencesGroup>,
    storage_rows: RefCell<Vec<gtk::Widget>>,
    /// The account's other devices (from the last device list).
    others: RefCell<Vec<DeviceInfo>>,
    /// The page showing a pairing code, while one runs.
    pairing: RefCell<Option<PairingPage>>,
    /// The open "Add …?" question, closed when the pairing ends another way.
    confirm: RefCell<Option<adw::AlertDialog>>,
    /// A passphrase is on screen: the dialog must not close until it was confirmed.
    showing_passphrase: Cell<bool>,
    /// Server and username typed on the first page (not signed in).
    fields: Option<(adw::EntryRow, adw::EntryRow)>,
    /// The code shown last (for the tours).
    last_code: RefCell<Option<String>>,
    window: Weak<Window>,
    this: RefCell<Weak<SyncDialog>>,
}

/// How long a LAN code is shown without anyone connecting before the firewall hint appears.
const FIREWALL_HINT_AFTER_MS: i64 = 15_000;

/// The command that allows Open Notes in ufw: the package's profile if installed, else the
/// ports (spec/SYNC.md, "Connection").
fn ufw_command() -> String {
    if std::path::Path::new("/etc/ufw/applications.d/open-notes").exists() {
        "sudo ufw allow \"Open Notes\"".into()
    } else {
        format!(
            "sudo ufw allow {}:{}/tcp && sudo ufw allow 5353/udp",
            opennotes_app::opennotes_sync_client::opennotes_sync::lan::SYNC_PORT,
            opennotes_app::opennotes_sync_client::opennotes_sync::lan::PAIRING_PORT
        )
    }
}

/// Whether ufw is switched on (its config is readable without root).
fn ufw_enabled() -> bool {
    std::fs::read_to_string("/etc/ufw/ufw.conf")
        .is_ok_and(|c| c.lines().any(|l| l.trim() == "ENABLED=yes"))
}

/// "Nothing happens?": the other device can't reach this one, usually because of a firewall.
fn firewall_hint() -> gtk::Box {
    let hint = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .visible(false)
        .margin_top(12)
        .build();
    let ports = format!(
        "TCP {} and {}",
        opennotes_app::opennotes_sync_client::opennotes_sync::lan::SYNC_PORT,
        opennotes_app::opennotes_sync_client::opennotes_sync::lan::PAIRING_PORT
    );
    let text = if ufw_enabled() {
        "Nothing happening? The firewall on this computer (ufw) blocks the other device. Allow \
         Open Notes once – it works on every network:"
            .to_owned()
    } else {
        format!(
            "Nothing happening? Check that both devices are on the same network, and that no \
             firewall on this computer blocks Open Notes ({ports}, and UDP 5353 for finding \
             devices)."
        )
    };
    hint.append(
        &gtk::Label::builder()
            .label(&text)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build(),
    );
    if ufw_enabled() {
        let command = ufw_command();
        let row = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        row.append(
            &gtk::Label::builder()
                .label(&command)
                .selectable(true)
                .wrap(true)
                .css_classes(["monospace"])
                .build(),
        );
        let copy = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .tooltip_text("Copy")
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        copy.connect_clicked(move |button| button.clipboard().set_text(&command));
        row.append(&copy);
        hint.append(&row);
    }
    hint
}

/// A page waiting for the other device, with the code (if this device shows one).
struct PairingPage {
    page: adw::NavigationPage,
    status: gtk::Label,
    countdown: gtk::Label,
    code_box: gtk::Box,
    timer: Option<glib::SourceId>,
    /// LAN codes: shown when nobody connected after a while (a firewall is the usual cause).
    firewall_hint: Option<gtk::Box>,
}

impl Drop for PairingPage {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            timer.remove();
        }
    }
}

fn page(title: &str, content: &impl IsA<gtk::Widget>) -> adw::NavigationPage {
    page_with(title, content, true)
}

/// `closable` = false hides the close button (the passphrase page).
fn page_with(title: &str, content: &impl IsA<gtk::Widget>, closable: bool) -> adw::NavigationPage {
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(
        &adw::HeaderBar::builder()
            .show_end_title_buttons(closable)
            .build(),
    );
    let scroller = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .child(content)
        .build();
    toolbar.set_content(Some(&scroller));
    adw::NavigationPage::builder()
        .title(title)
        .child(&toolbar)
        .build()
}

fn column() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(18)
        .margin_top(12)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .build()
}

fn nav_row(title: &str, subtitle: &str, icon: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    row.add_prefix(&gtk::Image::from_icon_name(icon));
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

fn button(label: &str, suggested: bool) -> gtk::Button {
    let button = gtk::Button::builder()
        .label(label)
        .use_underline(true)
        .halign(gtk::Align::End)
        .build();
    if suggested {
        button.add_css_class("suggested-action");
    }
    button
}

/// A QR code drawn in the palette's darkest and lightest colors, with a quiet zone.
fn qr_widget(payload: &str) -> gtk::Widget {
    let Ok(matrix) =
        opennotes_app::opennotes_sync_client::opennotes_sync::pairing::qr_matrix(payload)
    else {
        return gtk::Label::new(Some("(no QR code)")).upcast();
    };
    let (width, modules) = matrix;
    let area = gtk::DrawingArea::builder()
        .content_width(220)
        .content_height(220)
        .halign(gtk::Align::Center)
        .build();
    let dark =
        gtk::gdk::RGBA::parse(crate::palette::on_surface(false)).unwrap_or(gtk::gdk::RGBA::BLACK);
    let light = gtk::gdk::RGBA::parse(crate::palette::surface_container_lowest(false))
        .unwrap_or(gtk::gdk::RGBA::WHITE);
    area.set_draw_func(move |_, cr, w, h| {
        let quiet = 4.0;
        let cells = width as f64 + 2.0 * quiet;
        let size = (w.min(h) as f64 / cells).floor().max(1.0);
        let offset_x = ((w as f64 - size * cells) / 2.0).floor();
        let offset_y = ((h as f64 - size * cells) / 2.0).floor();
        cr.set_source_rgba(
            light.red().into(),
            light.green().into(),
            light.blue().into(),
            1.0,
        );
        cr.rectangle(offset_x, offset_y, size * cells, size * cells);
        let _ = cr.fill();
        cr.set_source_rgba(
            dark.red().into(),
            dark.green().into(),
            dark.blue().into(),
            1.0,
        );
        for (i, dark) in modules.iter().enumerate() {
            if *dark {
                let (x, y) = ((i % width) as f64 + quiet, (i / width) as f64 + quiet);
                cr.rectangle(offset_x + x * size, offset_y + y * size, size, size);
            }
        }
        let _ = cr.fill();
    });
    area.upcast()
}

impl SyncDialog {
    pub fn present(
        window: &Rc<Window>,
        account: Option<&AccountInfo>,
        status: &SyncStatus,
    ) -> Rc<SyncDialog> {
        let error = gtk::Label::builder()
            .css_classes(["error"])
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        let spinner = adw::Spinner::builder().visible(false).build();
        let nav = adw::NavigationView::new();
        let dialog = adw::Dialog::builder()
            .title("Sync")
            .content_width(480)
            .child(&nav)
            .build();
        let signed_in = account.is_some() && *status != SyncStatus::LoggedOut;
        let content = column();
        let mut status_row = None;
        let mut devices = None;
        let mut admin_group = None;
        let mut storage = None;
        let mut fields = None;
        let mut lan = None;
        if signed_in {
            let account = account.expect("signed in");
            let local = account.is_local();
            let group = adw::PreferencesGroup::builder()
                .title(if local { "Local Group" } else { "Account" })
                .description(if local {
                    "No server: your devices sync directly with each other when they are on the same network. Everything is end-to-end encrypted."
                } else {
                    "Notes are encrypted on this device before they are sent; the server cannot read them."
                })
                .build();
            if !local {
                group.add(
                    &adw::ActionRow::builder()
                        .title(&account.username)
                        .subtitle(&account.server_url)
                        .css_classes(["property"])
                        .build(),
                );
            }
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
                    .description(if local {
                        "Only the administrator device removes devices; the group then gets a new key and passphrase."
                    } else {
                        "Any device can remove the others, except the administrator device – so a lost or stolen device can’t lock you out."
                    })
                    .build(),
            );
            content.append(devices.as_ref().unwrap());
            let group = adw::PreferencesGroup::builder()
                .title("Local Network")
                .description(
                    "Devices on the same network sync directly with each other – fast, and also without the server. Everything stays end-to-end encrypted.\n\n\
                     Firewalls, VPNs and many networks (hotels, guest Wi-Fi, offices) stop devices from reaching each other, so syncing over the local network is unreliable. A server syncs everywhere.",
                )
                .build();
            let switch = adw::SwitchRow::builder()
                .title("Sync Over the Local Network")
                .active(window.lan_enabled())
                .build();
            let weak_window = Rc::downgrade(window);
            switch.connect_active_notify(move |row| {
                if let Some(window) = weak_window.upgrade() {
                    window.set_lan_enabled(row.is_active());
                }
            });
            if !local {
                group.add(&switch);
            }
            content.append(&group);
            lan = Some(group);
            admin_group = Some(adw::PreferencesGroup::builder().title("Security").build());
            if !local {
                storage = Some(
                    adw::PreferencesGroup::builder()
                        .title("Cloud Storage")
                        .description("What this account stores on the server, encrypted.")
                        .build(),
                );
            }
        } else {
            let group = adw::PreferencesGroup::builder()
                .title(if account.is_some() { "Add This Device Again" } else { "Use a Server" })
                .description(
                    "Your notes are encrypted on this device before they leave it – the server cannot read them.",
                )
                .build();
            let server = adw::EntryRow::builder().title("Server").build();
            let username = adw::EntryRow::builder().title("Username").build();
            if let Some(account) = account {
                server.set_text(&account.server_url);
                username.set_text(&account.username);
            }
            group.add(&server);
            group.add(&username);
            content.append(&group);
            content.append(&error);
            fields = Some((server, username));
        }
        let buttons = gtk::Box::builder()
            .spacing(12)
            .halign(gtk::Align::End)
            .build();
        buttons.append(&spinner);

        let this = Rc::new(SyncDialog {
            dialog,
            nav,
            error,
            spinner,
            inputs: RefCell::default(),
            status_row,
            devices,
            device_rows: RefCell::default(),
            lan,
            lan_rows: RefCell::default(),
            local: Cell::new(account.is_some_and(|a| a.is_local())),
            admin: Cell::new(false),
            admin_group,
            admin_rows: RefCell::default(),
            storage,
            storage_rows: RefCell::default(),
            others: RefCell::default(),
            pairing: RefCell::default(),
            confirm: RefCell::default(),
            showing_passphrase: Cell::new(false),
            fields,
            last_code: RefCell::default(),
            window: Rc::downgrade(window),
            this: RefCell::default(),
        });
        *this.this.borrow_mut() = Rc::downgrade(&this);
        if signed_in {
            this.build_signed_in(&content, &buttons);
        } else {
            this.build_join(&content);
        }
        content.append(&buttons);
        this.nav.add(&page("Sync", &content));
        this.set_devices(&Ok(Vec::new()));
        this.set_peers(&window.lan_peers());
        let weak = Rc::downgrade(&this);
        this.nav.connect_popped(move |_, popped| {
            // Leaving a waiting page cancels its pairing.
            let Some(this) = weak.upgrade() else { return };
            let running = this
                .pairing
                .borrow()
                .as_ref()
                .is_some_and(|p| p.page == *popped);
            if running {
                this.pairing.borrow_mut().take();
                this.with_sync(|s| s.cancel_pairing());
                this.set_busy(false);
            }
        });
        let weak = Rc::downgrade(&this);
        this.dialog.connect_closed(move |_| {
            if let Some(this) = weak.upgrade()
                && this.pairing.borrow_mut().take().is_some()
            {
                this.with_sync(|s| s.cancel_pairing());
            }
        });
        this.dialog.present(Some(&window.window));
        this
    }

    fn with_sync(&self, f: impl FnOnce(&opennotes_app::sync::SyncWorker)) {
        if let Some(window) = self.window.upgrade() {
            window.with_sync(f);
        }
    }

    fn weak(&self) -> Weak<SyncDialog> {
        self.this.borrow().clone()
    }

    /// Server and username from the first page, or why they are missing.
    fn server_and_user(&self) -> Option<(String, String)> {
        let (server, username) = self.fields.as_ref()?;
        let (server, username) = (
            server.text().trim().to_owned(),
            username.text().trim().to_owned(),
        );
        if server.is_empty() {
            self.show_error("Enter the address of your sync server, e.g. notes.example.org.");
            None
        } else if username.is_empty() {
            self.show_error("Enter the username of the account.");
            None
        } else {
            self.error.set_visible(false);
            Some((server, username))
        }
    }

    /// First page without sync: ways to add this device, or create an account.
    fn build_join(&self, content: &gtk::Box) {
        // Without a server first: it is the default (decision 0021).
        let local = adw::PreferencesGroup::builder()
            .title("Sync Without a Server")
            .description("Your devices sync directly with each other on the same network, end-to-end encrypted. A server can be added later.")
            .build();
        let create_local = nav_row(
            "Sync My Devices",
            "Start a group with this device",
            "list-add-symbolic",
        );
        let join_local = nav_row(
            "Join a Group – Enter a Code",
            "On a device of the group, open Sync and choose “Add Device”",
            "input-keyboard-symbolic",
        );
        let show_local = nav_row(
            "Join a Group – Show a Code",
            "For a device of the group to scan or type",
            "view-grid-symbolic",
        );
        local.add(&create_local);
        local.add(&join_local);
        local.add(&show_local);
        content.prepend(&local);
        let weak = self.weak();
        create_local.connect_activated(move |_| {
            if let Some(this) = weak.upgrade() {
                this.set_busy(true);
                this.with_sync(|s| s.create_local_group());
            }
        });
        let weak = self.weak();
        join_local.connect_activated(move |_| {
            if let Some(this) = weak.upgrade() {
                this.push_code_entry_for(false, true);
            }
        });
        let weak = self.weak();
        show_local.connect_activated(move |_| {
            if let Some(this) = weak.upgrade() {
                this.push_pairing_page("Show a Code", "Waiting for a device of the group…");
                this.with_sync(|s| s.lan_show_code());
            }
        });

        let add = adw::PreferencesGroup::builder()
            .title("Add This Device to a Server Account")
            .build();
        let enter = nav_row(
            "Enter a Code",
            "Open Sync on a device that already syncs and choose “Add Device”",
            "input-keyboard-symbolic",
        );
        let show = nav_row(
            "Show a Code",
            "For a phone that already syncs to scan or type",
            "view-grid-symbolic",
        );
        let passphrase = nav_row(
            "Use the Recovery Passphrase",
            "If no other device is at hand",
            "dialog-password-symbolic",
        );
        add.add(&enter);
        add.add(&show);
        add.add(&passphrase);
        content.append(&add);
        let create = adw::PreferencesGroup::builder()
            .title("New Account")
            .build();
        let new = nav_row(
            "Create an Account",
            "This device becomes its administrator device",
            "list-add-symbolic",
        );
        create.add(&new);
        content.append(&create);

        let weak = self.weak();
        enter.connect_activated(move |_| {
            if let Some(this) = weak.upgrade()
                && this.server_and_user().is_some()
            {
                this.push_code_entry(false);
            }
        });
        let weak = self.weak();
        show.connect_activated(move |_| {
            if let Some(this) = weak.upgrade()
                && let Some((server, username)) = this.server_and_user()
            {
                this.push_pairing_page("Show a Code", "Waiting for the other device…");
                this.with_sync(|s| s.pair_show_code(&server, &username));
            }
        });
        let weak = self.weak();
        passphrase.connect_activated(move |_| {
            if let Some(this) = weak.upgrade()
                && this.server_and_user().is_some()
            {
                this.push_passphrase_entry(false);
            }
        });
        let weak = self.weak();
        new.connect_activated(move |_| {
            if let Some(this) = weak.upgrade()
                && this.server_and_user().is_some()
            {
                this.push_create();
            }
        });
    }

    /// First page with sync: add a device (below the devices), security, log out.
    fn build_signed_in(&self, content: &gtk::Box, buttons: &gtk::Box) {
        if let Some(devices) = &self.devices {
            devices.add(&self.add_device_row());
        }
        if let Some(group) = &self.admin_group {
            content.append(group);
        }
        // Moving between a local group and a server (decision 0021).
        let server = adw::PreferencesGroup::builder()
            .title("Server")
            .description(if self.local.get() {
                "A server keeps your devices in sync when they are not on the same network. It stores only encrypted data. Only the administrator device can connect one."
            } else {
                "Without the server, your devices sync only when they are on the same network. Only the administrator device can do this."
            })
            .build();
        let row = if self.local.get() {
            nav_row(
                "Use a Server",
                "Connect this group to a sync server",
                "network-server-symbolic",
            )
        } else {
            nav_row(
                "Stop Using the Server",
                "All data on the server is deleted; the devices keep their notes",
                "network-offline-symbolic",
            )
        };
        server.add(&row);
        content.append(&server);
        let weak = self.weak();
        row.connect_activated(move |_| {
            if let Some(this) = weak.upgrade() {
                this.push_server_page();
            }
        });
        if let Some(group) = &self.storage {
            content.append(group);
            self.set_storage(&Err(String::new()));
        }

        let sync_now = gtk::Button::with_mnemonic("_Sync Now");
        let weak = self.weak();
        sync_now.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade()
                && let Some(w) = this.window.upgrade()
            {
                w.sync_now();
            }
        });
        let logout = gtk::Button::builder()
            .label(if self.local.get() {
                "_Leave Group"
            } else {
                "_Log Out"
            })
            .use_underline(true)
            .css_classes(["destructive-action"])
            .build();
        let weak = self.weak();
        logout.connect_clicked(move |button| {
            let Some(this) = weak.upgrade() else { return };
            let local = this.local.get();
            // The administrator device can only leave as the last device (decision 0011).
            if this.admin.get() && !this.others.borrow().is_empty() && !local {
                return this.push_hand_over_page();
            }
            let confirm = adw::AlertDialog::new(
                Some(if local { "Leave the Group?" } else { "Log Out of Sync?" }),
                Some("This device stops syncing. Its notes stay here; the other devices keep theirs."),
            );
            confirm.add_responses(&[("cancel", "_Cancel"), ("logout", "_Log Out")]);
            confirm.set_response_appearance("logout", adw::ResponseAppearance::Destructive);
            let window = this.window.clone();
            confirm.connect_response(Some("logout"), move |_, _| {
                if let Some(w) = window.upgrade() {
                    w.with_sync(|s| s.logout());
                }
            });
            confirm.present(Some(button));
        });
        buttons.append(&logout);
        buttons.append(&sync_now);
    }

    /// Logging out the administrator device while others remain: explains that the role has to
    /// move first and offers each other device ("make it the administrator, then log out").
    fn push_hand_over_page(&self) {
        let content = column();
        let group = adw::PreferencesGroup::builder()
            .title("Hand Over the Administrator Role First")
            .description(
                "This device is the administrator device. It can’t be removed, so it can only log \
                 out as the last device – otherwise nobody could regenerate the passphrase or \
                 protect the account. Choose the device that becomes the administrator; this \
                 device then logs out. Its notes stay here.",
            )
            .build();
        for device in self.others.borrow().iter() {
            let row = nav_row(
                &device.name,
                "Make it the administrator, then log out",
                "security-high-symbolic",
            );
            let (id, name, weak) = (device.id.clone(), device.name.clone(), self.weak());
            row.connect_activated(move |row| {
                let (id, weak) = (id.clone(), weak.clone());
                crate::dialogs::confirm_identity(
                    row,
                    &format!("Make “{name}” the Administrator"),
                    move || {
                        let Some(this) = weak.upgrade() else { return };
                        this.nav.pop();
                        this.set_busy(true);
                        // One worker runs the commands in order: the logout only happens once
                        // the role has moved (otherwise it fails and the error shows).
                        this.with_sync(|s| {
                            s.set_admin(&id);
                            s.logout();
                        });
                    },
                );
            });
            group.add(&row);
        }
        content.append(&group);
        self.nav.push(&page("Log Out", &content));
    }

    /// "Add a Device" as the last entry of the devices list (after a gap): a menu with the ways
    /// to add one, each confirmed with the fingerprint or password first.
    fn add_device_row(&self) -> gtk::ListBox {
        let menu = gtk::gio::Menu::new();
        menu.append(Some("_Show a Code"), Some("add.show"));
        menu.append(Some("_Enter the New Device’s Code"), Some("add.enter"));
        let button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .menu_model(&menu)
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .tooltip_text("Ways to Add a Device")
            .build();
        let row = adw::ActionRow::builder()
            .title("Add a Device")
            .subtitle("Show a code for the new device, or type the code it shows")
            .activatable_widget(&button)
            .build();
        row.add_prefix(&gtk::Image::from_icon_name("list-add-symbolic"));
        row.add_suffix(&button);
        let actions = gtk::gio::SimpleActionGroup::new();
        for (name, show) in [("show", true), ("enter", false)] {
            let action = gtk::gio::SimpleAction::new(name, None);
            let (weak, anchor) = (self.weak(), row.clone());
            action.connect_activate(move |_, _| {
                let weak = weak.clone();
                crate::dialogs::confirm_identity(&anchor, "Add a Device", move || {
                    if let Some(this) = weak.upgrade() {
                        this.start_adding(show);
                    }
                });
            });
            actions.add_action(&action);
        }
        row.insert_action_group("add", Some(&actions));
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .margin_top(18)
            .build();
        list.append(&row);
        list
    }

    /// Shows a code for the new device (`show`) or asks for the code it shows.
    fn start_adding(&self, show: bool) {
        if show {
            self.push_pairing_page("Add a Device", "Waiting for the new device…");
            self.with_sync(|s| s.pair_offer());
        } else {
            self.push_code_entry(true);
        }
    }

    /// For the tours: the confirmation the add-device menu asks for.
    #[doc(hidden)]
    pub fn test_confirm_identity(&self) {
        crate::dialogs::confirm_identity(&self.dialog, "Add a Device", || {});
    }

    /// For the tours (no fingerprint or password there): shows a code to add a device.
    #[doc(hidden)]
    pub fn test_add_device(&self) {
        self.start_adding(true);
    }

    /// The security rows depend on whether this is the admin device.
    fn update_admin_rows(&self) {
        let Some(group) = &self.admin_group else {
            return;
        };
        for row in self.admin_rows.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let row = if self.admin.get() {
            let row = nav_row(
                "Regenerate Passphrase and Key",
                "If the passphrase is lost or someone else may know it",
                "view-refresh-symbolic",
            );
            let weak = self.weak();
            row.connect_activated(move |row| {
                if let Some(this) = weak.upgrade() {
                    this.confirm_regenerate(row);
                }
            });
            row
        } else {
            let row = nav_row(
                "Become the Administrator Device",
                "With the recovery passphrase, e.g. if the administrator device is lost",
                "security-high-symbolic",
            );
            let weak = self.weak();
            row.connect_activated(move |row| {
                let weak = weak.clone();
                crate::dialogs::confirm_identity(
                    row,
                    "Become the Administrator Device",
                    move || {
                        if let Some(this) = weak.upgrade() {
                            this.push_passphrase_entry(true);
                        }
                    },
                );
            });
            row
        };
        group.add(&row);
        self.admin_rows.borrow_mut().push(row);
    }

    fn confirm_regenerate(&self, anchor: &impl IsA<gtk::Widget>) {
        let confirm = adw::AlertDialog::new(
            Some("Regenerate Passphrase and Key?"),
            Some(
                "You get a new recovery passphrase; the old one stops working. Everything on the server is \
                 encrypted again with a new key, which your devices pick up on their own.",
            ),
        );
        confirm.add_responses(&[("cancel", "_Cancel"), ("regenerate", "_Regenerate")]);
        confirm.set_response_appearance("regenerate", adw::ResponseAppearance::Destructive);
        let weak = self.weak();
        let anchor2 = anchor.upcast_ref::<gtk::Widget>().clone();
        confirm.connect_response(Some("regenerate"), move |_, _| {
            let weak = weak.clone();
            crate::dialogs::confirm_identity(
                &anchor2,
                "Regenerate Passphrase and Key",
                move || {
                    if let Some(this) = weak.upgrade() {
                        this.set_busy(true);
                        this.with_sync(|s| s.regenerate());
                    }
                },
            );
        });
        confirm.present(Some(anchor));
    }

    /// Type a pairing code: the one a synced device shows (`signed_in` = false) or the one a new
    /// device shows.
    fn push_code_entry(&self, signed_in: bool) {
        self.push_code_entry_for(signed_in, false);
    }

    /// `lan`: join a local group nearby (decision 0021) instead of a server account.
    fn push_code_entry_for(&self, signed_in: bool, lan: bool) {
        let content = column();
        let group = adw::PreferencesGroup::builder()
            .description(if signed_in {
                "Enter the 8 characters the new device shows under its QR code."
            } else if lan {
                "On a device of the group, open Sync and choose “Add Device”, then type the 8 characters shown under the QR code. Both devices must be on the same network."
            } else {
                "On a device that already syncs, open Sync and choose “Add Device”, then type the 8 characters shown under the QR code."
            })
            .build();
        let code = adw::EntryRow::builder()
            .title("Code, e.g. K7QM-4XPA")
            .build();
        group.add(&code);
        content.append(&group);
        let go = button(if signed_in { "_Continue" } else { "_Join" }, true);
        content.append(&go);
        let page = page("Enter a Code", &content);
        self.nav.push(&page);
        code.grab_focus();
        let weak = self.weak();
        let submit = move |code: &adw::EntryRow| {
            let Some(this) = weak.upgrade() else { return };
            let text = code.text();
            if opennotes_app::opennotes_sync_client::opennotes_sync::pairing::normalize_code(&text)
                .is_none()
            {
                return this.toast("The code has 8 letters and digits, e.g. K7QM-4XPA.");
            }
            if signed_in {
                this.push_pairing_page("Add a Device", "Connecting…");
                this.with_sync(|s| s.pair_accept(&text));
            } else if lan {
                this.push_pairing_page("Join", "Looking for the device on this network…");
                this.with_sync(|s| s.lan_join(&text));
            } else if let Some((server, username)) = this.server_and_user() {
                this.push_pairing_page("Join", "Connecting…");
                this.with_sync(|s| s.pair_join(&server, &username, &text));
            }
        };
        let (submit2, code2) = (submit.clone(), code.clone());
        go.connect_clicked(move |_| submit2(&code2));
        code.connect_entry_activated(move |c| submit(c));
    }

    /// "Use a Server" (local group: server, username, invite, passphrase) or "Stop Using the
    /// Server" (the passphrase).
    fn push_server_page(&self) {
        let connect = self.local.get();
        let content = column();
        content.append(
            &gtk::Label::builder()
                .label(if connect {
                    "The group keeps its key and passphrase: the server gets the notes encrypted, and the other devices of the group join it automatically."
                } else {
                    "This device first fetches everything from the server, then the server deletes all data of the group. The other devices switch to syncing on the local network the next time they reach the server or this device."
                })
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
        let fields = adw::PreferencesGroup::new();
        let server = adw::EntryRow::builder().title("Server").build();
        let username = adw::EntryRow::builder().title("Username").build();
        let invite = adw::EntryRow::builder()
            .title("Invite Code (if the server needs one)")
            .build();
        if connect {
            fields.add(&server);
            fields.add(&username);
            fields.add(&invite);
            content.append(&fields);
        }
        content.append(
            &gtk::Label::builder()
                .label("The group’s recovery passphrase (12 words):")
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
        let text = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::Word)
            .accepts_tab(false)
            .top_margin(10)
            .bottom_margin(10)
            .left_margin(10)
            .right_margin(10)
            .css_classes(["card"])
            .height_request(96)
            .build();
        content.append(&text);
        let go = if connect {
            button("_Connect", true)
        } else {
            let b = button("_Stop Using the Server", false);
            b.add_css_class("destructive-action");
            b
        };
        content.append(&go);
        self.nav.push(&page(
            if connect {
                "Use a Server"
            } else {
                "Stop Using the Server"
            },
            &content,
        ));
        let weak = self.weak();
        go.connect_clicked(move |_| {
            let Some(this) = weak.upgrade() else { return };
            let buffer = text.buffer();
            let words = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            if opennotes_app::opennotes_sync_client::opennotes_sync::keys::Passphrase::parse(&words)
                .is_err()
            {
                return this.toast("Type the 12 words of the passphrase.");
            }
            if connect && (server.text().trim().is_empty() || username.text().trim().is_empty()) {
                return this.toast("Server and username are needed.");
            }
            this.nav.pop();
            this.set_busy(true);
            let invite = invite.text();
            this.with_sync(|s| {
                if connect {
                    let invite = (!invite.trim().is_empty()).then_some(invite.as_str());
                    s.connect_server(&server.text(), &username.text(), invite, &words);
                } else {
                    s.leave_server(Some(&words));
                }
            });
        });
    }

    /// Type the recovery passphrase: to log in (`takeover` = false; a switch can claim the
    /// administrator role right away) or to become the administrator device.
    fn push_passphrase_entry(&self, takeover: bool) {
        let content = column();
        content.append(
            &gtk::Label::builder()
                .label(if takeover {
                    "Type the 12 words of the recovery passphrase to make this the administrator device."
                } else {
                    "Type the 12 words of the account’s recovery passphrase. The first 4 letters of each word are enough."
                })
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
        let text = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::Word)
            .accepts_tab(false)
            .top_margin(10)
            .bottom_margin(10)
            .left_margin(10)
            .right_margin(10)
            .css_classes(["card"])
            .height_request(96)
            .build();
        content.append(&text);
        let error = gtk::Label::builder()
            .css_classes(["error"])
            .wrap(true)
            .xalign(0.0)
            .visible(false)
            .build();
        content.append(&error);
        // Logging in with the passphrase usually means the other devices are gone, the
        // administrator device with them.
        let claim = adw::SwitchRow::builder()
            .title("Make This the Administrator Device")
            .subtitle("For when the administrator device is lost or no longer used")
            .build();
        if !takeover {
            let group = adw::PreferencesGroup::new();
            group.add(&claim);
            content.append(&group);
        }
        let go = button(
            if takeover {
                "_Become Administrator Device"
            } else {
                "_Log In"
            },
            true,
        );
        content.append(&go);
        self.nav.push(&page("Recovery Passphrase", &content));
        text.grab_focus();
        let weak = self.weak();
        go.connect_clicked(move |go| {
            let Some(this) = weak.upgrade() else { return };
            let buffer = text.buffer();
            let words = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false);
            if let Err(e) =
                opennotes_app::opennotes_sync_client::opennotes_sync::keys::Passphrase::parse(
                    &words,
                )
            {
                let message = match e {
                    opennotes_app::opennotes_core::Error::InvalidData(m) => m,
                    other => other.to_string(),
                };
                error.set_label(&message);
                error.set_visible(true);
                return;
            }
            error.set_visible(false);
            go.set_sensitive(false);
            this.nav.pop();
            this.set_busy(true);
            if takeover {
                this.with_sync(|s| s.take_over_admin(&words));
            } else if let Some((server, username)) = this.server_and_user() {
                let claim = claim.is_active();
                this.with_sync(|s| s.login(&server, &username, &words, claim));
            }
        });
    }

    fn push_create(&self) {
        let content = column();
        let group = adw::PreferencesGroup::builder()
            .description(
                "You’ll get a recovery passphrase of 12 words. It is shown only once: write it down. \
                 Other devices join with a code, so you need it only if all your devices are lost.",
            )
            .build();
        let invite = adw::EntryRow::builder()
            .title("Invite Code (if the server asks for one)")
            .build();
        group.add(&invite);
        content.append(&group);
        let go = button("_Create Account", true);
        content.append(&go);
        self.nav.push(&page("New Account", &content));
        let weak = self.weak();
        let create = move |invite: &adw::EntryRow| {
            let Some(this) = weak.upgrade() else { return };
            let Some((server, username)) = this.server_and_user() else {
                return;
            };
            let invite = invite.text();
            this.nav.pop();
            this.set_busy(true);
            this.with_sync(|s| {
                s.register(
                    &server,
                    &username,
                    Some(invite.as_str()).filter(|i| !i.trim().is_empty()),
                )
            });
        };
        let (create2, invite2) = (create.clone(), invite.clone());
        go.connect_clicked(move |_| create2(&invite2));
        invite.connect_entry_activated(move |i| create(i));
    }

    /// A page waiting for the other device; the code appears with [`PairingEvent::Code`].
    fn push_pairing_page(&self, title: &str, status: &str) {
        let content = column();
        let code_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(12)
            .visible(false)
            .build();
        content.append(&code_box);
        let countdown = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .visible(false)
            .build();
        content.append(&countdown);
        let status_label = gtk::Label::builder()
            .label(status)
            .wrap(true)
            .justify(gtk::Justification::Center)
            .build();
        let waiting = gtk::Box::builder()
            .spacing(8)
            .halign(gtk::Align::Center)
            .build();
        waiting.append(&adw::Spinner::new());
        waiting.append(&status_label);
        content.append(&waiting);
        let page = page(title, &content);
        self.nav.push(&page);
        self.set_busy(true);
        *self.pairing.borrow_mut() = Some(PairingPage {
            page,
            status: status_label,
            countdown,
            code_box,
            timer: None,
            firewall_hint: None,
        });
    }

    fn show_code(&self, code: &PairingCode) {
        *self.last_code.borrow_mut() = Some(code.code.clone());
        let mut pairing = self.pairing.borrow_mut();
        let Some(page) = pairing.as_mut() else { return };
        while let Some(child) = page.code_box.first_child() {
            page.code_box.remove(&child);
        }
        page.code_box.append(&qr_widget(&code.qr_payload));
        page.code_box.append(
            &gtk::Label::builder()
                .label(&code.code)
                .selectable(true)
                .css_classes(["pairing-code"])
                .build(),
        );
        page.code_box.append(
            &gtk::Label::builder()
                .label("Scan the QR code with the other device, or type the code there.")
                .wrap(true)
                .justify(gtk::Justification::Center)
                .css_classes(["dim-label"])
                .build(),
        );
        let hint = code.qr_payload.contains("lan=").then(firewall_hint);
        if let Some(hint) = &hint {
            page.code_box.append(hint);
        }
        page.firewall_hint = hint.clone();
        page.code_box.set_visible(true);
        page.countdown.set_visible(true);
        let expires = code.expires_at;
        let (countdown, status) = (page.countdown.clone(), page.status.clone());
        let weak = self.weak();
        let shown_at = glib::real_time() / 1000;
        let initial_status = status.label();
        let tick = move || {
            countdown.set_label(&format!("Valid for {}", time_left(expires)));
            if let Some(hint) = &hint
                && glib::real_time() / 1000 - shown_at > FIREWALL_HINT_AFTER_MS
                && status.label() == initial_status
            {
                hint.set_visible(true);
            }
            if glib::real_time() / 1000 >= expires {
                countdown.set_label("The code has expired.");
                status.set_label("Go back and start again for a new code.");
                if let Some(this) = weak.upgrade() {
                    this.with_sync(|s| s.cancel_pairing());
                }
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        };
        tick();
        if let Some(timer) = page.timer.take() {
            timer.remove();
        }
        page.timer = Some(glib::timeout_add_seconds_local(1, tick));
    }

    /// Answers of a running pairing.
    pub fn on_pairing(&self, event: PairingEvent) {
        match event {
            PairingEvent::Code(code) => self.show_code(&code),
            PairingEvent::Request(name) => {
                if let Some(page) = self.pairing.borrow().as_ref() {
                    page.status.set_label(&format!("“{name}” asks to join…"));
                    if let Some(hint) = &page.firewall_hint {
                        hint.set_visible(false);
                    }
                }
                let confirm = adw::AlertDialog::new(
                    Some(&format!("Add “{name}”?")),
                    Some("It will sync all your notes. Only continue if this is your device."),
                );
                confirm.add_responses(&[("cancel", "_Cancel"), ("add", "_Add Device")]);
                confirm.set_response_appearance("add", adw::ResponseAppearance::Suggested);
                let weak = self.weak();
                confirm.connect_response(None, move |_, response| {
                    if let Some(this) = weak.upgrade() {
                        let approve = response == "add";
                        this.with_sync(|s| s.answer_pairing(approve));
                        if !approve {
                            this.pairing.borrow_mut().take();
                            while this.nav.navigation_stack().n_items() > 1 {
                                this.nav.pop();
                            }
                            this.set_busy(false);
                        }
                    }
                });
                confirm.present(Some(&self.dialog));
                *self.confirm.borrow_mut() = Some(confirm);
            }
            PairingEvent::Done => {
                if let Some(confirm) = self.confirm.borrow_mut().take() {
                    confirm.force_close();
                }
                self.pairing.borrow_mut().take();
                self.set_busy(false);
                // The new side closes with the account event; the signed-in side goes back.
                while self.nav.navigation_stack().n_items() > 1 {
                    self.nav.pop();
                }
                self.toast("The device was added");
            }
            PairingEvent::Failed(message) => {
                if let Some(confirm) = self.confirm.borrow_mut().take() {
                    confirm.force_close();
                }
                self.pairing.borrow_mut().take();
                while self.nav.navigation_stack().n_items() > 1 {
                    self.nav.pop();
                }
                self.show_error(&message);
            }
        }
    }

    pub fn showing_passphrase(&self) -> bool {
        self.showing_passphrase.get()
    }

    /// Shows a recovery passphrase once; the dialog stays until the user confirms saving it.
    pub fn show_passphrase(&self, words: &[String], regenerated: bool) {
        self.set_busy(false);
        self.showing_passphrase.set(true);
        self.dialog.set_can_close(false);
        let content = column();
        content.append(
            &gtk::Label::builder()
                .label(
                    "Write these 12 words down and keep them in a safe place. They are shown only now. \
                     You need them only if all your devices are lost – other devices join with a code.",
                )
                .wrap(true)
                .xalign(0.0)
                .build(),
        );
        if regenerated {
            content.append(
                &gtk::Label::builder()
                    .label("The old passphrase no longer works.")
                    .wrap(true)
                    .xalign(0.0)
                    .css_classes(["dim-label"])
                    .build(),
            );
        }
        let grid = gtk::Grid::builder()
            .column_spacing(24)
            .row_spacing(10)
            .column_homogeneous(true)
            .css_classes(["card"])
            .margin_top(6)
            .build();
        for (i, word) in words.iter().enumerate() {
            let label = gtk::Label::builder()
                .label(format!("{:>2}  {word}", i + 1))
                .xalign(0.0)
                .css_classes(["monospace"])
                .margin_top(if i % 4 == 0 { 14 } else { 0 })
                .margin_bottom(if i % 4 == 3 { 14 } else { 0 })
                .margin_start(16)
                .build();
            grid.attach(&label, (i / 4) as i32, (i % 4) as i32, 1, 1);
        }
        content.append(&grid);
        let copy = gtk::Button::builder()
            .label("_Copy")
            .use_underline(true)
            .halign(gtk::Align::Start)
            .build();
        let text = words.join(" ");
        copy.connect_clicked(move |button| {
            button.clipboard().set_text(&text);
            button.set_label("Copied");
        });
        content.append(&copy);
        let saved = gtk::CheckButton::with_mnemonic("I have _saved my passphrase in a safe place");
        content.append(&saved);
        let done = button("_Done", true);
        done.set_sensitive(false);
        saved.connect_toggled({
            let done = done.clone();
            move |check| done.set_sensitive(check.is_active())
        });
        content.append(&done);
        let page = page_with("Recovery Passphrase", &content, false);
        page.set_can_pop(false);
        self.nav.push(&page);
        let weak = self.weak();
        done.connect_clicked(move |_| {
            if let Some(this) = weak.upgrade() {
                this.showing_passphrase.set(false);
                this.dialog.set_can_close(true);
                this.dialog.close();
            }
        });
    }

    fn toast(&self, message: &str) {
        if let Some(w) = self.window.upgrade() {
            w.toast(message);
        }
    }

    pub fn show_error(&self, message: &str) {
        self.set_busy(false);
        let message = if message == "wrong username or passphrase" {
            "Wrong username or passphrase.".to_owned()
        } else {
            let mut message = message.to_owned();
            if let Some(first) = message.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            message
        };
        self.error.set_label(&message);
        self.error.set_visible(true);
    }

    pub fn set_busy(&self, busy: bool) {
        self.spinner.set_visible(busy);
        if busy {
            self.error.set_visible(false);
        }
        for input in self.inputs.borrow().iter() {
            input.set_sensitive(!busy);
        }
    }

    /// Shows the account's devices; every other device but the administrator device gets a menu
    /// (remove; on the administrator device also hand over the role and remove and regenerate).
    /// Shows the account's storage: a bar of text and images/files against the limit (or the
    /// total without one) and a legend with the sizes. `Err("")` = still loading.
    pub fn set_storage(&self, usage: &Result<StorageResponse, String>) {
        let Some(group) = &self.storage else { return };
        for row in self.storage_rows.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let mut rows: Vec<gtk::Widget> = Vec::new();
        match usage {
            Err(e) if e.is_empty() => {
                rows.push(adw::ActionRow::builder().title("Loading…").build().upcast());
            }
            Err(e) => rows.push(
                adw::ActionRow::builder()
                    .title("Could not load the storage")
                    .subtitle(e.as_str())
                    .build()
                    .upcast(),
            ),
            Ok(usage) => {
                let used = usage.used.total();
                let headline = match usage.limit {
                    Some(limit) => format!("{} of {} used", size(used), size(limit)),
                    None => format!("{} used · no limit", size(used)),
                };
                let full = usage.limit.is_some_and(|limit| used >= limit);
                let summary = gtk::Box::builder()
                    .orientation(gtk::Orientation::Vertical)
                    .spacing(10)
                    .margin_top(12)
                    .margin_bottom(12)
                    .margin_start(12)
                    .margin_end(12)
                    .build();
                summary.append(
                    &gtk::Label::builder()
                        .label(&headline)
                        .xalign(0.0)
                        .css_classes(["heading"])
                        .build(),
                );
                summary.append(&storage_bar(usage));
                if full {
                    summary.append(
                        &gtk::Label::builder()
                            .label("The storage is full: new changes stay on this device until you delete something or the limit is raised.")
                            .wrap(true)
                            .xalign(0.0)
                            .css_classes(["error", "caption"])
                            .build(),
                    );
                }
                let row = adw::PreferencesRow::builder()
                    .activatable(false)
                    .child(&summary)
                    .build();
                rows.push(row.upcast());
                let legend = |title: &str, subtitle: String, bytes: u64, color: StorageColor| {
                    let row = adw::ActionRow::builder()
                        .title(title)
                        .subtitle(subtitle)
                        .build();
                    row.add_prefix(&color_dot(color));
                    row.add_suffix(
                        &gtk::Label::builder()
                            .label(size(bytes))
                            .css_classes(["dim-label", "numeric"])
                            .build(),
                    );
                    row.upcast::<gtk::Widget>()
                };
                rows.push(legend(
                    "Text",
                    records_text(usage.count.records, usage.count.notes),
                    usage.used.records,
                    StorageColor::Text,
                ));
                rows.push(legend(
                    "Images and Files",
                    count(usage.count.blobs, "file", "files"),
                    usage.used.blobs,
                    StorageColor::Files,
                ));
                if let Some(limit) = usage.limit {
                    rows.push(legend(
                        "Free",
                        "Left on the server for this account".into(),
                        limit.saturating_sub(used),
                        StorageColor::Free,
                    ));
                }
            }
        }
        for row in rows {
            group.add(&row);
            self.storage_rows.borrow_mut().push(row);
        }
    }

    /// Scrolls the visible page to its end (for tests).
    #[doc(hidden)]
    pub fn test_scroll_to_end(&self) {
        let mut stack = vec![self.nav.clone().upcast::<gtk::Widget>()];
        while let Some(w) = stack.pop() {
            if let Ok(scroller) = w.clone().downcast::<gtk::ScrolledWindow>()
                && scroller.is_mapped()
            {
                let adjustment = scroller.vadjustment();
                adjustment.set_value(adjustment.upper());
                return;
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                stack.push(c);
            }
        }
    }

    /// The devices connected over the local network.
    pub fn set_peers(&self, peers: &[opennotes_app::sync::PeerInfo]) {
        let Some(group) = &self.lan else { return };
        for row in self.lan_rows.borrow_mut().drain(..) {
            group.remove(&row);
        }
        let rows: Vec<adw::ActionRow> = if peers.is_empty() {
            vec![
                adw::ActionRow::builder()
                    .title("No other devices found on this network")
                    .subtitle("Some networks (hotels, guest WiFi, many offices) don’t let devices see each other – a phone hotspot or the server work there.")
                    .build(),
            ]
        } else {
            peers
                .iter()
                .map(|peer| {
                    let row = adw::ActionRow::builder()
                        .title(&peer.name)
                        .subtitle("Connected – syncing directly")
                        .build();
                    let icon = if peer.name.starts_with("Open Notes on") {
                        "computer-symbolic"
                    } else {
                        "phone-symbolic"
                    };
                    row.add_prefix(&gtk::Image::from_icon_name(icon));
                    row
                })
                .collect()
        };
        for row in rows {
            group.add(&row);
            self.lan_rows.borrow_mut().push(row);
        }
    }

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
                self.admin.set(list.iter().any(|d| d.current && d.admin));
                *self.others.borrow_mut() = list.iter().filter(|d| !d.current).cloned().collect();
                self.update_admin_rows();
                let mut list = list.clone();
                list.sort_by_key(|d| (!d.current, !d.admin, -d.last_seen_at));
                list.iter().map(|d| self.device_row(d)).collect()
            }
        };
        for row in rows {
            group.add(&row);
            self.device_rows.borrow_mut().push(row);
        }
        self.set_busy(false);
    }

    fn device_row(&self, device: &DeviceInfo) -> adw::ActionRow {
        let mut subtitle = if device.current {
            "This device".to_owned()
        } else if device.last_seen_at == 0 {
            // A local group knows no "last seen" (no server).
            "Device of the group".to_owned()
        } else {
            let seen = glib::DateTime::from_unix_local(device.last_seen_at / 1000)
                .ok()
                .and_then(|d| d.format("%x %H:%M").ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            format!("Last seen {seen}")
        };
        if device.admin {
            subtitle.push_str(" · Administrator device");
        }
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
        if device.admin {
            let badge = gtk::Image::from_icon_name("security-high-symbolic");
            badge.set_tooltip_text(Some("Administrator device"));
            row.add_suffix(&badge);
        }
        if !device.current && !device.admin {
            let is_admin = self.admin.get();
            let menu = gtk::gio::Menu::new();
            if is_admin {
                menu.append(Some("Make Administrator Device"), Some("device.admin"));
            }
            menu.append(Some("Remove…"), Some("device.remove"));
            let more = gtk::MenuButton::builder()
                .icon_name("view-more-symbolic")
                .menu_model(&menu)
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .tooltip_text("Device Options")
                .build();
            let actions = gtk::gio::SimpleActionGroup::new();
            let admin = gtk::gio::SimpleAction::new("admin", None);
            let (id, name, weak) = (device.id.clone(), device.name.clone(), self.weak());
            admin.connect_activate({
                let (id, weak, name, more) = (id.clone(), weak.clone(), name.clone(), more.clone());
                move |_, _| {
                    let Some(this) = weak.upgrade() else { return };
                    let confirm = adw::AlertDialog::new(
                        Some(&format!("Make “{name}” the Administrator Device?")),
                        Some("The administrator device can’t be removed, and only it can regenerate the passphrase. This device can take the role back with the passphrase."),
                    );
                    confirm.add_responses(&[("cancel", "_Cancel"), ("admin", "_Make Administrator")]);
                    let (id, weak, anchor) = (id.clone(), Rc::downgrade(&this), more.clone());
                    confirm.connect_response(Some("admin"), move |_, _| {
                        let (id, weak) = (id.clone(), weak.clone());
                        crate::dialogs::confirm_identity(&anchor, "Hand Over the Administrator Role", move || {
                            if let Some(this) = weak.upgrade() {
                                this.set_busy(true);
                                this.with_sync(|s| s.set_admin(&id));
                            }
                        });
                    });
                    confirm.present(Some(&more));
                }
            });
            let remove = gtk::gio::SimpleAction::new("remove", None);
            remove.connect_activate({
                let more = more.clone();
                move |_, _| {
                    let Some(this) = weak.upgrade() else { return };
                    let confirm = adw::AlertDialog::new(
                        Some(&format!("Remove “{name}”?")),
                        Some(if is_admin {
                            "It stops syncing; its notes stay on it. If it may have been lost or stolen, also \
                             regenerate the passphrase and key so it can’t read what is on the server."
                        } else {
                            "It stops syncing; its notes stay on it. If it may have been lost or stolen, also \
                             regenerate the passphrase and key on the administrator device."
                        }),
                    );
                    confirm.add_responses(&[("cancel", "_Cancel"), ("remove", "_Remove")]);
                    confirm.set_response_appearance("remove", adw::ResponseAppearance::Destructive);
                    if is_admin {
                        confirm.add_response("both", "Remove and _Regenerate");
                        confirm.set_response_appearance("both", adw::ResponseAppearance::Destructive);
                    }
                    let (id, weak, anchor) = (id.clone(), Rc::downgrade(&this), more.clone());
                    let name = name.clone();
                    confirm.connect_response(None, move |_, response| {
                        if response == "cancel" {
                            return;
                        }
                        let both = response == "both";
                        let title = if both {
                            "Remove and Regenerate".to_owned()
                        } else {
                            format!("Remove “{name}”")
                        };
                        let (id, weak) = (id.clone(), weak.clone());
                        crate::dialogs::confirm_identity(&anchor, &title, move || {
                            let Some(this) = weak.upgrade() else { return };
                            this.set_busy(true);
                            this.with_sync(|s| {
                                s.remove_device(&id);
                                if both {
                                    s.regenerate();
                                }
                            });
                        });
                    });
                    confirm.present(Some(&more));
                }
            });
            if is_admin {
                actions.add_action(&admin);
            }
            actions.add_action(&remove);
            more.insert_action_group("device", Some(&actions));
            row.add_suffix(&more);
        }
        row
    }

    /// For the tours: types server and username (if given) and activates the row titled `row`
    /// on the visible page.
    #[doc(hidden)]
    pub fn test_activate(&self, server: Option<(&str, &str)>, row: &str) {
        if let (Some((url, user)), Some((s, u))) = (server, &self.fields) {
            s.set_text(url);
            u.set_text(user);
        }
        fn find(widget: &gtk::Widget, title: &str) -> Option<adw::ActionRow> {
            let mut child = widget.first_child();
            while let Some(c) = child {
                if let Some(row) = c.downcast_ref::<adw::ActionRow>()
                    && row.title() == title
                {
                    return Some(row.clone());
                }
                if let Some(found) = find(&c, title) {
                    return Some(found);
                }
                child = c.next_sibling();
            }
            None
        }
        if let Some(page) = self.nav.visible_page()
            && let Some(row) = find(page.upcast_ref(), row)
        {
            row.emit_activate();
        }
    }

    /// For the tours: the pairing code on screen.
    #[doc(hidden)]
    pub fn test_code(&self) -> Option<String> {
        self.last_code.borrow().clone()
    }

    pub fn set_status(&self, status: &SyncStatus) {
        if let Some(row) = &self.status_row {
            row.set_subtitle(&status_text(status));
        }
    }
}
