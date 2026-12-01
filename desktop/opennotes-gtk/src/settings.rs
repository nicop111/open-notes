//! The settings dialog, laid out like the Android app's settings screen: appearance, notes,
//! clipboard, sync, backup and about (with what is encrypted where).
//!
//! Every preference is a stateful window action (`win.theme`, `win.color-theme`, `win.zoom`,
//! `win.start-with-title`, `win.sort-checked`, `win.clean-links`, `win.subfolder-notes`,
//! `win.clip-lifetime`); the rows
//! read and change those, so menus, shortcuts and this dialog always agree. [`SettingsDialog::refresh`] puts
//! changes made elsewhere (another device, Ctrl+plus, sync status) back into the rows.

use std::cell::Cell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::glib;
use opennotes_app::opennotes_core::CURRENT_VERSION;

use crate::clipboard::{LIFETIMES, lifetime_label};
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
/// What is encrypted locally (same wording as on Android).
const LOCAL_PRIVACY: &str = "Everything you keep in Open Notes – notes, folders, attachments, \
clipboard snippets and the search index – is encrypted with AES-256 before it is written to \
this computer’s disk. Nothing is ever stored in readable form.

The key is kept in your system keyring, which your login unlocks, so the app opens without a \
password of its own. Only exports you make yourself – Markdown files, plain backups or shared \
notes – leave the app unencrypted.";

/// What sync encrypts and what the server can see (same wording as on Android).
/// Where the app's source code lives (Settings → About).
const SOURCE_URL: &str = "https://github.com/nicop111/open-notes";

const SYNC_PRIVACY: &str = "With sync, everything is encrypted on your device before it is sent \
– notes, folders, attachments, clipboard snippets and settings. The key exists only on your \
devices; the server stores data it cannot read. Nobody but you can see your notes – not even \
the administrator of the server.

The server sees only what it needs to pass data on: your username, the names of your devices, \
how much is stored and when something changes. It never sees the text of a note, folder names, \
tags or file names.

A new device gets the key from one of your devices through a one-time pairing code, or from \
your recovery passphrase, which no device and no server ever stores. If you lose all your \
devices and the passphrase, nobody can read your notes any more – not even the server’s \
administrator.";

const SYNC_OFF: &str = "Keep your notes in sync with your other devices – end-to-end encrypted";

pub struct SettingsDialog {
    pub dialog: adw::PreferencesDialog,
    theme: adw::ComboRow,
    /// One round button per color theme of design/palette.json, in its order.
    colors: Vec<gtk::ToggleButton>,
    color_row: adw::ActionRow,
    text_size: adw::ComboRow,
    start_with_title: adw::SwitchRow,
    sort_checked: adw::SwitchRow,
    clean_links: adw::SwitchRow,
    subfolder_notes: adw::SwitchRow,
    clip_lifetime: adw::ComboRow,
    sync: adw::ActionRow,
    /// The foldable encryption notes (local, sync).
    privacy: [adw::ExpanderRow; 2],
    /// Updates (decision 0023): the daily check, and what it found with a button.
    update_check: adw::SwitchRow,
    update_status: adw::ActionRow,
    update_button: gtk::Button,
    /// Set while [`SettingsDialog::refresh`] writes into the rows (no actions then).
    updating: Cell<bool>,
}

