//! The settings dialog, laid out like the Android app's settings screen: appearance, notes,
//! clipboard, sync, backup and about (with what is encrypted where).
//!
//! Every preference is a stateful window action (`win.theme`, `win.zoom`, `win.start-with-title`,
//! `win.sort-checked`, `win.subfolder-notes`, `win.clip-lifetime`); the rows read and change
//! those, so menus, shortcuts and this dialog always agree. [`SettingsDialog::refresh`] puts
//! changes made elsewhere (another device, Ctrl+plus, sync status) back into the rows.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use opennotes_app::opennotes_core::CURRENT_VERSION;

use crate::clipboard::LIFETIMES;
use crate::window::Window;

const THEMES: [(&str, &str); 3] = [
    ("system", "Follow System"),
    ("light", "Light"),
    ("dark", "Dark"),
];
const TEXT_SIZES: [(&str, &str); 4] = [
    ("100", "Small"),
    ("125", "Normal"),
    ("150", "Large"),
    ("175", "Larger"),
];
const SYNC_OFF: &str = "Keep your notes in sync with your other devices – end-to-end encrypted";

pub struct SettingsDialog {
    pub dialog: adw::PreferencesDialog,
    theme: adw::ComboRow,
    text_size: adw::ComboRow,
    start_with_title: adw::SwitchRow,
    sort_checked: adw::SwitchRow,
    subfolder_notes: adw::SwitchRow,
    clip_lifetime: adw::ComboRow,
    sync: adw::ActionRow,
    /// Set while [`SettingsDialog::refresh`] writes into the rows (no actions then).
    updating: Cell<bool>,
}

fn combo(title: &str, labels: impl IntoIterator<Item = &'static str>) -> adw::ComboRow {
    let labels: Vec<&str> = labels.into_iter().collect();
    adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .build()
}

fn switch(title: &str, subtitle: &str) -> adw::SwitchRow {
    adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .build()
}

fn nav_row(title: &str, subtitle: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(subtitle)
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    row
}

/// A row with an icon and a longer explanation (the encryption notes).
fn info_row(icon: &str, title: &str, text: &str) -> adw::ActionRow {
    let row = adw::ActionRow::builder()
        .title(title)
        .subtitle(text)
        .subtitle_lines(0)
        .css_classes(["property-wrap"])
        .build();
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class("accent");
    image.set_valign(gtk::Align::Start);
    image.set_margin_top(14);
    row.add_prefix(&image);
    row
}

fn action_state(window: &Window, name: &str) -> Option<glib::Variant> {
    window.window.action_state(name)
}

fn bool_state(window: &Window, name: &str) -> bool {
    action_state(window, name)
        .and_then(|v| v.get::<bool>())
        .unwrap_or(false)
}

fn string_state(window: &Window, name: &str) -> String {
    action_state(window, name)
        .and_then(|v| v.str().map(str::to_owned))
        .unwrap_or_default()
}

impl SettingsDialog {
    pub fn present(window: &Rc<Window>) -> Rc<SettingsDialog> {
        let page = adw::PreferencesPage::new();

        let appearance = adw::PreferencesGroup::builder().title("Appearance").build();
        let theme = combo("Style", THEMES.map(|(_, label)| label));
        let text_size = combo("Text Size", TEXT_SIZES.map(|(_, label)| label));
        text_size.set_subtitle("Ctrl+plus, Ctrl+minus or Ctrl+scroll in a note");
        appearance.add(&theme);
        appearance.add(&text_size);
        page.add(&appearance);

        // The synced settings record: these follow the user to every device.
        let notes = adw::PreferencesGroup::builder()
            .title("Notes")
            .description("Shared with your other devices")
            .build();
        let start_with_title = switch(
            "New Notes Start With a Title",
            "The first line of a new note uses the Title style",
        );
        let sort_checked = switch(
            "Sort Checked Items",
            "Move checked items to the bottom of a checklist",
        );
        let subfolder_notes = switch(
            "Show Notes of Subfolders",
            "A folder also lists the notes of its subfolders",
        );
        notes.add(&start_with_title);
        notes.add(&sort_checked);
        notes.add(&subfolder_notes);
        page.add(&notes);

        let clipboard = adw::PreferencesGroup::builder().title("Clipboard").build();
        let clip_lifetime = combo("Keep Snippets For", LIFETIMES.map(|(_, label)| label));
        clip_lifetime.set_subtitle("Then they are deleted on all devices and the server");
        clipboard.add(&clip_lifetime);
        page.add(&clipboard);

        let sync_group = adw::PreferencesGroup::builder().title("Sync").build();
        let sync = nav_row("Sync", SYNC_OFF);
        sync_group.add(&sync);
        page.add(&sync_group);

        let backup = adw::PreferencesGroup::builder().title("Backup").build();
        let export = nav_row(
            "Export All Notes",
            "Save folders, notes and attachments, encrypted or as a plain .zip",
        );
        let import = nav_row(
            "Import Backup",
            "Merge notes from an Open Notes backup; newer versions win",
        );
        let import_note = nav_row("Import Shared Note", "Add a note from an .opennote file");
        backup.add(&export);
        backup.add(&import);
        backup.add(&import_note);
        page.add(&backup);

        let about = adw::PreferencesGroup::builder().title("About").build();
        let about_row = nav_row(
            "Open Notes",
            &format!(
                "Version {} · note format v{}",
                env!("CARGO_PKG_VERSION"),
                CURRENT_VERSION
            ),
        );
        about.add(&about_row);
        about.add(&info_row(
            "channel-secure-symbolic",
            "Your Notes Are Encrypted",
            "Notes, folders, the search index and all attachments are stored encrypted on this \
             computer (AES-256). The key is kept in your system keyring, so the app opens \
             without a password.",
        ));
        about.add(&info_row(
            "emblem-synchronizing-symbolic",
            "Sync Is End-to-End Encrypted",
            "Notes, folders, attachments, clipboard snippets and settings are encrypted on this \
             computer (AES-256) before they are sent, with an account key only your devices \
             have. The server stores ciphertext; it never sees note content, folder names, tags \
             or file names – only your username, device names, sizes and timing. New devices get \
             the key through a one-time pairing code or your recovery passphrase, which never \
             leaves you. Lose all devices and the passphrase, and nobody – not even the \
             server's operator – can read the notes.",
        ));
        page.add(&about);

        let dialog = adw::PreferencesDialog::builder()
            .title("Settings")
            .content_width(560)
            .search_enabled(false)
            .build();
        dialog.add(&page);

        let this = Rc::new(SettingsDialog {
            dialog,
            theme,
            text_size,
            start_with_title,
            sort_checked,
            subfolder_notes,
            clip_lifetime,
            sync,
            updating: Cell::new(false),
        });
        this.refresh(window);
        this.connect(window, [export, import, import_note, about_row]);
        this.dialog.present(Some(&window.window));
        this
    }

    fn connect(
        self: &Rc<Self>,
        window: &Rc<Window>,
        [export, import, import_note, about]: [adw::ActionRow; 4],
    ) {
        let weak = Rc::downgrade(self);
        let window_weak = Rc::downgrade(window);
        let change = move |name: &'static str, value: glib::Variant| {
            let (Some(this), Some(window)) = (weak.upgrade(), window_weak.upgrade()) else {
                return;
            };
            if !this.updating.get() {
                window.window.change_action_state(name, &value);
            }
        };
        let choose = |row: &adw::ComboRow, name: &'static str, values: Vec<String>| {
            let change = change.clone();
            row.connect_selected_notify(move |row| {
                if let Some(value) = values.get(row.selected() as usize) {
                    change(name, value.to_variant());
                }
            });
        };
        choose(
            &self.theme,
            "theme",
            THEMES.map(|(v, _)| v.to_owned()).to_vec(),
        );
        choose(
            &self.text_size,
            "zoom",
            TEXT_SIZES.map(|(v, _)| v.to_owned()).to_vec(),
        );
        choose(
            &self.clip_lifetime,
            "clip-lifetime",
            LIFETIMES.map(|(m, _)| m.to_string()).to_vec(),
        );
        for (row, name) in [
            (&self.start_with_title, "start-with-title"),
            (&self.sort_checked, "sort-checked"),
            (&self.subfolder_notes, "subfolder-notes"),
        ] {
            let change = change.clone();
            row.connect_active_notify(move |row| change(name, row.is_active().to_variant()));
        }

        let window_weak: Weak<Window> = Rc::downgrade(window);
        self.sync.connect_activated(move |_| {
            if let Some(window) = window_weak.upgrade() {
                window.show_sync_dialog();
            }
        });
        for (row, action) in [
            (export, "win.export-backup"),
            (import, "win.import-backup"),
            (import_note, "win.import-note"),
            (about, "app.about"),
        ] {
            let window_weak = Rc::downgrade(window);
            row.connect_activated(move |_| {
                if let Some(window) = window_weak.upgrade() {
                    let _ = WidgetExt::activate_action(&window.window, action, None);
                }
            });
        }
    }

    /// Puts the current values into the rows.
    pub fn refresh(&self, window: &Window) {
        self.updating.set(true);
        let select = |row: &adw::ComboRow, value: &str, values: &[String]| {
            if let Some(i) = values.iter().position(|v| v == value) {
                row.set_selected(i as u32);
            }
        };
        select(
            &self.theme,
            &string_state(window, "theme"),
            &THEMES.map(|(v, _)| v.to_owned()),
        );
        select(
            &self.text_size,
            &string_state(window, "zoom"),
            &TEXT_SIZES.map(|(v, _)| v.to_owned()),
        );
        select(
            &self.clip_lifetime,
            &string_state(window, "clip-lifetime"),
            &LIFETIMES.map(|(m, _)| m.to_string()),
        );
        self.start_with_title
            .set_active(bool_state(window, "start-with-title"));
        self.sort_checked
            .set_active(bool_state(window, "sort-checked"));
        self.subfolder_notes
            .set_active(bool_state(window, "subfolder-notes"));
        self.sync
            .set_subtitle(&window.sync_summary().unwrap_or_else(|| SYNC_OFF.into()));
        self.updating.set(false);
    }
}