fn combo<S: AsRef<str>>(title: &str, labels: impl IntoIterator<Item = S>) -> adw::ComboRow {
    let labels: Vec<S> = labels.into_iter().collect();
    let labels: Vec<&str> = labels.iter().map(AsRef::as_ref).collect();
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

/// A row with an icon and a short summary that unfolds into a longer explanation (the
/// encryption notes).
fn info_row(icon: &str, title: &str, summary: &str, text: &str) -> adw::ExpanderRow {
    let row = adw::ExpanderRow::builder()
        .title(title)
        .subtitle(summary)
        .subtitle_lines(0)
        .build();
    let image = gtk::Image::from_icon_name(icon);
    image.add_css_class("accent");
    row.add_prefix(&image);
    let label = gtk::Label::builder()
        .label(text)
        .wrap(true)
        .xalign(0.0)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .build();
    row.add_row(&label);
    row
}

/// The color themes as round swatches (like GNOME's accent colors); the generated palette CSS
/// paints them (`theme-swatch theme-<id>`).
fn color_row() -> (adw::ActionRow, Vec<gtk::ToggleButton>) {
    let row = adw::ActionRow::builder().title("Color").build();
    let swatches = gtk::Box::builder()
        .spacing(10)
        .valign(gtk::Align::Center)
        .build();
    let mut buttons: Vec<gtk::ToggleButton> = Vec::new();
    for theme in crate::palette::THEMES {
        let button = gtk::ToggleButton::builder()
            .tooltip_text(theme.name)
            .valign(gtk::Align::Center)
            .css_classes(["theme-swatch", &format!("theme-{}", theme.id)])
            .build();
        button.update_property(&[gtk::accessible::Property::Label(theme.name)]);
        if let Some(first) = buttons.first() {
            button.set_group(Some(first));
        }
        swatches.append(&button);
        buttons.push(button);
    }
    row.add_suffix(&swatches);
    (row, buttons)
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

/// Keyboard shortcuts by group: what, and the accelerators (GTK syntax, shown as keycaps) or
/// a description of the gesture.
const SHORTCUTS: &[(&str, &[(&str, Keys)])] = &[
    (
        "General",
        &[
            ("New note", Keys::Accel("<Control>n")),
            ("New folder", Keys::Accel("<Control><Shift>n")),
            ("Search all notes", Keys::Accel("<Control><Shift>f")),
            (
                "Find in note – outside a note it searches all notes",
                Keys::Accel("<Control>f"),
            ),
            ("Settings", Keys::Accel("<Control>comma")),
            ("Close window", Keys::Accel("<Control>w")),
            ("Quit", Keys::Accel("<Control>q")),
        ],
    ),
    (
        "Search",
        &[
            (
                "Next hit – through the note, then the next note",
                Keys::Accel("Return Tab F3 <Control>g"),
            ),
            (
                "Previous hit",
                Keys::Accel("<Shift>Return <Shift>Tab <Shift>F3 <Control><Shift>g"),
            ),
            ("Close the search", Keys::Accel("Escape")),
        ],
    ),
    (
        "Notes List",
        &[
            ("Open the next or previous note", Keys::Accel("Down Up")),
            ("Select more notes", Keys::Text("Ctrl / Shift + click")),
            (
                "Move the selected notes to Recently Deleted",
                Keys::Accel("Delete"),
            ),
        ],
    ),
    (
        "Note",
        &[
            ("Full-window note", Keys::Accel("F11 <Control><Shift>e")),
            ("Undo", Keys::Accel("<Control>z")),
            ("Redo", Keys::Accel("<Control><Shift>z <Control>y")),
            ("Bold", Keys::Accel("<Control>b")),
            ("Italic", Keys::Accel("<Control>i")),
            ("Underline", Keys::Accel("<Control>u")),
            ("Link", Keys::Accel("<Control>k")),
            ("Formula", Keys::Accel("<Control>m")),
            (
                "Move a list item up or down",
                Keys::Accel("<Alt>Up <Alt>Down"),
            ),
            (
                "Text size",
                Keys::Accel("<Control>plus <Control>minus <Control>0"),
            ),
        ],
    ),
    (
        "Clipboard",
        &[(
            "Pin what the system clipboard holds",
            Keys::Accel("<Control>v"),
        )],
    ),
];

#[derive(Clone, Copy)]
enum Keys {
    Accel(&'static str),
    Text(&'static str),
}

/// Settings → Shortcuts: every keyboard shortcut, the slash menu and the Markdown typing
/// shortcuts (from the core, so they are always the ones the editor knows).
fn shortcuts_page() -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Shortcuts")
        .name("shortcuts")
        .icon_name("input-keyboard-symbolic")
        .build();
    let keys_widget = |keys: Keys| -> gtk::Widget {
        match keys {
            Keys::Accel(accel) => gtk::ShortcutLabel::builder()
                .accelerator(accel)
                .valign(gtk::Align::Center)
                .build()
                .upcast(),
            Keys::Text(text) => gtk::Label::builder()
                .label(text)
                .css_classes(["dim-label"])
                .build()
                .upcast(),
        }
    };
    for (title, rows) in SHORTCUTS {
        let group = adw::PreferencesGroup::builder().title(*title).build();
        for (what, keys) in *rows {
            let row = adw::ActionRow::builder().title(*what).build();
            match keys {
                // The first accelerator as keycaps, the others as text below the title.
                Keys::Accel(accels) => {
                    let mut all = accels.split(' ');
                    let first = all.next().unwrap_or_default();
                    let others: Vec<String> = all
                        .filter_map(gtk::accelerator_parse)
                        .map(|(key, mods)| gtk::accelerator_get_label(key, mods).to_string())
                        .collect();
                    if !others.is_empty() {
                        row.set_subtitle(&format!("Also {}", others.join(" · ")));
                    }
                    row.add_suffix(&keys_widget(Keys::Accel(first)));
                }
                Keys::Text(_) => row.add_suffix(&keys_widget(*keys)),
            }
            group.add(&row);
        }
        page.add(&group);
    }

    let typing = adw::PreferencesGroup::builder()
        .title("While Typing")
        .description("At the start of an empty line")
        .build();
    let slash = adw::ActionRow::builder()
        .title("Menu of styles and things to insert")
        .subtitle("Type on to filter, Enter or Tab to choose, Escape to close")
        .build();
    slash.add_suffix(&keys_widget(Keys::Accel("slash")));
    typing.add(&slash);
    for (prefix, style) in opennotes_app::opennotes_core::structure::MARKDOWN_SHORTCUTS {
        let row = adw::ActionRow::builder().title(style_name(*style)).build();
        row.add_suffix(
            &gtk::Label::builder()
                .label(format!("{}␣", prefix.trim_end()))
                .css_classes(["monospace", "dim-label"])
                .build(),
        );
        typing.add(&row);
    }
    page.add(&typing);
    page
}

fn style_name(style: opennotes_app::opennotes_core::BlockStyle) -> &'static str {
    use opennotes_app::opennotes_core::BlockStyle::*;
    match style {
        Title => "Title",
        Heading => "Heading",
        Subheading => "Subheading",
        Body => "Text",
        Monospaced => "Code",
        Bullet => "Bulleted list",
        Dashed => "Dashed list",
        Numbered => "Numbered list",
        Checklist => "Checklist",
        Quote => "Quote",
    }
}

impl SettingsDialog {
    pub fn present(window: &Rc<Window>) -> Rc<SettingsDialog> {
        let page = adw::PreferencesPage::builder()
            .title("General")
            .name("general")
            .icon_name("emblem-system-symbolic")
            .build();

        let appearance = adw::PreferencesGroup::builder().title("Appearance").build();
        let theme = combo("Style", THEMES.map(|(_, label)| label));
        let (color_row, colors) = color_row();
        let text_size = combo("Text Size", TEXT_SIZES.map(|(_, label)| label));
        text_size.set_subtitle("Ctrl+plus, Ctrl+minus or Ctrl+scroll in a note");
        appearance.add(&theme);
        appearance.add(&color_row);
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
        let clean_links = switch(
            "Cleanup Links",
            "Removes tracking parameters (like utm_source or fbclid) from links you paste into a \
             note or the clipboard. Websites use them to recognize where a click came from – \
             removing them keeps a link you open on another device from tying your devices \
             together.",
        );
        clean_links.set_subtitle_lines(0);
        notes.add(&start_with_title);
        notes.add(&sort_checked);
        notes.add(&clean_links);
        notes.add(&subfolder_notes);
        page.add(&notes);

        let clipboard = adw::PreferencesGroup::builder().title("Clipboard").build();
        let clip_lifetime = combo("Keep Snippets For", LIFETIMES.map(lifetime_label));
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

        let updates = adw::PreferencesGroup::builder().title("Updates").build();
        let update_check = switch(
            "Check for Updates",
            "Asks GitHub once a day whether there is a newer version",
        );
        let update_status = adw::ActionRow::builder().title("Open Notes is up to date").build();
        let update_button = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .build();
        update_status.add_suffix(&update_button);
        updates.add(&update_check);
        updates.add(&update_status);
        page.add(&updates);
        {
            let window = Rc::downgrade(window);
            update_check.connect_active_notify(move |row| {
                if let Some(window) = window.upgrade() {
                    if window.update_check_enabled() != row.is_active() {
                        window.set_update_check(row.is_active());
                    }
                }
            });
        }
        {
            let window = Rc::downgrade(window);
            update_button.connect_clicked(move |_| {
                let Some(window) = window.upgrade() else { return };
                match window.known_update() {
                    Some(update) => window.open_release_page(&update.page_url),
                    None => window.check_updates(true),
                }
            });
        }

        let about = adw::PreferencesGroup::builder().title("About").build();
        let about_row = nav_row(
            "Open Notes",
            &format!(
                "Version {} · note format v{}",
                opennotes_version::VERSION,
                CURRENT_VERSION
            ),
        );
        about.add(&about_row);
        let local_privacy = info_row(
            "channel-secure-symbolic",
            "Encrypted on This Computer",
            "Everything is stored encrypted with AES-256",
            LOCAL_PRIVACY,
        );
        let sync_privacy = info_row(
            "view-refresh-symbolic",
            "End-to-End Encrypted Sync",
            "Nobody but you can see your notes – not even the server’s administrator",
            SYNC_PRIVACY,
        );
        about.add(&local_privacy);
        about.add(&sync_privacy);
        let source = adw::ActionRow::builder()
            .title("Source Code")
            .subtitle(SOURCE_URL.trim_start_matches("https://"))
            .activatable(true)
            .build();
        let icon = gtk::Image::from_icon_name("utilities-terminal-symbolic");
        icon.add_css_class("accent");
        source.add_prefix(&icon);
        source.add_suffix(&gtk::Image::from_icon_name("adw-external-link-symbolic"));
        source.connect_activated(|row| {
            let parent = row.root().and_downcast::<gtk::Window>();
            gtk::UriLauncher::new(SOURCE_URL).launch(parent.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
        });
        about.add(&source);
        page.add(&about);

        let dialog = adw::PreferencesDialog::builder()
            .title("Settings")
            .content_width(560)
            .search_enabled(false)
            .build();
        dialog.add(&page);
        dialog.add(&shortcuts_page());

        let this = Rc::new(SettingsDialog {
            dialog,
            theme,
            colors,
            color_row,
            text_size,
            start_with_title,
            sort_checked,
            clean_links,
            subfolder_notes,
            clip_lifetime,
            sync,
            privacy: [local_privacy, sync_privacy],
            update_check,
            update_status,
            update_button,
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
        for (button, theme) in self.colors.iter().zip(crate::palette::THEMES) {
            let change = change.clone();
            button.connect_toggled(move |button| {
                if button.is_active() {
                    change("color-theme", theme.id.to_variant());
                }
            });
        }
        choose(
            &self.text_size,
            "zoom",
            TEXT_SIZES.map(|(v, _)| v.to_owned()).to_vec(),
        );
        choose(
            &self.clip_lifetime,
            "clip-lifetime",
            LIFETIMES.map(|m| m.to_string()).to_vec(),
        );
        for (row, name) in [
            (&self.start_with_title, "start-with-title"),
            (&self.sort_checked, "sort-checked"),
            (&self.clean_links, "clean-links"),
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

    /// Shows a page of the dialog ("general" or "shortcuts").
    #[doc(hidden)]
    pub fn test_show_page(&self, name: &str) {
        self.dialog.set_visible_page_name(name);
    }

    /// Unfolds the end-to-end encryption note and scrolls to it (for the tour).
    #[doc(hidden)]
    pub fn test_open_sync_privacy(&self) {
        let row = self.privacy[1].clone();
        row.set_expanded(true);
        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
            if let Some(scroller) = row
                .ancestor(gtk::ScrolledWindow::static_type())
                .and_downcast::<gtk::ScrolledWindow>()
            {
                let adjustment = scroller.vadjustment();
                adjustment.set_value(adjustment.upper());
            }
        });
    }

    fn refresh_updates(&self, window: &Window) {
        let enabled = window.update_check_enabled();
        self.update_check.set_active(enabled);
        self.update_status.set_visible(enabled);
        let checked = match window.last_update_check() {
            0 => "Not checked yet".to_owned(),
            secs => glib::DateTime::from_unix_local(secs as i64)
                .and_then(|t| t.format("Checked %e %B, %H:%M"))
                .map_or_else(|_| String::new(), |s| s.trim().replace("  ", " ")),
        };
        let (title, subtitle, button, suggested) = if !opennotes_app::updates::is_release_build() {
            ("Development build", "Builds that aren’t a release get no updates".to_owned(), None, false)
        } else if window.checking_updates() {
            ("Checking for updates…", checked, None, false)
        } else if let Some(update) = window.known_update() {
            ("A new version is available", update.version, Some("Open Release Page"), true)
        } else {
            ("Open Notes is up to date", checked, Some("Check Now"), false)
        };
        self.update_status.set_title(title);
        self.update_status.set_subtitle(&subtitle);
        self.update_button.set_visible(button.is_some());
        self.update_button.set_label(button.unwrap_or_default());
        if suggested {
            self.update_button.add_css_class("suggested-action");
        } else {
            self.update_button.remove_css_class("suggested-action");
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
        let color = crate::palette::theme(&string_state(window, "color-theme"));
        for (button, theme) in self.colors.iter().zip(crate::palette::THEMES) {
            button.set_active(theme.id == color.id);
        }
        self.color_row.set_subtitle(color.name);
        select(
            &self.text_size,
            &string_state(window, "zoom"),
            &TEXT_SIZES.map(|(v, _)| v.to_owned()),
        );
        select(
            &self.clip_lifetime,
            &string_state(window, "clip-lifetime"),
            &LIFETIMES.map(|m| m.to_string()),
        );
        self.start_with_title
            .set_active(bool_state(window, "start-with-title"));
        self.sort_checked
            .set_active(bool_state(window, "sort-checked"));
        self.clean_links
            .set_active(bool_state(window, "clean-links"));
        self.subfolder_notes
            .set_active(bool_state(window, "subfolder-notes"));
        self.sync
            .set_subtitle(&window.sync_summary().unwrap_or_else(|| SYNC_OFF.into()));
        self.refresh_updates(window);
        self.updating.set(false);
    }
}
