//! The main window: folders | notes | note, following the GNOME triple-pane layout
//! (`AdwOverlaySplitView` around an `AdwNavigationSplitView`, collapsing on narrow windows).

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use crate::note_list::{Entry, EntryKind, NoteList};
use adw::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib};
use opennotes_app::opennotes_core::files;
use opennotes_app::opennotes_core::imaging::{self, Corners};
use opennotes_app::opennotes_core::records::{Attachment, Clip, ListSort, ListView, Settings};
use opennotes_app::opennotes_core::search::TextMatch;
use opennotes_app::opennotes_core::{
    AttachmentBlock, Block, BlockStyle, DividerBlock, Mark, NoteDocument, TextBlock, derived,
};
use opennotes_app::opennotes_core::{RichText, TableBlock, TableRow, new_id};
use opennotes_app::opennotes_store::{NoteFilter, NoteSummary, StoreError, SyncStorage};
use opennotes_app::sync::{AccountInfo, SyncEvent, SyncStatus, SyncWorker};
use opennotes_app::{DesktopSettings, Session};

use crate::clipboard::ClipboardPage;
use crate::editor::{Editor, EditorHost, ImageEntry};
use crate::file_preview::{self, Fetched, FileInfo};
use crate::images::{ImageLoader, ImageSize, decode_pixbuf};

const SAVE_DELAY_MS: u64 = 400;
/// Save interval while typing with a LAN peer connected.
const LAN_SAVE_INTERVAL_MS: u64 = 150;

type WindowAction = Box<dyn Fn(&Rc<Window>)>;
/// Work that runs once, later (e.g. after every file was downloaded).
type WindowTask = Box<dyn FnOnce(&Rc<Window>)>;

/// What a toggle in the formatting panel shows (and switches).
#[derive(Clone, Copy, PartialEq)]
enum FormatControl {
    Style(BlockStyle),
    Mark(Mark),
    Link,
}
type FolderAction = Box<dyn Fn(&Rc<Window>, String)>;

#[derive(Clone)]
struct SidebarItem {
    filter: NoteFilter,
    title: String,
    /// The clipboard row (its `filter` is unused).
    clipboard: bool,
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    session: RefCell<Session>,
    toasts: adw::ToastOverlay,
    outer: adw::OverlaySplitView,
    inner: adw::NavigationSplitView,
    sidebar: gtk::ListBox,
    sidebar_items: RefCell<Vec<Option<SidebarItem>>>,
    list: NoteList,
    list_stack: gtk::Stack,
    list_items: RefCell<Vec<NoteSummary>>,
    /// Preferences of this installation (`settings.json`), kept in memory.
    prefs: RefCell<DesktopSettings>,
    /// The synced settings record (views per list, clip lifetime …), kept in memory because
    /// list rows read it often; reloaded when sync changes it.
    settings: RefCell<Settings>,
    sort_action: gio::SimpleAction,
    group_action: gio::SimpleAction,
    subfolder_notes_action: gio::SimpleAction,
    clip_lifetime_action: gio::SimpleAction,
    start_with_title_action: gio::SimpleAction,
    sort_checked_action: gio::SimpleAction,
    clean_links_action: gio::SimpleAction,
    /// Color scheme of this installation ("system", "light", "dark").
    theme_action: gio::SimpleAction,
    color_theme_action: gio::SimpleAction,
    /// Note lists | clipboard, right of the folders column.
    content_stack: gtk::Stack,
    clipboard: Rc<ClipboardPage>,
    clipboard_shown: Cell<bool>,
    /// When the next clip expires (it is then purged from the store).
    next_clip_expiry: Cell<Option<i64>>,
    /// The row a Shift+click range starts from (the last plain or Ctrl click).
    select_anchor: RefCell<Option<String>>,
    list_title: adw::WindowTitle,
    search_bar: FloatingSearch,
    search_entry: gtk::SearchEntry,
    editor: Rc<Editor>,
    editor_page: adw::NavigationPage,
    editor_stack: gtk::Stack,
    format_bar: gtk::Box,
    format_controls: Vec<(FormatControl, gtk::ToggleButton)>,
    trash_bar: gtk::Box,
    editor_header: adw::HeaderBar,
    note_menu_button: gtk::MenuButton,
    undo_button: gtk::Button,
    redo_button: gtk::Button,
    expand_button: gtk::ToggleButton,
    pin_action: gio::SimpleAction,
    /// Split view state before expanding the note: (outer collapsed, sidebar shown, inner collapsed).
    saved_layout: Cell<Option<(bool, bool, bool)>>,
    filter: RefCell<NoteFilter>,
    current: RefCell<Option<String>>,
    save_generation: Cell<u32>,
    dirty: Cell<bool>,
    /// A throttled save is scheduled (while LAN peers are connected).
    save_pending: Cell<bool>,
    /// Devices connected over the local network (decision 0021).
    lan_peers: RefCell<Vec<opennotes_app::sync::PeerInfo>>,
    /// Deleted attachments undo brought back, and their copies (`Store::revive_attachments`).
    revived: RefCell<HashMap<String, String>>,
    /// Whether leftovers were swept this run (once, after the first complete sync pass).
    swept: Cell<bool>,
    /// Files being downloaded on demand (decision 0018), with who waits for them.
    pending_files: RefCell<HashMap<String, Vec<Fetched>>>,
    /// Work waiting for every file to be on this device (backups).
    after_all_files: RefCell<Vec<WindowTask>>,
    updating: Cell<bool>,
    /// Decoded images of notes and thumbnails, shared with the editor.
    images: Rc<ImageLoader>,
    /// The current note's document as last read from or written to the store; saves merge
    /// against it when sync changed the note meanwhile.
    loaded: RefCell<Option<NoteDocument>>,
    sync: RefCell<Option<SyncWorker>>,
    sync_account: RefCell<Option<AccountInfo>>,
    sync_status: RefCell<SyncStatus>,
    /// Sync state next to undo/redo (like the Android app); hover explains it.
    sync_icon: gtk::Image,
    /// Left of the sync icon while a newer release is known (decision 0023); its popover links
    /// to the release page.
    update_button: gtk::MenuButton,
    /// An update check is running.
    checking_updates: Cell<bool>,
    /// "Cloud storage is full" above the notes list while sync can't send everything.
    storage_banner: adw::Banner,
    sync_dialog: RefCell<Option<Rc<crate::sync_dialog::SyncDialog>>>,
    settings_dialog: RefCell<Option<Rc<crate::settings::SettingsDialog>>>,
    find: FindBar,
    /// Opening find in note without taking the focus (showing the hits of the notes search).
    find_quietly: Cell<bool>,
    /// Jobs running on background threads (`in_background`); the window shows a busy cursor.
    busy: Cell<u32>,
    zoom_action: gio::SimpleAction,
    /// Notes a context menu acts on (the selected ones when right-clicking a selected row).
    context_notes: RefCell<Vec<String>>,
    /// Notes of the last bulk delete, for its "Undo" toast.
    last_trashed: RefCell<Vec<String>>,
}

/// The notes search: a rounded field floating over the top of the notes list.
struct FloatingSearch {
    revealer: gtk::Revealer,
    entry: gtk::SearchEntry,
}

impl FloatingSearch {
    fn new(entry: &gtk::SearchEntry) -> Self {
        let field = gtk::Box::builder().css_classes(["floating-search"]).build();
        field.append(entry);
        let revealer = gtk::Revealer::builder()
            .child(&field)
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .transition_duration(160)
            .valign(gtk::Align::Start)
            .build();
        FloatingSearch {
            revealer,
            entry: entry.clone(),
        }
    }

    /// Shows the field with the focus in it (its text selected), or hides it.
    fn set_search_mode(&self, on: bool) {
        self.revealer.set_reveal_child(on);
        if on {
            self.entry.grab_focus();
            self.entry.select_region(0, -1);
        }
    }

    fn is_search_mode(&self) -> bool {
        self.revealer.reveals_child()
    }
}

/// Find in note: the search row above the bottom bar and its toggle in the bar.
struct FindBar {
    toggle: gtk::ToggleButton,
    revealer: gtk::Revealer,
    entry: gtk::SearchEntry,
    count: gtk::Label,
}

struct Host(Weak<Window>);

impl EditorHost for Host {
    fn attachment_record(&self, id: &str) -> Option<Attachment> {
        let window = self.0.upgrade()?;
        let session = window.session.borrow();
        session.store.attachment(id).ok()
    }

    fn images(&self) -> Option<Rc<ImageLoader>> {
        Some(self.0.upgrade()?.images.clone())
    }

    fn show_images(&self, images: Vec<ImageEntry>, index: usize, start_cropping: bool) {
        if let Some(window) = self.0.upgrade() {
            window.show_images(images, index, start_cropping);
        }
    }

    fn draw_on_image(&self, image: ImageEntry) {
        if let Some(window) = self.0.upgrade() {
            window.draw_on_image(image);
        }
    }

    /// Shows the file's preview (decision 0018).
    fn open_attachment(&self, id: &str) {
        if let Some(window) = self.0.upgrade() {
            window.preview_attachment(id);
        }
    }

    fn attachment_on_device(&self, id: &str) -> bool {
        self.0.upgrade().is_none_or(|window| {
            window
                .session
                .borrow()
                .store
                .has_attachment_bytes(id)
                .unwrap_or(false)
        })
    }

    fn attachment(&self, id: &str) -> Option<(Vec<u8>, String, String)> {
        let window = self.0.upgrade()?;
        let session = window.session.borrow();
        let record = session.store.attachment(id).ok()?;
        let bytes = session.store.attachment_bytes(id).ok()??;
        Some((bytes, record.mime_type, record.file_name))
    }

    fn open_link(&self, url: &str) {
        let Some(window) = self.0.upgrade() else {
            return;
        };
        if let Some(id) = derived::note_id_from_link(url) {
            window.open_note_anywhere(id);
        } else {
            gtk::UriLauncher::new(url).launch(Some(&window.window), gio::Cancellable::NONE, |_| {});
        }
    }
}

/// "2/5" for the find row ("0/0" without hits, empty without a query).
fn find_label(query: &str, index: usize, count: usize) -> String {
    match (query.is_empty(), count) {
        (true, _) => String::new(),
        (false, 0) => "0/0".into(),
        _ => format!("{}/{count}", index + 1),
    }
}

fn icon_button(icon: &str, tooltip: &str) -> gtk::Button {
    gtk::Button::builder()
        .icon_name(icon)
        .tooltip_text(tooltip)
        .build()
}

fn format_date(ms: i64) -> String {
    let Ok(date) = glib::DateTime::from_unix_local(ms / 1000) else {
        return String::new();
    };
    let Ok(now) = glib::DateTime::now_local() else {
        return String::new();
    };
    let fmt = if date.ymd() == now.ymd() {
        "%H:%M"
    } else if date.year() == now.year() {
        "%e %b"
    } else {
        "%e %b %Y"
    };
    date.format(fmt)
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn now_ms() -> i64 {
    glib::real_time() / 1000
}

/// Reads a file the user picked, dropped or pasted: its bytes, MIME type and name. Files over
/// 100 MB are refused before they are read (decision 0018).
fn read_user_file(path: &Path) -> Result<(Vec<u8>, String, String), String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let size = std::fs::metadata(path)
        .map_err(|_| format!("Could not read {name}"))?
        .len();
    if !files::is_allowed_size(size) {
        return Err(format!(
            "{name} is too large – files can have at most 100 MB"
        ));
    }
    let bytes = std::fs::read(path).map_err(|_| format!("Could not read {name}"))?;
    let guessed = gio::content_type_guess(Some(path), Some(bytes.as_slice())).0;
    let mime = gio::content_type_get_mime_type(&guessed)
        .map(|m| m.to_string())
        .unwrap_or_else(|| "application/octet-stream".into());
    Ok((bytes, mime, name))
}

/// Pinned notes first, then by `sort` (newest first; titles A–Z, untitled last).
fn sort_notes(notes: &mut [NoteSummary], sort: ListSort) {
    notes.sort_by(|a, b| {
        b.pinned.cmp(&a.pinned).then_with(|| match sort {
            ListSort::Edited => b.updated_at.cmp(&a.updated_at),
            ListSort::Created => b.created_at.cmp(&a.created_at),
            ListSort::Title => {
                let key = |n: &NoteSummary| {
                    let t = n.title.trim().to_lowercase();
                    (t.is_empty(), t)
                };
                key(a).cmp(&key(b))
            }
        })
    });
}

/// Drag-and-drop payload prefix of a folder (notes are dragged as plain ids).
const FOLDER_DRAG: &str = "folder:";

/// Where a dragged folder lands relative to the folder row it is dropped on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FolderDrop {
    Before,
    After,
    Into,
}

/// Date group shown above list rows ("Today", "Previous 7 Days" …).
fn date_group(ms: i64) -> String {
    let (Ok(date), Ok(now)) = (
        glib::DateTime::from_unix_local(ms / 1000),
        glib::DateTime::now_local(),
    ) else {
        return String::new();
    };
    let days = now.difference(&date).as_days();
    if date.ymd() == now.ymd() {
        "Today".into()
    } else if days < 2
        && now
            .add_days(-1)
            .map(|y| y.ymd() == date.ymd())
            .unwrap_or(false)
    {
        "Yesterday".into()
    } else if days < 7 {
        "Previous 7 Days".into()
    } else if days < 30 {
        "Previous 30 Days".into()
    } else if date.year() == now.year() {
        date.format("%B").map(|s| s.to_string()).unwrap_or_default()
    } else {
        date.year().to_string()
    }
}

impl Window {
    pub fn new(app: &adw::Application, session: Session) -> Rc<Window> {
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Open Notes")
            .default_width(1240)
            .default_height(780)
            .width_request(360)
            .height_request(400)
            .build();
        // Added, not set: the window keeps its own style classes.
        window.add_css_class("open-notes");

        let this = Rc::new_cyclic(|weak: &Weak<Window>| {
            let editor = Editor::new(Rc::new(Host(weak.clone())));
            Self::build(window.clone(), session, editor)
        });
        this.connect();
        this.install_actions(app);
        this.install_list_actions();
        let zoom = this.prefs.borrow().zoom;
        this.apply_zoom(zoom);
        apply_theme(&this.prefs.borrow().theme);
        this.editor
            .set_sort_checked_items(this.settings.borrow().sort_checked_items());
        crate::palette::set_current(&this.prefs.borrow().color_theme);
        this.editor
            .set_clean_links(this.settings.borrow().clean_links());
        this.refresh_sidebar();
        this.select_filter(NoteFilter::All);
        this.start_clip_timer();
        // Bytes kept for undo when the app ended last time.
        let _ = this
            .session
            .borrow_mut()
            .store
            .forget_deleted_attachment_bytes(None);
        // Without sync nothing else arrives: sweep leftovers now (with sync after a pass).
        if matches!(this.session.borrow().store.sync_account(), Ok(None)) {
            this.sweep_attachments();
        }
        this.start_sync();
        this.start_update_checks();
        this
    }

    fn build(window: adw::ApplicationWindow, session: Session, editor: Rc<Editor>) -> Window {
        let prefs = session.settings();
        let theme = prefs.theme.clone();
        let color_theme = crate::palette::theme(&prefs.color_theme).id;
        let settings = session
            .store
            .settings()
            .unwrap_or_else(|_| Settings::empty());
        // Folders column.
        let sidebar = gtk::ListBox::builder()
            .css_classes(["navigation-sidebar", "folder-sidebar"])
            .build();
        let sidebar_header = adw::HeaderBar::builder()
            .title_widget(&adw::WindowTitle::new("Open Notes", ""))
            .build();
        let new_folder = icon_button("folder-new-symbolic", "New Folder");
        new_folder.set_action_name(Some("win.new-folder"));
        sidebar_header.pack_start(&new_folder);
        // Everything else (sync, backups, appearance, about) lives in Settings, as on Android.
        let settings_button = icon_button("emblem-system-symbolic", "Settings (Ctrl+,)");
        settings_button.set_action_name(Some("win.settings"));
        sidebar_header.pack_end(&settings_button);
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_css_class("folders-pane");
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .child(&sidebar)
                .vexpand(true)
                .build(),
        ));
        // Folds the folders column away (narrow windows do that by themselves). It sits in the
        // window's bottom left corner, where "Show Folders" appears once the column is away.
        let hide_sidebar = icon_button("sidebar-show-symbolic", "Hide Folders");
        hide_sidebar.set_halign(gtk::Align::Start);
        hide_sidebar.set_margin_start(6);
        hide_sidebar.set_margin_top(6);
        hide_sidebar.set_margin_bottom(6);
        sidebar_view.add_bottom_bar(&hide_sidebar);

        // Notes column.
        // Multiple selection like a file browser: Ctrl+click toggles, Shift+click selects a range.
        let list = NoteList::new();
        let list_title = adw::WindowTitle::new("All Notes", "");
        let list_header = adw::HeaderBar::builder().title_widget(&list_title).build();
        let new_note = icon_button("document-new-symbolic", "New Note");
        new_note.set_action_name(Some("win.new-note"));
        list_header.pack_end(&new_note);
        let view_menu = gio::Menu::new();
        let sort_section = gio::Menu::new();
        for (label, value) in [
            ("Date _Edited", "edited"),
            ("Date _Created", "created"),
            ("_Title", "title"),
        ] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some("win.sort"), Some(&value.to_variant()));
            sort_section.append_item(&item);
        }
        view_menu.append_section(Some("Sort By"), &sort_section);
        let group_section = gio::Menu::new();
        group_section.append(Some("_Group"), Some("win.group"));
        view_menu.append_section(None, &group_section);
        list_header.pack_end(
            &gtk::MenuButton::builder()
                .icon_name("view-sort-descending-symbolic")
                .menu_model(&view_menu)
                .tooltip_text("Sort and Group")
                .build(),
        );
        let search_button = gtk::ToggleButton::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text("Search")
            .build();
        list_header.pack_end(&search_button);
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Search notes")
            .hexpand(true)
            .build();
        search_button.set_tooltip_text(Some("Search All Notes (Ctrl+Shift+F)"));
        let search_bar = FloatingSearch::new(&search_entry);
        search_bar
            .revealer
            .bind_property("reveal-child", &search_button, "active")
            .bidirectional()
            .sync_create()
            .build();
        let empty_list = adw::StatusPage::builder()
            .icon_name("folder-documents-symbolic")
            .title("No Notes")
            .build();
        empty_list.add_css_class("compact");
        let list_stack = gtk::Stack::new();
        list_stack.add_named(
            &gtk::ScrolledWindow::builder()
                .child(&list.view)
                .vexpand(true)
                .build(),
            Some("list"),
        );
        list_stack.add_named(&empty_list, Some("empty"));
        let list_overlay = gtk::Overlay::builder().child(&list_stack).build();
        list_overlay.add_overlay(&search_bar.revealer);
        let list_view = adw::ToolbarView::new();
        list_view.add_css_class("notes-pane");
        list_view.add_top_bar(&list_header);
        let storage_banner = adw::Banner::builder()
            .title("Cloud storage is full – some changes aren't synced")
            .button_label("Details")
            .action_name("win.sync")
            .build();
        list_view.add_top_bar(&storage_banner);
        list_view.set_content(Some(&list_overlay));
        let show_sidebar = icon_button("sidebar-show-symbolic", "Show Folders");
        show_sidebar.set_halign(gtk::Align::Start);
        show_sidebar.set_margin_start(6);
        show_sidebar.set_margin_top(6);
        show_sidebar.set_margin_bottom(6);
        list_view.add_bottom_bar(&show_sidebar);
        let list_page = adw::NavigationPage::builder()
            .title("Notes")
            .tag("notes")
            .child(&list_view)
            .build();

        // Note column.
        // Note header: undo, redo, expand, menu (packed from the right).
        let editor_header = adw::HeaderBar::builder().show_title(false).build();
        let undo_button = icon_button("edit-undo-symbolic", "Undo (Ctrl+Z)");
        let redo_button = icon_button("edit-redo-symbolic", "Redo (Ctrl+Shift+Z)");
        let expand_button = gtk::ToggleButton::builder()
            .icon_name("view-fullscreen-symbolic")
            .tooltip_text("Expand Note")
            .build();
        let note_menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("Note Menu")
            .build();
        editor_header.pack_end(&note_menu_button);
        editor_header.pack_end(&expand_button);
        let sync_icon = gtk::Image::builder()
            .icon_name("sync-done-symbolic")
            .margin_start(6)
            .margin_end(6)
            .visible(false)
            .build();
        editor_header.pack_end(&sync_icon);
        let update_button = new_update_button();
        editor_header.pack_end(&update_button);
        editor_header.pack_end(&redo_button);
        editor_header.pack_end(&undo_button);
        editor.bind_undo_buttons(&undo_button, &redo_button);
        let pin_action = gio::SimpleAction::new_stateful("pin-note", None, &false.to_variant());
        let (format_bar, format_controls, find) = Self::build_format_bar(&editor);
        let zoom_action = gio::SimpleAction::new_stateful(
            "zoom",
            Some(glib::VariantTy::STRING),
            &"100".to_variant(),
        );
        let trash_bar = gtk::Box::builder()
            .spacing(6)
            .halign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let restore = gtk::Button::builder()
            .label("_Restore")
            .use_underline(true)
            .action_name("win.restore-note")
            .build();
        let delete_forever = gtk::Button::builder()
            .label("_Delete Permanently")
            .use_underline(true)
            .action_name("win.delete-forever")
            .css_classes(["destructive-action"])
            .build();
        trash_bar.append(&restore);
        trash_bar.append(&delete_forever);
        let editor_stack = gtk::Stack::new();
        editor_stack.add_named(
            &adw::StatusPage::builder()
                .icon_name("document-edit-symbolic")
                .title("No Note Selected")
                .build(),
            Some("empty"),
        );
        editor_stack.add_named(&editor.widget, Some("editor"));
        editor_stack.add_named(
            &adw::StatusPage::builder()
                .icon_name("dialog-password-symbolic")
                .title("Locked Note")
                .description("This note was locked with an older version of Open Notes. Convert it in the Android app (Settings).")
                .build(),
            Some("locked"),
        );
        let editor_view = adw::ToolbarView::builder()
            .bottom_bar_style(adw::ToolbarStyle::Raised)
            .build();
        editor_view.add_css_class("note-pane");
        editor_view.add_top_bar(&editor_header);
        editor_view.set_content(Some(&editor_stack));
        editor_view.add_bottom_bar(&format_bar);
        editor_view.add_bottom_bar(&trash_bar);
        let editor_page = adw::NavigationPage::builder()
            .title("Note")
            .tag("note")
            .child(&editor_view)
            .build();

        let inner = adw::NavigationSplitView::builder()
            .sidebar(&list_page)
            .content(&editor_page)
            .min_sidebar_width(260.0)
            .max_sidebar_width(380.0)
            .sidebar_width_fraction(0.38)
            .build();
        let clipboard = ClipboardPage::new();
        let content_stack = gtk::Stack::new();
        content_stack.add_named(&inner, Some("notes"));
        content_stack.add_named(&clipboard.widget, Some("clipboard"));
        let outer = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_view)
            .content(&content_stack)
            .min_sidebar_width(200.0)
            .max_sidebar_width(280.0)
            .build();
        // "Show Folders" (bottom bars of the notes column and the clipboard) whenever the
        // folders column is away: folded, or a narrow window.
        // The floating panels keep a gap at the window's left edge when nothing is beside them
        // (`alone`): the notes column without folders, the note without folders and notes.
        let update_show_button = {
            let list_view = list_view.clone();
            let clipboard_view = clipboard.widget.clone();
            let (editor_view, inner) = (editor_view.clone(), inner.clone());
            move |outer: &adw::OverlaySplitView| {
                let away = outer.is_collapsed() || !outer.shows_sidebar();
                list_view.set_reveal_bottom_bars(away);
                clipboard_view.set_reveal_bottom_bars(away);
                for (pane, alone) in [
                    (list_view.upcast_ref::<gtk::Widget>(), away),
                    (clipboard_view.upcast_ref(), away),
                    (editor_view.upcast_ref(), away && inner.is_collapsed()),
                ] {
                    if alone {
                        pane.add_css_class("alone");
                    } else {
                        pane.remove_css_class("alone");
                    }
                }
            }
        };
        update_show_button(&outer);
        outer.connect_collapsed_notify(update_show_button.clone());
        outer.connect_show_sidebar_notify(update_show_button.clone());
        inner.connect_collapsed_notify(glib::clone!(
            #[weak]
            outer,
            move |_| update_show_button(&outer)
        ));
        hide_sidebar.connect_clicked(glib::clone!(
            #[weak]
            outer,
            move |_| outer.set_show_sidebar(false)
        ));
        for button in [&show_sidebar, &clipboard.show_folders] {
            button.connect_clicked(glib::clone!(
                #[weak]
                outer,
                move |_| outer.set_show_sidebar(true)
            ));
        }

        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&outer));
        window.set_content(Some(&toasts));

        let narrow =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 900sp").unwrap());
        narrow.add_setter(&outer, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(narrow);
        let phone =
            adw::Breakpoint::new(adw::BreakpointCondition::parse("max-width: 560sp").unwrap());
        phone.add_setter(&outer, "collapsed", Some(&true.to_value()));
        phone.add_setter(&inner, "collapsed", Some(&true.to_value()));
        window.add_breakpoint(phone);

        Window {
            window,
            session: RefCell::new(session),
            toasts,
            outer,
            inner,
            sidebar,
            sidebar_items: RefCell::new(Vec::new()),
            list,
            list_stack,
            list_items: RefCell::new(Vec::new()),
            prefs: RefCell::new(prefs),
            sort_action: gio::SimpleAction::new_stateful(
                "sort",
                Some(glib::VariantTy::STRING),
                &settings
                    .view(&NoteFilter::All.list_key())
                    .sort
                    .as_str()
                    .to_variant(),
            ),
            group_action: gio::SimpleAction::new_stateful(
                "group",
                None,
                &settings
                    .view(&NoteFilter::All.list_key())
                    .group
                    .to_variant(),
            ),
            subfolder_notes_action: gio::SimpleAction::new_stateful(
                "subfolder-notes",
                None,
                &settings.show_subfolder_notes().to_variant(),
            ),
            clip_lifetime_action: gio::SimpleAction::new_stateful(
                "clip-lifetime",
                Some(glib::VariantTy::STRING),
                &settings.clip_lifetime_minutes().to_string().to_variant(),
            ),
            start_with_title_action: gio::SimpleAction::new_stateful(
                "start-with-title",
                None,
                &settings.start_with_title().to_variant(),
            ),
            sort_checked_action: gio::SimpleAction::new_stateful(
                "sort-checked",
                None,
                &settings.sort_checked_items().to_variant(),
            ),
            clean_links_action: gio::SimpleAction::new_stateful(
                "clean-links",
                None,
                &settings.clean_links().to_variant(),
            ),
            theme_action: gio::SimpleAction::new_stateful(
                "theme",
                Some(glib::VariantTy::STRING),
                &theme.to_variant(),
            ),
            content_stack,
            clipboard,
            color_theme_action: gio::SimpleAction::new_stateful(
                "color-theme",
                Some(glib::VariantTy::STRING),
                &color_theme.to_variant(),
            ),
            clipboard_shown: Cell::new(false),
            next_clip_expiry: Cell::new(None),
            settings: RefCell::new(settings),
            select_anchor: RefCell::new(None),
            list_title,
            search_bar,
            search_entry,
            editor,
            editor_page,
            editor_stack,
            format_bar,
            format_controls,
            trash_bar,
            editor_header,
            note_menu_button,
            undo_button,
            redo_button,
            expand_button,
            pin_action,
            saved_layout: Cell::new(None),
            filter: RefCell::new(NoteFilter::All),
            current: RefCell::new(None),
            save_generation: Cell::new(0),
            dirty: Cell::new(false),
            save_pending: Cell::new(false),
            lan_peers: RefCell::default(),
            revived: RefCell::new(HashMap::new()),
            swept: Cell::new(false),
            pending_files: RefCell::new(HashMap::new()),
            after_all_files: RefCell::new(Vec::new()),
            updating: Cell::new(false),
            images: ImageLoader::new(),
            loaded: RefCell::new(None),
            sync: RefCell::new(None),
            sync_account: RefCell::new(None),
            sync_status: RefCell::new(SyncStatus::Off),
            sync_icon,
            update_button,
            checking_updates: Cell::new(false),
            storage_banner,
            sync_dialog: RefCell::new(None),
            settings_dialog: RefCell::new(None),
            find,
            find_quietly: Cell::new(false),
            busy: Cell::new(0),
            zoom_action,
            context_notes: RefCell::new(Vec::new()),
            last_trashed: RefCell::new(Vec::new()),
        }
    }

    /// The bottom bar like in the Android app: text options (revealing the formatting panel with
    /// the table), attachments, drawing and find in note (revealing the search row).
    fn build_format_bar(
        editor: &Rc<Editor>,
    ) -> (gtk::Box, Vec<(FormatControl, gtk::ToggleButton)>, FindBar) {
        let mut controls = Vec::new();
        let row = || {
            gtk::Box::builder()
                .spacing(6)
                .halign(gtk::Align::Center)
                .margin_start(8)
                .margin_end(8)
                .build()
        };
        let scroll = |content: &gtk::Box| {
            gtk::ScrolledWindow::builder()
                .child(content)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .hscrollbar_policy(gtk::PolicyType::External)
                .propagate_natural_height(true)
                .build()
        };
        let toggle = |icon: Option<&str>, label: &str| {
            let b = gtk::ToggleButton::builder().tooltip_text(label).build();
            match icon {
                Some(icon) => {
                    b.set_icon_name(icon);
                    b.add_css_class("circular");
                }
                None => {
                    b.set_label(label);
                    b.add_css_class("format-chip");
                }
            }
            b
        };

        // Paragraph styles.
        let styles = row();
        for (label, style) in [
            ("Title", BlockStyle::Title),
            ("Heading", BlockStyle::Heading),
            ("Subheading", BlockStyle::Subheading),
            ("Body", BlockStyle::Body),
            ("Monospaced", BlockStyle::Monospaced),
        ] {
            let b = toggle(None, label);
            let e = editor.clone();
            b.connect_clicked(move |_| {
                e.set_style(style);
                e.grab_focus();
            });
            styles.append(&b);
            controls.push((FormatControl::Style(style), b));
        }
        // Inline marks.
        let marks = row();
        for (icon, label, mark) in [
            ("format-text-bold-symbolic", "Bold (Ctrl+B)", Mark::Bold),
            (
                "format-text-italic-symbolic",
                "Italic (Ctrl+I)",
                Mark::Italic,
            ),
            (
                "format-text-underline-symbolic",
                "Underline (Ctrl+U)",
                Mark::Underline,
            ),
            (
                "format-text-strikethrough-symbolic",
                "Strikethrough",
                Mark::Strike,
            ),
            ("highlight-symbolic", "Highlight", Mark::Highlight),
            ("code-symbolic", "Inline Code", Mark::Code),
        ] {
            let b = toggle(Some(icon), label);
            let e = editor.clone();
            b.connect_clicked(move |_| {
                e.toggle_mark(mark);
                e.grab_focus();
            });
            marks.append(&b);
            controls.push((FormatControl::Mark(mark), b));
        }
        let link = toggle(Some("insert-link-symbolic"), "Link (Ctrl+K)");
        link.set_action_name(Some("win.link"));
        marks.append(&link);
        controls.push((FormatControl::Link, link));
        let formula = icon_button("formula-symbolic", "Formula (Ctrl+M)");
        formula.add_css_class("flat");
        formula.add_css_class("circular");
        formula.set_action_name(Some("win.formula"));
        marks.append(&formula);
        let clear = icon_button("edit-clear-symbolic", "Clear Formatting");
        clear.add_css_class("flat");
        clear.add_css_class("circular");
        let e = editor.clone();
        clear.connect_clicked(move |_| {
            e.clear_formatting();
            e.grab_focus();
        });
        marks.append(&clear);
        // Lists, quote and indentation.
        let lists = row();
        for (icon, label, style) in [
            (
                "view-list-bullet-symbolic",
                "Bulleted List",
                BlockStyle::Bullet,
            ),
            ("list-dashed-symbolic", "Dashed List", BlockStyle::Dashed),
            (
                "view-list-ordered-symbolic",
                "Numbered List",
                BlockStyle::Numbered,
            ),
            (
                "checkbox-checked-symbolic",
                "Checklist",
                BlockStyle::Checklist,
            ),
            ("quote-symbolic", "Block Quote", BlockStyle::Quote),
        ] {
            let b = toggle(Some(icon), label);
            let e = editor.clone();
            b.connect_clicked(move |_| {
                e.toggle_list(style);
                e.grab_focus();
            });
            lists.append(&b);
            controls.push((FormatControl::Style(style), b));
        }
        lists.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        for (icon, label, delta) in [
            ("format-indent-less-symbolic", "Decrease Indent", -1),
            ("format-indent-more-symbolic", "Increase Indent", 1),
        ] {
            let b = icon_button(icon, label);
            b.add_css_class("flat");
            b.add_css_class("circular");
            let e = editor.clone();
            b.connect_clicked(move |_| {
                e.indent(delta);
                e.grab_focus();
            });
            lists.append(&b);
        }
        lists.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        let table = icon_button("table-symbolic", "Insert Table");
        table.set_action_name(Some("win.insert-table"));
        table.add_css_class("flat");
        table.add_css_class("circular");
        lists.append(&table);
        let divider = icon_button("divider-symbolic", "Insert Divider");
        divider.set_action_name(Some("win.insert-divider"));
        divider.add_css_class("flat");
        divider.add_css_class("circular");
        lists.append(&divider);
        let panel = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(8)
            .margin_bottom(4)
            .build();
        panel.append(&scroll(&styles));
        panel.append(&scroll(&marks));
        panel.append(&scroll(&lists));
        let revealer = gtk::Revealer::builder()
            .child(&panel)
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .build();

        // The bar itself.
        let bar = gtk::Box::builder()
            .homogeneous(true)
            .margin_top(4)
            .margin_bottom(4)
            .margin_start(24)
            .margin_end(24)
            .build();
        let text_options = gtk::ToggleButton::builder()
            .icon_name("format-text-rich-symbolic")
            .tooltip_text("Text Options")
            .halign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        text_options
            .bind_property("active", &revealer, "reveal-child")
            .sync_create()
            .build();
        bar.append(&text_options);
        let attach_menu = gio::Menu::new();
        attach_menu.append(Some("_Image…"), Some("win.insert-image"));
        attach_menu.append(Some("_File…"), Some("win.insert-file"));
        let attach = gtk::MenuButton::builder()
            .icon_name("mail-attachment-symbolic")
            .tooltip_text("Attach")
            .menu_model(&attach_menu)
            .halign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        bar.append(&attach);
        let draw = icon_button("draw-symbolic", "Drawing");
        draw.set_action_name(Some("win.draw"));
        draw.set_halign(gtk::Align::Center);
        draw.add_css_class("flat");
        bar.append(&draw);
        let find_toggle = gtk::ToggleButton::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text("Find in Note (Ctrl+F)")
            .halign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        bar.append(&find_toggle);

        // Find in note: entry, "n/m" and previous/next, above the bar.
        let entry = gtk::SearchEntry::builder()
            .placeholder_text("Find in note")
            .hexpand(true)
            .build();
        let count = gtk::Label::builder()
            .css_classes(["dim-label", "numeric"])
            .build();
        let row = gtk::Box::builder()
            .spacing(6)
            .margin_top(6)
            .margin_bottom(2)
            .margin_start(24)
            .margin_end(24)
            .build();
        row.append(&entry);
        row.append(&count);
        for (icon, tooltip, delta) in [
            ("go-up-symbolic", "Previous Match (Shift+Enter)", -1),
            ("go-down-symbolic", "Next Match (Enter)", 1),
        ] {
            let b = icon_button(icon, tooltip);
            b.add_css_class("flat");
            let (e, entry, count) = (editor.clone(), entry.clone(), count.clone());
            b.connect_clicked(move |_| {
                let (i, n) = e.find_step(delta);
                count.set_label(&find_label(&entry.text(), i, n));
            });
            row.append(&b);
        }
        let find_revealer = gtk::Revealer::builder()
            .child(&row)
            .transition_type(gtk::RevealerTransitionType::SlideUp)
            .build();

        let container = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        container.append(&find_revealer);
        container.append(&revealer);
        container.append(&bar);
        let find = FindBar {
            toggle: find_toggle,
            revealer: find_revealer,
            entry,
            count,
        };
        (container, controls, find)
    }

    /// Shows the paragraph style and marks at the cursor in the formatting panel.
    fn sync_format_controls(&self) {
        let style = self.editor.current_style();
        let marks = self.editor.active_marks();
        let link = self.editor.link_at_cursor().is_some();
        for (control, button) in &self.format_controls {
            let active = match control {
                FormatControl::Style(s) => *s == style,
                FormatControl::Mark(m) => marks.contains(m),
                FormatControl::Link => link,
            };
            if button.is_active() != active {
                button.set_active(active);
            }
        }
    }

    /// The note fills the window: folders and notes columns are hidden (not full screen).
    fn set_expanded(self: &Rc<Self>, expanded: bool) {
        if expanded {
            if self.saved_layout.get().is_none() {
                self.saved_layout.set(Some((
                    self.outer.is_collapsed(),
                    self.outer.shows_sidebar(),
                    self.inner.is_collapsed(),
                )));
            }
            self.outer.set_collapsed(true);
            self.outer.set_show_sidebar(false);
            self.inner.set_collapsed(true);
            self.inner.set_show_content(true);
            self.editor_header.set_show_back_button(false);
            self.expand_button.set_icon_name("view-restore-symbolic");
            self.expand_button
                .set_tooltip_text(Some("Show Folders and Notes"));
        } else {
            if let Some((outer_collapsed, sidebar_shown, inner_collapsed)) =
                self.saved_layout.take()
            {
                self.inner.set_collapsed(inner_collapsed);
                self.outer.set_collapsed(outer_collapsed);
                self.outer.set_show_sidebar(sidebar_shown);
            }
            self.editor_header.set_show_back_button(true);
            self.expand_button.set_icon_name("view-fullscreen-symbolic");
            self.expand_button.set_tooltip_text(Some("Expand Note"));
        }
        if self.expand_button.is_active() != expanded {
            self.expand_button.set_active(expanded);
        }
    }

    fn connect(self: &Rc<Self>) {
        // Rows open on activation (click, Enter), not on selection changes: rebuilding a list
        // moves keyboard focus, which would otherwise select and open an unrelated row.
        let this = Rc::downgrade(self);
        self.sidebar.connect_row_activated(move |_, row| {
            let Some(this) = this.upgrade() else {
                return;
            };
            let item = this
                .sidebar_items
                .borrow()
                .get(row.index() as usize)
                .cloned()
                .flatten();
            if let Some(item) = item {
                this.search_bar.set_search_mode(false);
                if item.clipboard {
                    this.show_clipboard();
                } else {
                    this.select_filter(item.filter);
                }
                if this.outer.is_collapsed() {
                    this.outer.set_show_sidebar(false);
                }
            }
        });

        // Rows are built when they scroll into view.
        let this = Rc::downgrade(self);
        self.list.set_build_row(move |entry| match this.upgrade() {
            Some(this) => this.build_row(entry),
            None => gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast(),
        });
        // Enter on a row.
        let this = Rc::downgrade(self);
        self.list.view.connect_activate(move |_, position| {
            if let Some(this) = this.upgrade() {
                this.activate_position(position as usize);
            }
        });
        // Moving through the list with the arrow keys selects a row: show its note at once
        // (with Shift the keys extend the selection instead).
        let this = Rc::downgrade(self);
        self.list.connect_user_selection(move |position| {
            if let Some(this) = this.upgrade() {
                this.click_position(position, false, false);
            }
        });

        let this = Rc::downgrade(self);
        self.search_entry.connect_search_changed(move |entry| {
            let Some(this) = this.upgrade() else { return };
            if entry.text().is_empty() {
                this.refresh_list();
            } else {
                this.show_search(&entry.text());
            }
        });
        let this = Rc::downgrade(self);
        self.search_bar
            .revealer
            .connect_reveal_child_notify(move |bar| {
                let Some(this) = this.upgrade() else { return };
                if bar.reveals_child() {
                    this.list.view.add_css_class("searching");
                } else {
                    this.list.view.remove_css_class("searching");
                    this.search_entry.set_text("");
                    this.refresh_list();
                }
            });
        // Enter / Tab and Ctrl+G (the entry's next-match) step to the next hit, with Shift back.
        let this = Rc::downgrade(self);
        self.search_entry.connect_activate(move |_| {
            if let Some(this) = this.upgrade() {
                this.step_search(1);
            }
        });
        for (forward, delta) in [(true, 1), (false, -1)] {
            let this = Rc::downgrade(self);
            let step = move || {
                if let Some(this) = this.upgrade() {
                    this.step_search(delta);
                }
            };
            if forward {
                self.search_entry.connect_next_match(move |_| step());
            } else {
                self.search_entry.connect_previous_match(move |_| step());
            }
        }
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            let shift = modifiers.contains(gdk::ModifierType::SHIFT_MASK);
            let delta = match key {
                gdk::Key::Tab | gdk::Key::KP_Tab if !shift => 1,
                gdk::Key::ISO_Left_Tab | gdk::Key::Tab | gdk::Key::KP_Tab => -1,
                gdk::Key::Return | gdk::Key::KP_Enter if shift => -1,
                _ => return glib::Propagation::Proceed,
            };
            if this.search_entry.text().trim().is_empty() {
                return glib::Propagation::Proceed;
            }
            this.step_search(delta);
            glib::Propagation::Stop
        });
        self.search_entry.add_controller(keys);
        let this = Rc::downgrade(self);
        self.search_entry.connect_stop_search(move |_| {
            if let Some(this) = this.upgrade() {
                this.search_bar.set_search_mode(false);
            }
        });

        let this = Rc::downgrade(self);
        self.editor.connect_changed(move || {
            if let Some(this) = this.upgrade() {
                this.schedule_save();
                if this.find.revealer.reveals_child() {
                    this.refresh_find();
                }
            }
        });

        let this = Rc::downgrade(self);
        self.find.toggle.connect_toggled(move |toggle| {
            if let Some(this) = this.upgrade() {
                this.set_find_open(toggle.is_active());
            }
        });
        let this = Rc::downgrade(self);
        self.find.entry.connect_search_changed(move |_| {
            if let Some(this) = this.upgrade() {
                this.refresh_find();
            }
        });
        for (signal_next, delta) in [(true, 1), (false, -1)] {
            let this = Rc::downgrade(self);
            let step = move || {
                if let Some(this) = this.upgrade() {
                    let (i, n) = this.editor.find_step(delta);
                    this.find
                        .count
                        .set_label(&find_label(&this.find.entry.text(), i, n));
                }
            };
            if signal_next {
                self.find.entry.connect_activate(move |_| step());
            } else {
                self.find.entry.connect_previous_match(move |_| step());
            }
        }
        let keys = gtk::EventControllerKey::new();
        let this = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, modifiers| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key == gdk::Key::Return && modifiers.contains(gdk::ModifierType::SHIFT_MASK) {
                let (i, n) = this.editor.find_step(-1);
                this.find
                    .count
                    .set_label(&find_label(&this.find.entry.text(), i, n));
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.find.entry.add_controller(keys);
        let this = Rc::downgrade(self);
        self.find.entry.connect_stop_search(move |_| {
            if let Some(this) = this.upgrade() {
                this.find.toggle.set_active(false);
            }
        });

        // Ctrl + scroll in the note zooms the text.
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::downgrade(self);
        scroll.connect_scroll(move |controller, _, dy| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !controller
                .current_event_state()
                .contains(gdk::ModifierType::CONTROL_MASK)
            {
                return glib::Propagation::Proceed;
            }
            if dy < 0.0 {
                this.step_zoom(1);
            } else if dy > 0.0 {
                this.step_zoom(-1);
            }
            glib::Propagation::Stop
        });
        self.editor.widget.add_controller(scroll);

        // Delete in the note list moves the selected notes to Recently Deleted.
        let list_keys = gtk::EventControllerKey::new();
        let this = Rc::downgrade(self);
        list_keys.connect_key_pressed(move |_, key, _, _| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key != gdk::Key::Delete || *this.filter.borrow() == NoteFilter::Trash {
                return glib::Propagation::Proceed;
            }
            let ids = this.selected_note_ids();
            if !ids.is_empty() {
                this.trash_notes(&ids);
            }
            glib::Propagation::Stop
        });
        // Clicks on note rows select like a file browser; GTK's own handling (which ignores the
        // modifiers when rows activate on a single click) never sees them. Claimed only on
        // release, so dragging rows still works.
        let rows_click = gtk::GestureClick::builder()
            .button(1)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let this = Rc::downgrade(self);
        rows_click.connect_released(move |gesture, _, x, y| {
            let Some(this) = this.upgrade() else { return };
            gesture.set_state(gtk::EventSequenceState::Claimed);
            let state = gesture.current_event_state();
            let position = this
                .list
                .view
                .pick(x, y, gtk::PickFlags::DEFAULT)
                .and_then(|w| this.list.key_of(&w))
                .and_then(|key| this.list.position(&key));
            match position {
                Some(p) if p >= this.list_items.borrow().len() => this.activate_search_clip(p),
                Some(p) => this.click_position(
                    p,
                    state.contains(gdk::ModifierType::CONTROL_MASK),
                    state.contains(gdk::ModifierType::SHIFT_MASK),
                ),
                None => this.collapse_selection(),
            }
        });
        self.list.view.add_controller(rows_click);

        // A click anywhere else in the window ends a multiple selection.
        let outside_click = gtk::GestureClick::builder()
            .button(0)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let this = Rc::downgrade(self);
        outside_click.connect_pressed(move |gesture, _, x, y| {
            let Some(this) = this.upgrade() else { return };
            // Popovers (the right-click menu) and dialogs have their own surface.
            let surface = gesture.current_event().and_then(|e| e.surface());
            if surface.is_none() || surface != this.window.surface() {
                return;
            }
            let picked = this.window.pick(x, y, gtk::PickFlags::DEFAULT);
            // Leaving the note (a click in the folders or notes column): it gives up the focus,
            // so the text cursor goes away and Ctrl+F searches all notes again.
            let in_note = picked
                .as_ref()
                .is_some_and(|w| w.is_ancestor(&this.editor_page));
            let focus_in_note = gtk::prelude::GtkWindowExt::focus(&this.window)
                .is_some_and(|f| f.is_ancestor(&this.editor_page));
            if !in_note && focus_in_note {
                gtk::prelude::GtkWindowExt::set_focus(&this.window, None::<&gtk::Widget>);
            }
            let on_row = picked.is_some_and(|w| this.list.key_of(&w).is_some());
            if !on_row {
                this.collapse_selection();
            }
        });
        self.window.add_controller(outside_click);

        let this = Rc::downgrade(self);
        self.pin_action.connect_change_state(move |action, value| {
            let (Some(this), Some(pinned)) = (this.upgrade(), value.and_then(|v| v.get::<bool>()))
            else {
                return;
            };
            action.set_state(&pinned.to_variant());
            let Some(id) = this.current.borrow().clone() else {
                return;
            };
            let result = this.session.borrow_mut().store.set_pinned(&id, pinned);
            this.report(result);
            this.refresh_list();
        });
        self.window.add_action(&self.pin_action);

        let editor = self.editor.clone();
        self.undo_button.connect_clicked(move |_| editor.undo());
        let editor = self.editor.clone();
        self.redo_button.connect_clicked(move |_| editor.redo());
        let this = Rc::downgrade(self);
        self.expand_button.connect_toggled(move |button| {
            if let Some(this) = this.upgrade() {
                this.set_expanded(button.is_active());
            }
        });
        let this = Rc::downgrade(self);
        self.editor.connect_state_changed(move || {
            if let Some(this) = this.upgrade() {
                this.sync_format_controls();
            }
        });

        let this = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(this) = this.upgrade() {
                this.leave_current_note();
                // Undo ends with the app: drop the bytes kept for it.
                let _ = this
                    .session
                    .borrow_mut()
                    .store
                    .forget_deleted_attachment_bytes(None);
            }
            glib::Propagation::Proceed
        });
    }

    // region Actions

    fn install_actions(self: &Rc<Self>, app: &adw::Application) {
        let add = |name: &str, accels: &[&str], f: WindowAction| {
            let action = gio::SimpleAction::new(name, None);
            let this = Rc::downgrade(self);
            action.connect_activate(move |_, _| {
                if let Some(this) = this.upgrade() {
                    f(&this);
                }
            });
            self.window.add_action(&action);
            if !accels.is_empty() {
                app.set_accels_for_action(&format!("win.{name}"), accels);
            }
        };
        add("new-note", &["<Ctrl>n"], Box::new(|w| w.new_note()));
        add(
            "new-folder",
            &["<Ctrl><Shift>n"],
            Box::new(|w| w.new_folder_dialog(None)),
        );
        add(
            "search",
            &["<Ctrl>f"],
            Box::new(|w| {
                // In an open note: find in the note; in the folders or notes column: search notes.
                let in_note = gtk::prelude::GtkWindowExt::focus(&w.window)
                    .is_some_and(|f| f.is_ancestor(&w.editor_page));
                if in_note && w.can_edit_current() {
                    if w.find.toggle.is_active() {
                        w.find.entry.grab_focus();
                    } else {
                        w.find.toggle.set_active(true);
                    }
                } else {
                    w.open_search();
                }
            }),
        );
        add(
            "search-all",
            &["<Ctrl><Shift>f"],
            Box::new(|w| w.open_search()),
        );
        // F3: the next hit of the notes search while it is open, else of find in note.
        for (name, accel, delta) in [("find-next", "F3", 1), ("find-previous", "<Shift>F3", -1)] {
            add(
                name,
                &[accel],
                Box::new(move |w| {
                    if w.search_bar.is_search_mode() && !w.search_entry.text().is_empty() {
                        w.step_search(delta);
                    } else if w.find.revealer.reveals_child() {
                        let (i, n) = w.editor.find_step(delta);
                        w.find
                            .count
                            .set_label(&find_label(&w.find.entry.text(), i, n));
                    }
                }),
            );
        }
        add(
            "zoom-in",
            &["<Ctrl>plus", "<Ctrl>equal"],
            Box::new(|w| w.step_zoom(1)),
        );
        add("zoom-out", &["<Ctrl>minus"], Box::new(|w| w.step_zoom(-1)));
        add(
            "zoom-reset",
            &["<Ctrl>0"],
            Box::new(|w| w.set_zoom(crate::editor::DEFAULT_ZOOM)),
        );
        let this = Rc::downgrade(self);
        self.zoom_action.connect_change_state(move |_, value| {
            let (Some(this), Some(level)) = (this.upgrade(), value.and_then(|v| v.get::<String>()))
            else {
                return;
            };
            if let Ok(percent) = level.parse::<f64>() {
                this.set_zoom(percent / 100.0);
            }
        });
        self.window.add_action(&self.zoom_action);
        add(
            "delete-note",
            &["<Ctrl>Delete"],
            Box::new(|w| w.trash_current()),
        );
        add("duplicate-note", &[], Box::new(|w| w.duplicate_current()));
        add("restore-note", &[], Box::new(|w| w.restore_current()));
        add(
            "delete-forever",
            &[],
            Box::new(|w| w.delete_current_forever()),
        );
        add("empty-trash", &[], Box::new(|w| w.empty_trash()));
        add("export-note", &[], Box::new(|w| w.export_note()));
        add("export-markdown", &[], Box::new(|w| w.export_markdown()));
        add("import-note", &[], Box::new(|w| w.import_note()));
        add("import-backup", &[], Box::new(|w| w.import_backup()));
        add("export-backup", &[], Box::new(|w| w.export_backup_dialog()));
        add("sync", &[], Box::new(|w| w.show_sync_dialog()));
        add(
            "settings",
            &["<Ctrl>comma"],
            Box::new(|w| w.show_settings_dialog()),
        );
        add(
            "bold",
            &["<Ctrl>b"],
            Box::new(|w| w.editor.toggle_mark(Mark::Bold)),
        );
        add(
            "italic",
            &["<Ctrl>i"],
            Box::new(|w| w.editor.toggle_mark(Mark::Italic)),
        );
        add(
            "underline",
            &["<Ctrl>u"],
            Box::new(|w| w.editor.toggle_mark(Mark::Underline)),
        );
        add("link", &["<Ctrl>k"], Box::new(|w| w.link_dialog()));
        add(
            "formula",
            &["<Ctrl>m"],
            Box::new(|w| {
                if w.can_edit_current() {
                    w.editor.new_formula();
                }
            }),
        );
        add("insert-image", &[], Box::new(|w| w.insert_image()));
        add("insert-file", &[], Box::new(|w| w.insert_file()));
        add("insert-table", &[], Box::new(|w| w.insert_table()));
        add("draw", &[], Box::new(|w| w.open_drawing()));
        add(
            "toggle-expand",
            &["F11", "<Ctrl><Shift>e"],
            Box::new(|w| {
                if w.current.borrow().is_some() {
                    w.set_expanded(!w.expand_button.is_active());
                }
            }),
        );
        add(
            "insert-divider",
            &[],
            Box::new(|w| {
                w.editor
                    .insert_block(Block::Divider(DividerBlock { id: String::new() }))
            }),
        );

        // Note list selection (right-click menu, Delete key).
        let context = |w: &Rc<Window>| w.context_notes.borrow().clone();
        add(
            "notes-pin",
            &[],
            Box::new(move |w| w.set_notes_pinned(&context(w), true)),
        );
        add(
            "notes-unpin",
            &[],
            Box::new(move |w| w.set_notes_pinned(&context(w), false)),
        );
        add(
            "notes-delete",
            &[],
            Box::new(move |w| w.trash_notes(&context(w))),
        );
        add(
            "notes-restore",
            &[],
            Box::new(move |w| w.restore_notes(&context(w))),
        );
        add(
            "notes-delete-forever",
            &[],
            Box::new(move |w| w.delete_notes_forever(&context(w))),
        );
        add(
            "notes-undo-trash",
            &[],
            Box::new(|w| {
                let ids = w.last_trashed.take();
                w.restore_notes(&ids);
            }),
        );

        let with_folder = |name: &str, f: FolderAction| {
            let action = gio::SimpleAction::new(name, Some(glib::VariantTy::STRING));
            let this = Rc::downgrade(self);
            action.connect_activate(move |_, param| {
                let (Some(this), Some(id)) = (
                    this.upgrade(),
                    param.and_then(|p| p.str().map(str::to_owned)),
                ) else {
                    return;
                };
                f(&this, id);
            });
            self.window.add_action(&action);
        };
        with_folder(
            "rename-folder",
            Box::new(|w, id| w.rename_folder_dialog(id)),
        );
        with_folder("folder-up", Box::new(|w, id| w.step_folder(&id, -1)));
        with_folder("folder-down", Box::new(|w, id| w.step_folder(&id, 1)));
        with_folder(
            "delete-folder",
            Box::new(|w, id| w.delete_folder_dialog(id)),
        );
        with_folder(
            "new-subfolder",
            Box::new(|w, id| w.new_folder_dialog(Some(id))),
        );
        with_folder(
            "notes-move",
            Box::new(|w, id| {
                let ids = w.context_notes.borrow().clone();
                w.move_notes(&ids, if id.is_empty() { None } else { Some(id) });
            }),
        );
        with_folder(
            "move-note",
            Box::new(|w, id| w.move_current(if id.is_empty() { None } else { Some(id) })),
        );
    }

    // endregion

    // region Sidebar

    fn refresh_sidebar(self: &Rc<Self>) {
        let (clip_count, counts, folders, smart, tags) = {
            let session = self.session.borrow();
            let store = &session.store;
            (
                store.clips().map(|c| c.len() as u32).unwrap_or(0),
                store.counts().unwrap_or_default(),
                store.folders().unwrap_or_default(),
                store.smart_folders().unwrap_or_default(),
                store.tags().unwrap_or_default(),
            )
        };
        self.updating.set(true);
        self.sidebar.remove_all();
        let mut items: Vec<Option<SidebarItem>> = Vec::new();
        let add_row = |items: &mut Vec<Option<SidebarItem>>,
                       icon: Option<&str>,
                       title: &str,
                       count: Option<u32>,
                       depth: usize,
                       filter: NoteFilter,
                       folder_id: Option<&str>,
                       expanded: Option<bool>| {
            let row_box = gtk::Box::builder()
                .spacing(10)
                .margin_start(depth as i32 * 16)
                .build();
            match icon {
                Some(icon) => row_box.append(&gtk::Image::from_icon_name(icon)),
                None => row_box.append(
                    &gtk::Label::builder()
                        .label("#")
                        .width_chars(2)
                        .css_classes(["dim-label"])
                        .build(),
                ),
            }
            row_box.append(
                &gtk::Label::builder()
                    .label(title)
                    .xalign(0.0)
                    .hexpand(true)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            );
            if let Some(count) = count.filter(|c| *c > 0) {
                row_box.append(
                    &gtk::Label::builder()
                        .label(count.to_string())
                        .css_classes(["dim-label", "numeric"])
                        .build(),
                );
            }
            // Folders with subfolders fold them away (the arrow after the count).
            if let (Some(expanded), Some(id)) = (expanded, folder_id) {
                let toggle = gtk::Button::builder()
                    .icon_name(if expanded {
                        "pan-down-symbolic"
                    } else {
                        "pan-end-symbolic"
                    })
                    .tooltip_text(if expanded {
                        "Hide Subfolders"
                    } else {
                        "Show Subfolders"
                    })
                    .css_classes(["flat", "circular", "folder-expander"])
                    .valign(gtk::Align::Center)
                    .build();
                let (this, id) = (Rc::downgrade(self), id.to_owned());
                toggle.connect_clicked(move |_| {
                    if let Some(this) = this.upgrade() {
                        this.set_folder_expanded(&id, !expanded);
                    }
                });
                row_box.append(&toggle);
            }
            let row = gtk::ListBoxRow::builder().child(&row_box).build();
            if let Some(id) = folder_id {
                self.attach_folder_menu(&row, id);
                self.attach_folder_drag(&row, id);
            }
            if matches!(filter, NoteFilter::Folder(_) | NoteFilter::Trash) {
                self.attach_drop_target(&row, &filter, folder_id);
            }
            self.sidebar.append(&row);
            items.push(Some(SidebarItem {
                filter,
                title: title.to_owned(),
                clipboard: false,
            }));
        };
        let add_header = |items: &mut Vec<Option<SidebarItem>>, title: &str| {
            let label = gtk::Label::builder()
                .label(title)
                .xalign(0.0)
                .css_classes(["heading", "dim-label"])
                .margin_top(12)
                .build();
            let row = gtk::ListBoxRow::builder()
                .child(&label)
                .selectable(false)
                .activatable(false)
                .build();
            self.sidebar.append(&row);
            items.push(None);
        };

        add_row(
            &mut items,
            Some("edit-paste-symbolic"),
            "Clipboard",
            Some(clip_count),
            0,
            NoteFilter::All,
            None,
            None,
        );
        if let Some(Some(item)) = items.last_mut() {
            item.clipboard = true;
        }
        add_header(&mut items, "");
        add_row(
            &mut items,
            Some("folders-symbolic"),
            "All Notes",
            Some(counts.all),
            0,
            NoteFilter::All,
            None,
            None,
        );
        add_row(
            &mut items,
            Some("view-list-symbolic"),
            "Notes",
            Some(counts.default_folder),
            0,
            NoteFilter::Folder(None),
            None,
            None,
        );
        // Folders as a tree, each followed by its children.
        fn walk(
            parent: Option<&str>,
            depth: usize,
            folders: &[opennotes_app::opennotes_store::FolderInfo],
            out: &mut Vec<(usize, opennotes_app::opennotes_store::FolderInfo)>,
        ) {
            for f in folders
                .iter()
                .filter(|f| f.folder.parent_id.as_deref() == parent)
            {
                out.push((depth, f.clone()));
                walk(Some(&f.folder.id), depth + 1, folders, out);
            }
        }
        let mut ordered = Vec::new();
        walk(None, 0, &folders, &mut ordered);
        // Folders whose parent is missing are shown at the top level.
        for f in &folders {
            if !ordered.iter().any(|(_, o)| o.folder.id == f.folder.id) {
                ordered.push((0, f.clone()));
            }
        }
        let expanded_ids = self.prefs.borrow().expanded_folders.clone();
        // Below a folded folder, its subtree is left out.
        let mut hide_below: Option<usize> = None;
        for (depth, f) in &ordered {
            if let Some(folded) = hide_below {
                if *depth > folded {
                    continue;
                }
                hide_below = None;
            }
            let has_children = folders
                .iter()
                .any(|c| c.folder.parent_id.as_deref() == Some(&f.folder.id));
            let expanded = expanded_ids.contains(&f.folder.id);
            if has_children && !expanded {
                hide_below = Some(*depth);
            }
            add_row(
                &mut items,
                Some("folder-symbolic"),
                &f.folder.name,
                Some(if self.settings.borrow().show_subfolder_notes() {
                    f.note_count
                } else {
                    f.direct_count
                }),
                *depth,
                NoteFilter::Folder(Some(f.folder.id.clone())),
                Some(&f.folder.id),
                has_children.then_some(expanded),
            );
        }
        if !smart.is_empty() {
            add_header(&mut items, "Smart Folders");
            for s in &smart {
                add_row(
                    &mut items,
                    Some("folder-saved-search-symbolic"),
                    &s.folder.name,
                    Some(s.note_count),
                    0,
                    NoteFilter::Smart(s.folder.id.clone()),
                    None,
                    None,
                );
            }
        }
        if !tags.is_empty() {
            add_header(&mut items, "Tags");
            for t in &tags {
                add_row(
                    &mut items,
                    None,
                    &t.tag,
                    Some(t.note_count),
                    0,
                    NoteFilter::Tag(t.tag.clone()),
                    None,
                    None,
                );
            }
        }
        add_header(&mut items, "");
        add_row(
            &mut items,
            Some("user-trash-symbolic"),
            "Recently Deleted",
            Some(counts.trash),
            0,
            NoteFilter::Trash,
            None,
            None,
        );

        let selected = self.filter.borrow().clone();
        let clipboard = self.clipboard_shown.get();
        if let Some(index) = items.iter().position(|i| {
            i.as_ref()
                .is_some_and(|i| i.clipboard == clipboard && (clipboard || i.filter == selected))
        }) {
            self.sidebar
                .select_row(self.sidebar.row_at_index(index as i32).as_ref());
        }
        *self.sidebar_items.borrow_mut() = items;
        self.updating.set(false);
    }

    fn attach_folder_menu(self: &Rc<Self>, row: &gtk::ListBoxRow, folder_id: &str) {
        let menu = gio::Menu::new();
        let target = glib::Variant::from(folder_id);
        let item = |label: &str, action: &str| {
            let i = gio::MenuItem::new(Some(label), None);
            i.set_action_and_target_value(Some(action), Some(&target));
            menu.append_item(&i);
        };
        item("New Subfolder…", "win.new-subfolder");
        item("Rename…", "win.rename-folder");
        item("Move Up", "win.folder-up");
        item("Move Down", "win.folder-down");
        item("Delete…", "win.delete-folder");
        let click = gtk::GestureClick::builder()
            .button(gdk::BUTTON_SECONDARY)
            .build();
        let row_ref = row.downgrade();
        click.connect_pressed(move |_, _, x, y| {
            let Some(row) = row_ref.upgrade() else { return };
            // Created on demand and unparented when closed, so rows can be rebuilt freely.
            let popover = gtk::PopoverMenu::from_model(Some(&menu));
            popover.set_parent(&row);
            popover.set_has_arrow(false);
            popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
            popover.connect_closed(|p| {
                let p = p.clone();
                glib::idle_add_local_once(move || p.unparent());
            });
            popover.popup();
        });
        row.add_controller(click);
    }

    /// Notes can be dragged from the list onto folders, "Notes" and "Recently Deleted"; folders
    /// onto folders (upper / lower edge: before / after it, middle: into it) and onto "Notes"
    /// (to the top level).
    fn attach_drop_target(
        self: &Rc<Self>,
        row: &gtk::ListBoxRow,
        filter: &NoteFilter,
        folder_id: Option<&str>,
    ) {
        let target = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        // Where a dragged folder would land, shown as a line above or below the row.
        let place = |y: f64, row: &gtk::ListBoxRow| -> FolderDrop {
            let h = row.height().max(1) as f64;
            if y < h * 0.3 {
                FolderDrop::Before
            } else if y > h * 0.7 {
                FolderDrop::After
            } else {
                FolderDrop::Into
            }
        };
        let is_folder_drag = |target: &gtk::DropTarget| {
            target
                .value()
                .and_then(|v| v.get::<String>().ok())
                .is_some_and(|v| v.starts_with(FOLDER_DRAG))
        };
        let row_ref = row.downgrade();
        let has_folder = folder_id.is_some();
        target.connect_motion(move |target, _, y| {
            if let Some(row) = row_ref.upgrade() {
                row.remove_css_class("drop-before");
                row.remove_css_class("drop-after");
                if has_folder && is_folder_drag(target) {
                    match place(y, &row) {
                        FolderDrop::Before => row.add_css_class("drop-before"),
                        FolderDrop::After => row.add_css_class("drop-after"),
                        FolderDrop::Into => {}
                    }
                }
            }
            gdk::DragAction::MOVE
        });
        let row_ref = row.downgrade();
        target.connect_leave(move |_| {
            if let Some(row) = row_ref.upgrade() {
                row.remove_css_class("drop-before");
                row.remove_css_class("drop-after");
            }
        });
        let this = Rc::downgrade(self);
        let filter = filter.clone();
        let folder_id = folder_id.map(str::to_owned);
        let row_ref = row.downgrade();
        target.connect_drop(move |_, value, _, y| {
            let (Some(this), Ok(text)) = (this.upgrade(), value.get::<String>()) else {
                return false;
            };
            if let Some(moved) = text.strip_prefix(FOLDER_DRAG) {
                let moved = moved.to_owned();
                // After the drop has finished: the sidebar is rebuilt.
                let place = match (&folder_id, row_ref.upgrade()) {
                    (Some(target), Some(row)) => Some((target.clone(), place(y, &row))),
                    (None, _) if filter == NoteFilter::Folder(None) => None,
                    _ => return false,
                };
                glib::idle_add_local_once(move || this.drop_folder(&moved, place));
                return true;
            }
            let ids: Vec<String> = text.lines().map(str::to_owned).collect();
            this.drop_notes(&ids, &filter);
            true
        });
        row.add_controller(target);
    }

    fn attach_folder_drag(self: &Rc<Self>, row: &gtk::ListBoxRow, folder_id: &str) {
        let source = gtk::DragSource::builder()
            .actions(gdk::DragAction::MOVE)
            .content(&gdk::ContentProvider::for_value(
                &format!("{FOLDER_DRAG}{folder_id}").to_value(),
            ))
            .build();
        let row_ref = row.downgrade();
        source.connect_drag_begin(move |source, _| {
            if let Some(row) = row_ref.upgrade() {
                source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), 0, 0);
            }
        });
        row.add_controller(source);
    }

    /// Places a dragged folder relative to `place`'s folder, or at the end of the top level.
    fn drop_folder(self: &Rc<Self>, id: &str, place: Option<(String, FolderDrop)>) {
        if place.as_ref().is_some_and(|(target, _)| target == id) {
            return;
        }
        let result = (|| -> Result<(), StoreError> {
            let mut session = self.session.borrow_mut();
            let store = &mut session.store;
            let folders = store.folders()?;
            let parent_of = |fid: &str| {
                folders
                    .iter()
                    .find(|f| f.folder.id == fid)
                    .and_then(|f| f.folder.parent_id.clone())
            };
            let (parent, anchor) = match &place {
                None => (None, None),
                Some((target, FolderDrop::Into)) => (Some(target.clone()), None),
                Some((target, drop)) => (parent_of(target), Some((target.clone(), *drop))),
            };
            store.move_folder(id, parent.as_deref())?;
            if store.folder(id)?.parent_id != parent {
                return Ok(()); // would have put the folder inside itself
            }
            let siblings: Vec<String> = store
                .folders()?
                .into_iter()
                .filter(|f| f.folder.parent_id == parent && f.folder.id != id)
                .map(|f| f.folder.id)
                .collect();
            let index = match anchor {
                Some((target, drop)) => {
                    let at = siblings
                        .iter()
                        .position(|f| *f == target)
                        .unwrap_or(siblings.len());
                    at + usize::from(drop == FolderDrop::After)
                }
                None => siblings.len(),
            };
            store.reorder_folder(id, index)
        })();
        if let Err(e) = result {
            self.toast(&e.to_string());
        }
        // A folder dropped into another stays in sight.
        if let Some((target, FolderDrop::Into)) = &place {
            self.update_prefs(|p| {
                p.expanded_folders.insert(target.clone());
            });
        }
        self.refresh_sidebar();
        self.refresh_list();
    }

    /// Shows or hides a folder's subfolders in the sidebar (a device preference).
    fn set_folder_expanded(self: &Rc<Self>, id: &str, expanded: bool) {
        self.update_prefs(|p| {
            if expanded {
                p.expanded_folders.insert(id.to_owned());
            } else {
                p.expanded_folders.remove(id);
            }
        });
        self.refresh_sidebar();
    }

    /// "Move Up" / "Move Down": one place among the folder's siblings.
    fn step_folder(self: &Rc<Self>, id: &str, delta: i32) {
        let result = (|| -> Result<(), StoreError> {
            let mut session = self.session.borrow_mut();
            let store = &mut session.store;
            let parent = store.folder(id)?.parent_id;
            let siblings: Vec<String> = store
                .folders()?
                .into_iter()
                .filter(|f| f.folder.parent_id == parent)
                .map(|f| f.folder.id)
                .collect();
            let Some(at) = siblings.iter().position(|f| f == id) else {
                return Ok(());
            };
            let to = (at as i32 + delta).clamp(0, siblings.len() as i32 - 1) as usize;
            store.reorder_folder(id, to)
        })();
        if let Err(e) = result {
            self.toast(&e.to_string());
        }
        self.refresh_sidebar();
    }

    /// Dragging a selected note drags all selected notes (ids joined by newlines).
    fn attach_drag_source(self: &Rc<Self>, row: &gtk::Widget, note_id: &str) {
        let source = gtk::DragSource::builder()
            .actions(gdk::DragAction::MOVE)
            .build();
        let id = note_id.to_owned();
        let this = Rc::downgrade(self);
        source.connect_prepare(move |_, _, _| {
            let selected = |this: &Rc<Window>| {
                this.list
                    .note_position(&id)
                    .is_some_and(|p| this.list.is_selected(p))
            };
            let ids = match this.upgrade() {
                Some(this) if selected(&this) => this.selected_note_ids(),
                _ => vec![id.clone()],
            };
            Some(gdk::ContentProvider::for_value(&ids.join("\n").to_value()))
        });
        let row_ref = row.downgrade();
        source.connect_drag_begin(move |source, _| {
            if let Some(row) = row_ref.upgrade() {
                source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), 0, 0);
            }
        });
        row.add_controller(source);
    }

    fn drop_notes(self: &Rc<Self>, ids: &[String], target: &NoteFilter) {
        match target {
            NoteFilter::Folder(folder) => self.move_notes(ids, folder.clone()),
            NoteFilter::Trash => self.trash_notes(ids),
            _ => {}
        }
    }

    /// A left click on a note row: Ctrl toggles the row, Shift selects the range from the
    /// anchor (Ctrl+Shift adds it), a plain click selects only this note and opens it.
    fn click_position(self: &Rc<Self>, index: usize, ctrl: bool, shift: bool) {
        let Some(id) = self.list_items.borrow().get(index).map(|n| n.id.clone()) else {
            return;
        };
        if shift {
            let anchor = self
                .select_anchor
                .borrow()
                .as_ref()
                .or(self.current.borrow().as_ref())
                .and_then(|a| self.list_items.borrow().iter().position(|n| &n.id == a))
                .unwrap_or(index);
            if !ctrl {
                self.list.unselect_all();
            }
            for i in anchor.min(index)..=anchor.max(index) {
                self.list.select(i, false);
            }
            return;
        }
        *self.select_anchor.borrow_mut() = Some(id.clone());
        if ctrl {
            if self.list.is_selected(index) {
                self.list.unselect(index);
            } else {
                self.list.select(index, false);
            }
            return;
        }
        // Open first: saving the previous note rebuilds the list and selects the open note.
        self.open_note(&id);
        self.inner.set_show_content(true);
        // By id: saving the previous note may have moved the rows.
        if let Some(position) = self.list.note_position(&id) {
            self.list.select(position, true);
            // Keep the keyboard in the list.
            self.list.focus(position);
        }
    }

    /// Opens a row's note (Enter, or a test); a clip row copies or previews the clip.
    fn activate_position(self: &Rc<Self>, position: usize) {
        let id = self.list_items.borrow().get(position).map(|n| n.id.clone());
        match id {
            Some(id) => {
                self.open_note(&id);
                self.inner.set_show_content(true);
            }
            None => self.activate_search_clip(position),
        }
    }

    /// Ends a multiple selection: only the open note stays selected.
    fn collapse_selection(&self) {
        if self.list.selected_positions().len() <= 1 {
            return;
        }
        let current = self.current.borrow().clone();
        match current.and_then(|c| self.list.note_position(&c)) {
            Some(p) => self.list.select(p, true),
            None => self.list.unselect_all(),
        }
    }

    /// Ids of the selected rows of the note list.
    fn selected_note_ids(&self) -> Vec<String> {
        let items = self.list_items.borrow();
        self.list
            .selected_positions()
            .into_iter()
            .filter_map(|p| items.get(p).map(|n| n.id.clone()))
            .collect()
    }

    /// Runs `f` for every note, saving the open one first; returns how many succeeded.
    fn for_notes(
        self: &Rc<Self>,
        ids: &[String],
        f: impl Fn(&mut opennotes_app::opennotes_store::Store, &str) -> Result<(), StoreError>,
    ) -> usize {
        if self
            .current
            .borrow()
            .as_ref()
            .is_some_and(|c| ids.contains(c))
        {
            self.save_now();
        }
        let mut done = 0;
        for id in ids {
            match f(&mut self.session.borrow_mut().store, id) {
                Ok(()) => done += 1,
                Err(e) => self.toast(&e.to_string()),
            }
        }
        done
    }

    /// After a bulk change: close the open note if it left the visible notes, refresh.
    fn after_bulk_change(self: &Rc<Self>, ids: &[String], removed: bool) {
        if removed
            && self
                .current
                .borrow()
                .as_ref()
                .is_some_and(|c| ids.contains(c))
        {
            self.after_note_removed();
        } else {
            self.refresh_list();
            self.refresh_sidebar();
            let current = self.current.borrow().clone();
            if let Some(id) = current {
                self.show_note(Some(id));
            }
        }
    }

    fn notes_label(count: usize) -> String {
        if count == 1 {
            "1 note".to_owned()
        } else {
            format!("{count} notes")
        }
    }

    fn move_notes(self: &Rc<Self>, ids: &[String], folder: Option<String>) {
        let done = self.for_notes(ids, |store, id| store.move_note(id, folder.as_deref()));
        let name = self.folder_label(folder.as_deref());
        self.after_bulk_change(ids, false);
        self.toast(&format!("Moved {} to {name}", Self::notes_label(done)));
    }

    fn trash_notes(self: &Rc<Self>, ids: &[String]) {
        let done = self.for_notes(ids, |store, id| store.trash_note(id));
        *self.last_trashed.borrow_mut() = ids.to_vec();
        self.after_bulk_change(ids, true);
        let toast = adw::Toast::builder()
            .title(format!(
                "Moved {} to Recently Deleted",
                Self::notes_label(done)
            ))
            .button_label("_Undo")
            .action_name("win.notes-undo-trash")
            .build();
        self.toasts.add_toast(toast);
    }

    fn set_notes_pinned(self: &Rc<Self>, ids: &[String], pinned: bool) {
        self.for_notes(ids, |store, id| store.set_pinned(id, pinned));
        self.after_bulk_change(ids, false);
    }

    fn restore_notes(self: &Rc<Self>, ids: &[String]) {
        let done = self.for_notes(ids, |store, id| store.restore_note(id));
        self.after_bulk_change(ids, true);
        self.toast(&format!("Restored {}", Self::notes_label(done)));
    }

    fn delete_notes_forever(self: &Rc<Self>, ids: &[String]) {
        let dialog = adw::AlertDialog::new(
            Some(&format!(
                "Delete {} Permanently?",
                Self::notes_label(ids.len())
            )),
            Some("This can’t be undone."),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("delete", "_Delete")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let (this, ids) = (Rc::downgrade(self), ids.to_vec());
        dialog.connect_response(Some("delete"), move |_, _| {
            if let Some(this) = this.upgrade() {
                this.for_notes(&ids, |store, id| store.delete_note_permanently(id));
                this.after_bulk_change(&ids, true);
            }
        });
        dialog.present(Some(&self.window));
    }

    /// Right click on a note row: acts on the selection if the row is part of it, otherwise
    /// selects just this row.
    fn note_context_menu(self: &Rc<Self>, row: &gtk::Widget, position: usize, x: f64, y: f64) {
        if !self.list.is_selected(position) {
            self.list.select(position, true);
        }
        let ids = self.selected_note_ids();
        if ids.is_empty() {
            return;
        }
        let in_trash = *self.filter.borrow() == NoteFilter::Trash;
        let menu = gio::Menu::new();
        if in_trash {
            menu.append(Some("_Restore"), Some("win.notes-restore"));
            menu.append(
                Some("_Delete Permanently…"),
                Some("win.notes-delete-forever"),
            );
        } else {
            let all_pinned = {
                let items = self.list_items.borrow();
                ids.iter()
                    .all(|id| items.iter().any(|n| &n.id == id && n.pinned))
            };
            menu.append(
                Some(if all_pinned { "Un_pin" } else { "_Pin" }),
                Some(if all_pinned {
                    "win.notes-unpin"
                } else {
                    "win.notes-pin"
                }),
            );
            let move_menu = gio::Menu::new();
            let notes = gio::MenuItem::new(Some("Notes"), None);
            notes.set_action_and_target_value(Some("win.notes-move"), Some(&"".to_variant()));
            move_menu.append_item(&notes);
            let folders = self.session.borrow().store.folders().unwrap_or_default();
            let labels = self.folder_labels();
            for f in folders {
                let item = gio::MenuItem::new(labels.get(&f.folder.id).map(String::as_str), None);
                item.set_action_and_target_value(
                    Some("win.notes-move"),
                    Some(&f.folder.id.to_variant()),
                );
                move_menu.append_item(&item);
            }
            menu.append_submenu(Some("_Move To"), &move_menu);
            let delete = gio::Menu::new();
            delete.append(Some("_Delete"), Some("win.notes-delete"));
            menu.append_section(None, &delete);
        }
        *self.context_notes.borrow_mut() = ids;
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(row);
        popover.set_has_arrow(false);
        popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        popover.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        popover.popup();
    }

    // endregion

    // region Note list

    fn select_filter(self: &Rc<Self>, filter: NoteFilter) {
        self.leave_current_note();
        let title = self
            .sidebar_items
            .borrow()
            .iter()
            .flatten()
            .find(|i| !i.clipboard && i.filter == filter)
            .map(|i| i.title.clone())
            .unwrap_or_else(|| "All Notes".into());
        self.list_title.set_title(&title);
        *self.filter.borrow_mut() = filter;
        self.clipboard_shown.set(false);
        self.content_stack.set_visible_child_name("notes");
        self.sync_view_actions();
        self.refresh_list();
        self.show_note(None);
    }

    /// Sort and group of the current list.
    fn view(&self) -> ListView {
        self.settings
            .borrow()
            .view(&self.filter.borrow().list_key())
    }

    /// The menu shows the current list's view and the synced settings.
    fn sync_view_actions(&self) {
        let view = self.view();
        let settings = self.settings.borrow();
        self.sort_action.set_state(&view.sort.as_str().to_variant());
        self.group_action.set_state(&view.group.to_variant());
        self.subfolder_notes_action
            .set_state(&settings.show_subfolder_notes().to_variant());
        let lifetime = settings.clip_lifetime_minutes();
        self.clip_lifetime_action
            .set_state(&lifetime.to_string().to_variant());
        self.clipboard.set_lifetime(lifetime);
        self.start_with_title_action
            .set_state(&settings.start_with_title().to_variant());
        self.sort_checked_action
            .set_state(&settings.sort_checked_items().to_variant());
        self.editor
            .set_sort_checked_items(settings.sort_checked_items());
        self.clean_links_action
            .set_state(&settings.clean_links().to_variant());
        self.editor.set_clean_links(settings.clean_links());
        drop(settings);
        self.refresh_settings_dialog();
    }

    fn refresh_list(self: &Rc<Self>) {
        if !self.search_entry.text().is_empty() {
            self.show_search(&self.search_entry.text());
            return;
        }
        let filter = match self.filter.borrow().clone() {
            NoteFilter::Folder(Some(id)) if !self.settings.borrow().show_subfolder_notes() => {
                NoteFilter::FolderOnly(id)
            }
            f => f,
        };
        let notes = self.session.borrow().store.notes(&filter);
        match notes {
            Ok(mut notes) => {
                if filter != NoteFilter::Trash {
                    sort_notes(&mut notes, self.view().sort);
                }
                self.fill_list(notes, Vec::new())
            }
            Err(e) => self.toast(&e.to_string()),
        }
        self.sync_if_dirty();
        let count = self.list_items.borrow().len();
        self.list_title.set_subtitle(&if count == 1 {
            "1 note".to_owned()
        } else {
            format!("{count} notes")
        });
    }

    /// Search results: matching notes, then matching clipboard clips.
    fn show_search(self: &Rc<Self>, query: &str) {
        let (results, clips) = {
            let session = self.session.borrow();
            (
                session.store.search(query),
                session.store.search_clips(query).unwrap_or_default(),
            )
        };
        let results = results.unwrap_or_else(|e| {
            self.toast(&e.to_string());
            Vec::new()
        });
        let (note_count, clip_count) = (results.len(), clips.len());
        self.fill_list(results, clips);
        self.list_title
            .set_subtitle(&search_subtitle(note_count, clip_count));
    }

    /// A clip among the search results (list row `index`): copies its text or previews its file,
    /// as on the clipboard page.
    fn activate_search_clip(self: &Rc<Self>, index: usize) {
        let clip = match self.list.entries().get(index).map(|e| &e.kind) {
            Some(EntryKind::Clip { clip, .. }) => clip.clone(),
            _ => return,
        };
        if clip.file.is_some() {
            self.preview_clip(&clip.id);
        } else {
            self.window.clipboard().set_text(&clip.text);
            self.toast("Copied");
        }
    }

    /// The row of a clip among the search results (activating it copies the text or previews
    /// the file).
    fn clip_row(&self, clip: &Clip, found: &TextMatch) -> gtk::Widget {
        let row_box = gtk::Box::builder()
            .spacing(10)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(4)
            .margin_end(4)
            .build();
        let icon = match &clip.file {
            Some(file) => gio::content_type_get_symbolic_icon(
                &gio::content_type_from_mime_type(&file.mime_type)
                    .unwrap_or_else(|| "application/octet-stream".into()),
            ),
            None => gio::ThemedIcon::new("edit-paste-symbolic").upcast(),
        };
        row_box.append(
            &gtk::Image::builder()
                .gicon(&icon)
                .pixel_size(20)
                .valign(gtk::Align::Center)
                .css_classes(["dim-label"])
                .build(),
        );
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        let line = gtk::Box::builder().spacing(8).build();
        line.append(
            &gtk::Label::builder()
                .label(marked_snippet(&found.snippet))
                .use_markup(true)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        if found.count > 1 {
            line.append(&match_count_label(found.count));
        }
        text.append(&line);
        text.append(
            &gtk::Label::builder()
                .label(if clip.file.is_some() {
                    "Clipboard · file – click to preview"
                } else {
                    "Clipboard – click to copy"
                })
                .xalign(0.0)
                .css_classes(["caption", "dim-label"])
                .build(),
        );
        row_box.append(&text);
        row_box.upcast()
    }

    fn folder_label(&self, folder_id: Option<&str>) -> String {
        match folder_id {
            None => "Notes".into(),
            Some(id) => self.folder_labels().remove(id).unwrap_or_default(),
        }
    }

    /// Every folder's path ("Work / Projects") by id, from one read of the folders (lists label
    /// many rows at once).
    fn folder_labels(&self) -> HashMap<String, String> {
        let session = self.session.borrow();
        let folders: Vec<_> = session.store.folders().unwrap_or_default();
        let parents: Vec<(String, Option<String>)> = folders
            .iter()
            .map(|f| (f.folder.id.clone(), f.folder.parent_id.clone()))
            .collect();
        let names: HashMap<&str, &str> = folders
            .iter()
            .map(|f| (f.folder.id.as_str(), f.folder.name.as_str()))
            .collect();
        folders
            .iter()
            .map(|f| {
                let path = opennotes_app::opennotes_core::folders::folder_path(
                    &f.folder.id,
                    &parents,
                    None,
                )
                .iter()
                .filter_map(|p| names.get(p.as_str()).copied())
                .collect::<Vec<_>>()
                .join(" / ");
                (f.folder.id.clone(), path)
            })
            .collect()
    }

    /// The full screen viewer on `images[index]`; images can be cropped while the note is
    /// editable (a crop comes back through the image's callback).
    fn show_images(
        self: &Rc<Self>,
        images: Vec<ImageEntry>,
        index: usize,
        start_cropping: bool,
    ) -> Option<gtk::Window> {
        let editable = self.editor.is_editable();
        let images = images
            .into_iter()
            .map(|(block, on_change)| {
                let on_change: Rc<dyn Fn(AttachmentBlock)> = Rc::from(on_change);
                // The block as it is now: every crop or drawing replaces its image.
                let current = Rc::new(RefCell::new(block));
                let (weak, shown) = (Rc::downgrade(self), current.clone());
                let load: Box<dyn Fn() -> Option<(Vec<u8>, String)>> = Box::new(move || {
                    let window = weak.upgrade()?;
                    let session = window.session.borrow();
                    let id = shown.borrow().attachment_id.clone();
                    let record = session.store.attachment(&id).ok()?;
                    let bytes = session.store.attachment_bytes(&id).ok().flatten()?;
                    Some((bytes, record.file_name))
                });
                let (weak, drawn, apply) =
                    (Rc::downgrade(self), current.clone(), on_change.clone());
                let draw = editable.then(|| {
                    Box::new(move |parent: &gtk::Window, done: Box<dyn Fn()>| {
                        let Some(window) = weak.upgrade() else {
                            return;
                        };
                        let (drawn, apply) = (drawn.clone(), apply.clone());
                        let block = drawn.borrow().clone();
                        window.draw_on_block(parent, block, move |block: AttachmentBlock| {
                            *drawn.borrow_mut() = block.clone();
                            apply(block);
                            done();
                        });
                    }) as Box<dyn Fn(&gtk::Window, Box<dyn Fn()>)>
                });
                let weak = Rc::downgrade(self);
                let crop = editable.then(|| {
                    Box::new(move |corners: Corners, finished: Box<dyn FnOnce(bool)>| {
                        let Some(window) = weak.upgrade() else {
                            return finished(false);
                        };
                        let block = current.borrow().clone();
                        let (current, toast) = (current.clone(), Rc::downgrade(&window));
                        window.crop_block_in_background(
                            &block,
                            corners,
                            on_change.clone(),
                            move |result| match result {
                                Ok(block) => {
                                    *current.borrow_mut() = block;
                                    finished(true);
                                }
                                Err(message) => {
                                    if let Some(window) = toast.upgrade() {
                                        window.toast(&message);
                                    }
                                    finished(false);
                                }
                            },
                        );
                    }) as Box<dyn Fn(Corners, Box<dyn FnOnce(bool)>)>
                });
                crate::viewer::ViewerImage { load, crop, draw }
            })
            .collect();
        crate::viewer::show(&self.window, images, index, start_cropping)
    }

    /// Crops an image block (FORMAT.md, "Cropping images"): writes the cut-out as a new
    /// attachment, hands the changed block to `apply` (the editor), saves the note and deletes
    /// the old image unless another note still uses it. Returns the changed block.
    fn crop_block(
        self: &Rc<Self>,
        block: &AttachmentBlock,
        corners: &Corners,
        apply: &dyn Fn(AttachmentBlock),
    ) -> Result<AttachmentBlock, String> {
        let old = block.attachment_id.clone();
        let mut block = block.clone();
        block.attachment_id = self.crop_attachment(&old, corners)?.id;
        apply(block.clone());
        // The save deletes the old image (its bytes stay for undo until the app closes).
        self.save_now();
        Ok(block)
    }

    /// Opens the sketch pad over an image of the open note; saving writes the image with the
    /// drawing as a new attachment and replaces the block's image, like a crop (FORMAT.md,
    /// "Drawing on images"); the save deletes the old one (bytes kept for undo).
    fn draw_on_image(self: &Rc<Self>, (block, apply): ImageEntry) -> Option<adw::Dialog> {
        let window = self.window.clone();
        self.draw_on_block(&window, block, apply)
    }

    /// [`Window::draw_on_image`] with the pad on top of `parent` (the window or the viewer);
    /// `apply` gets the block with the new image.
    fn draw_on_block(
        self: &Rc<Self>,
        parent: &impl IsA<gtk::Widget>,
        block: AttachmentBlock,
        apply: impl Fn(AttachmentBlock) + 'static,
    ) -> Option<adw::Dialog> {
        let (image, jpeg) = self.upright_image(&block.attachment_id)?;
        let this = Rc::downgrade(self);
        Some(crate::drawing::open_on_image(
            parent,
            image,
            jpeg,
            move |bytes, w, h| {
                if let Some(this) = this.upgrade() {
                    this.replace_image(&block, &apply, &bytes, jpeg, (w, h));
                }
            },
        ))
    }

    /// The upright image of an attachment at full size and whether it is a JPEG.
    fn upright_image(&self, id: &str) -> Option<(gdk_pixbuf::Pixbuf, bool)> {
        let loaded = {
            let session = self.session.borrow();
            (
                session.store.attachment(id),
                session.store.attachment_bytes(id),
            )
        };
        let (Ok(record), Ok(Some(bytes))) = loaded else {
            self.toast("The image is missing");
            return None;
        };
        let Some((image, _)) = decode_pixbuf(&bytes, None) else {
            self.toast("The image could not be read");
            return None;
        };
        Some((image, record.mime_type == "image/jpeg"))
    }

    /// Stores the drawn-on image as a new attachment of the open note and points the block at
    /// it; the save deletes the old image (bytes kept for undo).
    fn replace_image(
        self: &Rc<Self>,
        block: &AttachmentBlock,
        apply: &dyn Fn(AttachmentBlock),
        bytes: &[u8],
        jpeg: bool,
        (width, height): (i32, i32),
    ) {
        let Some(note) = self.current.borrow().clone() else {
            return;
        };
        let (mime, name) = if jpeg {
            ("image/jpeg", "drawing.jpg")
        } else {
            ("image/png", "drawing.png")
        };
        let added = self.session.borrow_mut().store.add_attachment(
            &note,
            bytes,
            mime,
            name,
            Some(width),
            Some(height),
        );
        match added {
            Ok(attachment) => {
                let mut block = block.clone();
                block.attachment_id = attachment.id;
                apply(block);
                self.save_now();
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    /// Writes the cut-out of an image as a new attachment of the open note: JPEG for a JPEG
    /// image, PNG otherwise.
    fn crop_attachment(&self, image_id: &str, corners: &Corners) -> Result<Attachment, String> {
        let (note, record, bytes) = self.crop_source(image_id)?;
        let jpeg = record.mime_type == "image/jpeg";
        let cropped = encode_crop(&bytes, jpeg, corners)?;
        self.store_crop(&note, &record, cropped)
    }

    /// The open note, and the record and bytes of the image to crop.
    fn crop_source(&self, image_id: &str) -> Result<(String, Attachment, Vec<u8>), String> {
        let note = self.current.borrow().clone().ok_or("No note is open")?;
        let session = self.session.borrow();
        let record = session
            .store
            .attachment(image_id)
            .map_err(|e| e.to_string())?;
        let bytes = session
            .store
            .attachment_bytes(image_id)
            .map_err(|e| e.to_string())?
            .ok_or("The image is missing")?;
        Ok((note, record, bytes))
    }

    /// Stores an encoded cut-out of `record` as a new attachment of `note`.
    fn store_crop(
        &self,
        note: &str,
        record: &Attachment,
        (encoded, width, height): (Vec<u8>, u32, u32),
    ) -> Result<Attachment, String> {
        let jpeg = record.mime_type == "image/jpeg";
        let stem = std::path::Path::new(&record.file_name)
            .file_stem()
            .map_or_else(|| "image".into(), |s| s.to_string_lossy().into_owned());
        let (mime, name) = if jpeg {
            ("image/jpeg", format!("{stem}-cropped.jpg"))
        } else {
            ("image/png", format!("{stem}-cropped.png"))
        };
        self.session
            .borrow_mut()
            .store
            .add_attachment(
                note,
                &encoded,
                mime,
                &name,
                Some(width as i32),
                Some(height as i32),
            )
            .map_err(|e| e.to_string())
    }

    /// [`Window::crop_block`] with the image work (decode, warp, encode – most of a second for
    /// a phone photo) on a background thread; `done` gets the new block or why it failed.
    fn crop_block_in_background(
        self: &Rc<Self>,
        block: &AttachmentBlock,
        corners: Corners,
        apply: Rc<dyn Fn(AttachmentBlock)>,
        done: impl FnOnce(Result<AttachmentBlock, String>) + 'static,
    ) {
        let (note, record, bytes) = match self.crop_source(&block.attachment_id) {
            Ok(source) => source,
            Err(e) => return done(Err(e)),
        };
        let jpeg = record.mime_type == "image/jpeg";
        let block = block.clone();
        self.in_background(
            move |_| encode_crop(&bytes, jpeg, &corners),
            move |this, cropped| {
                // The crop belongs to the note it was started in.
                if this.current.borrow().as_deref() != Some(note.as_str()) {
                    return done(Err("The note was closed before the crop was done".into()));
                }
                let result = cropped
                    .and_then(|cropped| this.store_crop(&note, &record, cropped))
                    .map(|attachment| {
                        let mut block = block;
                        block.attachment_id = attachment.id;
                        apply(block.clone());
                        // The save deletes the old image (bytes kept for undo).
                        this.save_now();
                        block
                    });
                done(result);
            },
        );
    }

    /// The note list thumbnail of an attachment: decoded in the background, shown in `image`
    /// when ready (hidden while there is none).
    fn show_thumbnail(self: &Rc<Self>, attachment_id: &str, image: &gtk::Image) {
        let is_image = self
            .session
            .borrow()
            .store
            .attachment(attachment_id)
            .is_ok_and(|a| a.mime_type.starts_with("image/"));
        if !is_image {
            image.set_visible(false);
            return;
        }
        let this = Rc::downgrade(self);
        let id = attachment_id.to_owned();
        let image = image.downgrade();
        self.images.load(
            attachment_id,
            ImageSize::Thumbnail,
            move || {
                let this = this.upgrade()?;
                let session = this.session.borrow();
                session.store.attachment_bytes(&id).ok().flatten()
            },
            move |loaded| {
                if let Some(image) = image.upgrade() {
                    match loaded {
                        Some(loaded) => image.set_paintable(Some(&loaded.texture)),
                        None => image.set_visible(false),
                    }
                }
            },
        );
    }

    /// Shows notes (and, for a search, the matching clips after them). Only rows that changed
    /// are replaced, and widgets exist only for the rows on screen (`note_list`).
    fn fill_list(self: &Rc<Self>, notes: Vec<NoteSummary>, clips: Vec<(Clip, TextMatch)>) {
        self.updating.set(true);
        // Rebuilding (autosave, sync) must not lose a multiple selection.
        let previously_selected = self.selected_note_ids();
        let show_folder = !matches!(&*self.filter.borrow(), NoteFilter::Folder(None));
        let folder_labels = if show_folder {
            self.folder_labels()
        } else {
            HashMap::new()
        };
        let view = self.view();
        let any_pinned = notes
            .first()
            .is_some_and(|n| n.pinned && n.trashed_at.is_none());
        let with_clips = !clips.is_empty();
        // The heading of a row's group: search results only set clips apart; lists set pinned
        // notes apart and group by what they are sorted by.
        let group = |note: &NoteSummary| -> Option<String> {
            if note.snippet.is_some() {
                return with_clips.then(|| "Notes".into());
            }
            if note.pinned && note.trashed_at.is_none() {
                return Some("Pinned".into());
            }
            if !view.group {
                return any_pinned.then(|| "Notes".into());
            }
            Some(match view.sort {
                _ if note.trashed_at.is_some() => date_group(note.updated_at),
                ListSort::Edited => date_group(note.updated_at),
                ListSort::Created => date_group(note.created_at),
                ListSort::Title => opennotes_app::opennotes_core::text::title_group(&note.title),
            })
        };
        let mut entries: Vec<Entry> = notes
            .iter()
            .map(|note| {
                let folder = show_folder.then(|| match note.folder_id.as_deref() {
                    None => "Notes".to_owned(),
                    Some(id) => folder_labels.get(id).cloned().unwrap_or_default(),
                });
                Entry::note(note.clone(), folder, group(note))
            })
            .collect();
        entries.extend(
            clips
                .into_iter()
                .map(|(clip, found)| Entry::clip(clip, found, Some("Clipboard".into()))),
        );
        let empty = entries.is_empty();
        self.list.set_entries(entries);
        *self.list_items.borrow_mut() = notes;
        self.list_stack
            .set_visible_child_name(if empty { "empty" } else { "list" });
        let current = self.current.borrow().clone();
        let keep: Vec<String> = if previously_selected.len() > 1 {
            previously_selected
        } else {
            current.into_iter().collect()
        };
        let positions: Vec<usize> = keep
            .iter()
            .filter_map(|id| self.list.note_position(id))
            .collect();
        self.list.set_selected(&positions);
        self.updating.set(false);
    }

    /// The widget of a list row (built when it scrolls into view).
    fn build_row(self: &Rc<Self>, entry: &Entry) -> gtk::Widget {
        let (note, folder) = match &entry.kind {
            EntryKind::Clip { clip, found } => return self.clip_row(clip, found),
            EntryKind::Note { note, folder } => (note, folder.clone()),
        };
        let text = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .build();
        let title = if note.title.is_empty() {
            "New Note".to_owned()
        } else {
            note.title.clone()
        };
        let title_row = gtk::Box::builder().spacing(6).build();
        title_row.append(
            &gtk::Label::builder()
                .label(&title)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["heading"])
                .build(),
        );
        if note.pinned && note.trashed_at.is_none() {
            title_row.append(
                &gtk::Image::builder()
                    .icon_name("view-pin-symbolic")
                    .pixel_size(12)
                    .css_classes(["dim-label"])
                    .build(),
            );
        }
        title_row.append(
            &gtk::Label::builder()
                .label(format_date(note.updated_at))
                .tooltip_text("Last modified")
                .css_classes(["caption", "numeric", "dim-label"])
                .build(),
        );
        text.append(&title_row);
        let detail = gtk::Box::builder().spacing(8).build();
        let preview = match &note.snippet {
            Some(snippet) => gtk::Label::builder()
                .label(marked_snippet(snippet))
                .use_markup(true)
                .build(),
            None => gtk::Label::builder()
                .label(if note.preview.is_empty() {
                    "No additional text"
                } else {
                    &note.preview
                })
                .build(),
        };
        preview.set_xalign(0.0);
        preview.set_ellipsize(gtk::pango::EllipsizeMode::End);
        preview.set_hexpand(true);
        preview.add_css_class("caption");
        preview.add_css_class("dim-label");
        detail.append(&preview);
        if note.snippet.is_some() && note.match_count > 1 {
            detail.append(&match_count_label(note.match_count));
        }
        text.append(&detail);
        if let Some(folder_label) = folder {
            let folder = gtk::Box::builder().spacing(4).build();
            folder.append(
                &gtk::Image::builder()
                    .icon_name("folder-symbolic")
                    .pixel_size(12)
                    .css_classes(["dim-label"])
                    .build(),
            );
            folder.append(
                &gtk::Label::builder()
                    .label(folder_label)
                    .css_classes(["caption", "dim-label"])
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            );
            text.append(&folder);
        }
        let row_box = gtk::Box::builder()
            .spacing(10)
            .margin_top(6)
            .margin_bottom(6)
            .margin_start(4)
            .margin_end(4)
            .build();
        row_box.append(&text);
        if let Some(id) = note.first_attachment_id.as_deref() {
            let image = gtk::Image::builder()
                .pixel_size(44)
                .valign(gtk::Align::Center)
                .build();
            image.add_css_class("note-thumbnail");
            row_box.append(&image);
            self.show_thumbnail(id, &image);
        }
        let row: gtk::Widget = row_box.upcast();
        self.attach_drag_source(&row, &note.id);
        let right_click = gtk::GestureClick::builder().button(3).build();
        let (this, row_ref, id) = (Rc::downgrade(self), row.downgrade(), note.id.clone());
        right_click.connect_pressed(move |gesture, _, x, y| {
            if let (Some(this), Some(row)) = (this.upgrade(), row_ref.upgrade()) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                if let Some(position) = this.list.note_position(&id) {
                    this.note_context_menu(&row, position, x, y);
                }
            }
        });
        row.add_controller(right_click);
        row
    }

    // endregion

    // region Current note

    fn open_note(self: &Rc<Self>, id: &str) {
        if self.current.borrow().as_deref() != Some(id) {
            self.leave_current_note();
            self.show_note(Some(id.to_owned()));
        }
        if self.search_bar.is_search_mode() {
            self.show_search_hits(&self.search_entry.text());
        }
    }

    /// After opening a note from the notes search: its hits highlighted (find in note opens with
    /// the query, the focus stays in the list) and the first one scrolled into view.
    fn show_search_hits(self: &Rc<Self>, query: &str) {
        if query.trim().is_empty() {
            return;
        }
        if self.can_edit_current() {
            self.find_quietly.set(true);
            self.find.entry.set_text(query);
            if self.find.toggle.is_active() {
                self.refresh_find();
            } else {
                self.find.toggle.set_active(true);
            }
            self.find_quietly.set(false);
        } else {
            self.editor.find(query);
        }
        self.editor.reveal_find();
    }

    /// Steps through the notes search hit by hit: the next (`delta` 1) or previous (-1) hit in
    /// the open note, and past its last (first) hit into the next (previous) result note. With
    /// no result note open yet, it opens the first one. Enter, Tab, F3 and Ctrl+G (with Shift
    /// backwards).
    fn step_search(self: &Rc<Self>, delta: i32) {
        let query = self.search_entry.text();
        if query.trim().is_empty() {
            return;
        }
        let count = self.list_items.borrow().len();
        if count == 0 {
            return;
        }
        let current = self.current.borrow().clone();
        let position = current.and_then(|id| self.list.note_position(&id));
        let Some(position) = position else {
            return self.open_search_result(if delta > 0 { 0 } else { count - 1 }, delta);
        };
        let (index, hits) = self.editor.find_position();
        let inside = if delta > 0 {
            index + 1 < hits
        } else {
            index > 0
        };
        if inside {
            let (i, n) = self.editor.find_step(delta);
            self.find.count.set_label(&find_label(&query, i, n));
            return;
        }
        let next = (position as i64 + delta as i64).rem_euclid(count as i64) as usize;
        self.open_search_result(next, delta);
    }

    /// Opens a note of the search results with its hits shown: the first hit, or the last one
    /// when stepping backwards. The keyboard stays in the search field.
    fn open_search_result(self: &Rc<Self>, position: usize, delta: i32) {
        let Some(id) = self.list_items.borrow().get(position).map(|n| n.id.clone()) else {
            return;
        };
        self.open_note(&id);
        if let Some(position) = self.list.note_position(&id) {
            self.list.select(position, true);
            self.list.reveal(position);
        }
        let (i, n) = self.editor.find_go(delta < 0);
        self.find
            .count
            .set_label(&find_label(&self.search_entry.text(), i, n));
        self.editor.reveal_find();
        if self.inner.is_collapsed() {
            self.inner.set_show_content(true);
        }
    }

    /// Ctrl+Shift+F, from anywhere: the notes search over the current list, focused.
    fn open_search(self: &Rc<Self>) {
        if self.clipboard_shown.get() {
            let filter = self.filter.borrow().clone();
            self.select_filter(filter);
            self.refresh_sidebar();
        }
        if self.inner.is_collapsed() {
            self.inner.set_show_content(false);
        }
        self.search_bar.set_search_mode(true);
    }

    /// Opens a note from a note link, switching to "All Notes" if it is not in the list.
    fn open_note_anywhere(self: &Rc<Self>, id: &str) {
        if !self.list_items.borrow().iter().any(|n| n.id == id) {
            self.search_bar.set_search_mode(false);
            *self.filter.borrow_mut() = NoteFilter::All;
            self.refresh_sidebar();
            self.list_title.set_title("All Notes");
            self.refresh_list();
        }
        self.open_note(id);
        self.refresh_list();
    }

    fn show_note(self: &Rc<Self>, id: Option<String>) {
        // Find in note belongs to one note: close it when another one opens.
        if *self.current.borrow() != id && self.find.toggle.is_active() {
            // Without moving the focus into the old note (the list keeps it).
            self.find_quietly.set(true);
            self.find.toggle.set_active(false);
            self.find_quietly.set(false);
        }
        *self.current.borrow_mut() = id.clone();
        *self.loaded.borrow_mut() = None;
        let Some(id) = id else {
            self.editor_stack.set_visible_child_name("empty");
            self.format_bar.set_visible(false);
            self.trash_bar.set_visible(false);
            self.undo_button.set_visible(false);
            self.redo_button.set_visible(false);
            self.expand_button.set_visible(false);
            self.note_menu_button.set_visible(false);
            self.editor_page.set_title("Note");
            return;
        };
        let (summary, document) = {
            let session = self.session.borrow();
            (session.store.note_summary(&id), session.store.document(&id))
        };
        let Ok(summary) = summary else {
            return self.show_note(None);
        };
        let in_trash = summary.trashed_at.is_some();
        self.updating.set(true);
        self.pin_action.set_state(&summary.pinned.to_variant());
        self.updating.set(false);
        self.undo_button.set_visible(!in_trash);
        self.redo_button.set_visible(!in_trash);
        self.expand_button.set_visible(true);
        self.note_menu_button.set_visible(!in_trash);
        self.note_menu_button
            .set_menu_model(Some(&self.note_menu()));
        self.trash_bar.set_visible(in_trash);
        self.editor_page.set_title(if summary.title.is_empty() {
            "New Note"
        } else {
            &summary.title
        });
        match document {
            Ok(document) => {
                self.editor.set_document(&document);
                *self.loaded.borrow_mut() = Some(document);
                // Rebuilding the note drops the find highlights: search again.
                if self.find.revealer.reveals_child() {
                    self.refresh_find();
                }
                self.editor
                    .set_dates(summary.updated_at, summary.created_at);
                self.editor.hide_dates();
                self.editor.set_editable(!in_trash);
                self.editor_stack.set_visible_child_name("editor");
                self.format_bar.set_visible(!in_trash);
            }
            Err(StoreError::LegacyLocked) => {
                self.editor_stack.set_visible_child_name("locked");
                self.format_bar.set_visible(false);
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn note_menu(&self) -> gio::Menu {
        let menu = gio::Menu::new();
        let zoom = gio::Menu::new();
        for (label, value) in [
            ("_Small Text", "100"),
            ("_Normal Text", "125"),
            ("_Large Text", "150"),
            ("L_arger Text", "175"),
        ] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(Some("win.zoom"), Some(&value.to_variant()));
            zoom.append_item(&item);
        }
        let pin = gio::Menu::new();
        pin.append(Some("_Pin Note"), Some("win.pin-note"));
        menu.append_section(None, &pin);
        let move_menu = gio::Menu::new();
        let notes = gio::MenuItem::new(Some("Notes"), None);
        notes.set_action_and_target_value(Some("win.move-note"), Some(&"".to_variant()));
        move_menu.append_item(&notes);
        let folders = self.session.borrow().store.folders().unwrap_or_default();
        let labels = self.folder_labels();
        for f in folders {
            let item = gio::MenuItem::new(labels.get(&f.folder.id).map(String::as_str), None);
            item.set_action_and_target_value(
                Some("win.move-note"),
                Some(&f.folder.id.to_variant()),
            );
            move_menu.append_item(&item);
        }
        menu.append_submenu(Some("_Move To"), &move_menu);
        menu.append(Some("D_uplicate"), Some("win.duplicate-note"));
        let share = gio::Menu::new();
        share.append(Some("Share as Open Notes _File…"), Some("win.export-note"));
        share.append(Some("Export as _Markdown…"), Some("win.export-markdown"));
        menu.append_section(None, &share);
        let sort_checked = gio::Menu::new();
        for (label, value) in [
            ("_Standard (Settings)", "standard"),
            ("O_ff", "off"),
            ("O_n", "on"),
        ] {
            let item = gio::MenuItem::new(Some(label), None);
            item.set_action_and_target_value(
                Some("win.note-sort-checked"),
                Some(&value.to_variant()),
            );
            sort_checked.append_item(&item);
        }
        menu.append_section(Some("Sort Checked Items"), &sort_checked);
        menu.append_section(Some("Text Size"), &zoom);
        let delete = gio::Menu::new();
        delete.append(Some("_Delete Note"), Some("win.delete-note"));
        menu.append_section(None, &delete);
        menu
    }

    /// Changes and saves the preferences.
    /// Sync over the local network (a device preference, decision 0021).
    pub fn lan_enabled(&self) -> bool {
        self.prefs.borrow().lan_sync
    }

    pub fn set_lan_enabled(&self, enabled: bool) {
        self.update_prefs(|p| p.lan_sync = enabled);
        self.with_sync(|s| s.set_lan_enabled(enabled));
    }

    /// The devices connected over the local network.
    pub fn lan_peers(&self) -> Vec<opennotes_app::sync::PeerInfo> {
        self.lan_peers.borrow().clone()
    }

    fn update_prefs(&self, change: impl FnOnce(&mut DesktopSettings)) {
        change(&mut self.prefs.borrow_mut());
        let prefs = self.prefs.borrow().clone();
        if let Err(e) = self.session.borrow().save_settings(&prefs) {
            self.toast(&e.to_string());
        }
    }

    /// Changes the synced settings (only what `change` sets) and refreshes what they affect.
    fn update_settings(self: &Rc<Self>, change: impl FnOnce(&mut Settings)) {
        let result = self.session.borrow_mut().store.update_settings(change);
        match result {
            Ok(settings) => *self.settings.borrow_mut() = settings,
            Err(e) => self.toast(&e.to_string()),
        }
        self.sync_view_actions();
        self.sync_if_dirty();
    }

    /// Changes the view of the current list (saved per list).
    fn update_view(self: &Rc<Self>, change: impl FnOnce(&mut ListView)) {
        let key = self.filter.borrow().list_key();
        let mut view = self.view();
        change(&mut view);
        self.update_settings(|s| {
            s.views.insert(key, view);
        });
        self.refresh_list();
    }

    fn install_list_actions(self: &Rc<Self>) {
        let this = Rc::downgrade(self);
        self.sort_action.connect_change_state(move |_, value| {
            let (Some(this), Some(name)) = (this.upgrade(), value.and_then(|v| v.str())) else {
                return;
            };
            let sort = ListSort::parse(name);
            this.update_view(|v| v.sort = sort);
        });
        let this = Rc::downgrade(self);
        self.group_action.connect_change_state(move |_, value| {
            let (Some(this), Some(group)) = (this.upgrade(), value.and_then(|v| v.get::<bool>()))
            else {
                return;
            };
            this.update_view(|v| v.group = group);
        });
        let this = Rc::downgrade(self);
        self.subfolder_notes_action
            .connect_change_state(move |_, value| {
                let (Some(this), Some(show)) =
                    (this.upgrade(), value.and_then(|v| v.get::<bool>()))
                else {
                    return;
                };
                this.update_settings(|s| s.show_subfolder_notes = Some(show));
                this.refresh_sidebar();
                this.refresh_list();
            });
        let this = Rc::downgrade(self);
        self.clip_lifetime_action
            .connect_change_state(move |_, value| {
                let (Some(this), Some(minutes)) = (
                    this.upgrade(),
                    value.and_then(|v| v.str()).and_then(|m| m.parse().ok()),
                ) else {
                    return;
                };
                this.update_settings(|s| s.clip_lifetime_minutes = Some(minutes));
            });
        let this = Rc::downgrade(self);
        self.start_with_title_action
            .connect_change_state(move |_, value| {
                let (Some(this), Some(on)) = (this.upgrade(), value.and_then(|v| v.get::<bool>()))
                else {
                    return;
                };
                this.update_settings(|s| s.start_with_title = Some(on));
            });
        let this = Rc::downgrade(self);
        self.sort_checked_action
            .connect_change_state(move |_, value| {
                let (Some(this), Some(on)) = (this.upgrade(), value.and_then(|v| v.get::<bool>()))
                else {
                    return;
                };
                this.update_settings(|s| s.sort_checked_items = Some(on));
            });
        let this = Rc::downgrade(self);
        self.clean_links_action
            .connect_change_state(move |_, value| {
                let (Some(this), Some(on)) = (this.upgrade(), value.and_then(|v| v.get::<bool>()))
                else {
                    return;
                };
                this.update_settings(|s| s.clean_links = Some(on));
            });
        let this = Rc::downgrade(self);
        self.theme_action
            .connect_change_state(move |action, value| {
                let (Some(this), Some(theme)) = (this.upgrade(), value.and_then(|v| v.str()))
                else {
                    return;
                };
                action.set_state(&theme.to_variant());
                apply_theme(theme);
                this.update_prefs(|p| p.theme = theme.to_owned());
                this.refresh_settings_dialog();
            });
        self.window.add_action(&self.sort_action);
        self.window.add_action(&self.group_action);
        let this = Rc::downgrade(self);
        self.color_theme_action
            .connect_change_state(move |action, value| {
                let (Some(this), Some(id)) = (this.upgrade(), value.and_then(|v| v.str())) else {
                    return;
                };
                let id = crate::palette::theme(id).id;
                action.set_state(&id.to_variant());
                crate::palette::set_current(id);
                this.update_prefs(|p| p.color_theme = id.to_owned());
                this.refresh_settings_dialog();
            });
        self.window.add_action(&self.subfolder_notes_action);
        self.window.add_action(&self.clip_lifetime_action);
        self.window.add_action(&self.start_with_title_action);
        self.window.add_action(&self.sort_checked_action);
        self.window.add_action(&self.clean_links_action);
        // The open note's own choice; its state is read when the note menu opens.
        let note_sort_checked = gio::SimpleAction::new_stateful(
            "note-sort-checked",
            Some(glib::VariantTy::STRING),
            &"standard".to_variant(),
        );
        let this = Rc::downgrade(self);
        note_sort_checked.connect_change_state(move |action, value| {
            let (Some(this), Some(choice)) = (this.upgrade(), value.and_then(|v| v.str())) else {
                return;
            };
            action.set_state(&choice.to_variant());
            this.editor.set_note_sort_checked(match choice {
                "on" => Some(true),
                "off" => Some(false),
                _ => None,
            });
        });
        let (action, editor) = (note_sort_checked.clone(), self.editor.clone());
        self.note_menu_button
            .connect_notify_local(Some("active"), move |button, _| {
                if button.is_active() {
                    let state = match editor.note_sort_checked() {
                        Some(true) => "on",
                        Some(false) => "off",
                        None => "standard",
                    };
                    action.set_state(&state.to_variant());
                }
            });
        self.window.add_action(&note_sort_checked);
        self.window.add_action(&self.theme_action);
        self.connect_clipboard();
        self.connect_file_drop();
        self.window.add_action(&self.color_theme_action);
    }

    // endregion

    // region Clipboard

    fn connect_clipboard(self: &Rc<Self>) {
        let mut callbacks = self.clipboard.callbacks.borrow_mut();
        let this = Rc::downgrade(self);
        callbacks.copy = Some(Box::new(move |text| {
            if let Some(this) = this.upgrade() {
                this.window.clipboard().set_text(text);
                this.toast("Copied");
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.add = Some(Box::new(move |text| {
            if let Some(this) = this.upgrade() {
                // "Cleanup links": pasted (or typed) addresses lose their tracking parameters.
                let text = if this.settings.borrow().clean_links() {
                    opennotes_app::opennotes_core::links::clean_links_in_text(&text)
                } else {
                    text
                };
                let result = this.session.borrow_mut().store.add_clip(&text);
                this.after_clip_change(result.map(|_| ()));
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.add_files = Some(Box::new(move |paths| {
            if let Some(this) = this.upgrade() {
                this.add_file_clips(paths);
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.add_image = Some(Box::new(move |png| {
            if let Some(this) = this.upgrade() {
                this.add_file_clip(&png, "image/png", "Pasted Image.png");
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.open = Some(Box::new(move |id| {
            if let Some(this) = this.upgrade() {
                this.preview_clip(id);
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.save = Some(Box::new(move |id| {
            if let Some(this) = this.upgrade() {
                this.save_clip_file(id);
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.thumbnail = Some(Box::new(move |id, picture| {
            let Some(this) = this.upgrade() else { return };
            let fetch = {
                let this = Rc::downgrade(&this);
                let id = id.to_owned();
                move || {
                    this.upgrade()?
                        .session
                        .borrow()
                        .store
                        .attachment_bytes(&id)
                        .ok()
                        .flatten()
                }
            };
            let picture = picture.downgrade();
            this.images
                .load(id, ImageSize::Thumbnail, fetch, move |image| {
                    if let (Some(picture), Some(image)) = (picture.upgrade(), image) {
                        picture.set_paintable(Some(&image.texture));
                    }
                });
        }));
        // Ctrl+V pins the system clipboard at once while the clipboard is shown, wherever the
        // focus is – except in its text field (decision 0018).
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(this) = this.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if this.clipboard_shown.get()
                && state.contains(gdk::ModifierType::CONTROL_MASK)
                && !state.contains(gdk::ModifierType::SHIFT_MASK)
                && matches!(key, gdk::Key::v | gdk::Key::V)
                && this.clipboard.paste_shortcut()
            {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.window.add_controller(keys);
        let this = Rc::downgrade(self);
        callbacks.push = Some(Box::new(move |id| {
            if let Some(this) = this.upgrade() {
                let result = this.session.borrow_mut().store.push_clip(id);
                this.after_clip_change(result);
            }
        }));
        let this = Rc::downgrade(self);
        callbacks.delete = Some(Box::new(move |id| {
            if let Some(this) = this.upgrade() {
                let result = this.session.borrow_mut().store.delete_clip(id);
                this.after_clip_change(result);
            }
        }));
    }

    fn after_clip_change(self: &Rc<Self>, result: Result<(), StoreError>) {
        if let Err(e) = result {
            self.toast(&e.to_string());
        }
        self.refresh_clipboard();
        self.refresh_sidebar();
        self.sync_if_dirty();
    }

    fn show_clipboard(self: &Rc<Self>) {
        self.leave_current_note();
        self.show_note(None);
        self.clipboard_shown.set(true);
        self.content_stack.set_visible_child_name("clipboard");
        self.sync_view_actions();
        self.refresh_clipboard();
        self.refresh_sidebar();
        // After GTK moved the focus into the page.
        let page = self.clipboard.clone();
        glib::idle_add_local_once(move || page.leave_entry());
    }

    /// Purges expired clips, shows the living ones and remembers when the next one expires.
    fn refresh_clipboard(&self) {
        let (clips, next) = {
            let mut session = self.session.borrow_mut();
            let _ = session.store.purge_expired_clips();
            (
                session.store.clips().unwrap_or_default(),
                session.store.next_clip_expiry().ok().flatten(),
            )
        };
        self.next_clip_expiry.set(next);
        if self.clipboard_shown.get() {
            self.clipboard.set_clips(clips, now_ms());
        }
    }

    /// Every second: countdowns, and expired clips leave the store for good.
    fn start_clip_timer(self: &Rc<Self>) {
        self.refresh_clipboard();
        let this = Rc::downgrade(self);
        glib::timeout_add_seconds_local(1, move || {
            let Some(this) = this.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let now = now_ms();
            if this.next_clip_expiry.get().is_some_and(|t| t <= now) {
                this.refresh_clipboard();
                this.refresh_sidebar();
            } else if this.clipboard_shown.get() {
                this.clipboard.tick(now);
            }
            glib::ControlFlow::Continue
        });
    }

    /// The synced settings changed on another device.
    fn reload_settings(self: &Rc<Self>) {
        if let Ok(settings) = self.session.borrow().store.settings() {
            *self.settings.borrow_mut() = settings;
        }
        self.sync_view_actions();
    }

    // region Find in note and zoom

    fn set_find_open(self: &Rc<Self>, open: bool) {
        self.find.revealer.set_reveal_child(open);
        if open {
            if !self.find_quietly.get() {
                self.find.entry.grab_focus();
            }
            self.refresh_find();
        } else {
            self.editor.end_find();
            self.find.count.set_label("");
            if !self.find_quietly.get() {
                self.editor.grab_focus();
            }
        }
    }

    /// Searches the open note again for the query (after typing in either field).
    fn refresh_find(&self) {
        let query = self.find.entry.text();
        let (i, n) = self.editor.find(&query);
        self.find.count.set_label(&find_label(&query, i, n));
    }

    fn step_zoom(self: &Rc<Self>, delta: i32) {
        let levels = crate::editor::ZOOM_LEVELS;
        let current = levels
            .iter()
            .position(|z| (*z - self.editor.zoom()).abs() < 0.01)
            .unwrap_or(0) as i32;
        let next = (current + delta).clamp(0, levels.len() as i32 - 1) as usize;
        self.set_zoom(levels[next]);
    }

    /// Text size of all notes (saved): the page keeps its width, the text gets bigger.
    fn set_zoom(self: &Rc<Self>, zoom: f64) {
        if (zoom - self.editor.zoom()).abs() < 0.01 {
            return;
        }
        self.save_now();
        self.apply_zoom(zoom);
        self.update_prefs(|p| p.zoom = zoom);
        // Rebuild the open note so list markers and formulas get the new size.
        let current = self.current.borrow().clone();
        if let Some(id) = current {
            let cursor = self.editor.cursor_offset();
            self.show_note(Some(id));
            self.editor.set_cursor_offset(cursor);
        }
    }

    fn apply_zoom(&self, zoom: f64) {
        self.editor.set_zoom(zoom);
        self.zoom_action
            .set_state(&((zoom * 100.0).round() as i32).to_string().to_variant());
        self.refresh_settings_dialog();
    }

    // endregion

    fn schedule_save(self: &Rc<Self>) {
        self.dirty.set(true);
        if !self.lan_peers.borrow().is_empty() {
            // A device on the same network: save (and send) at most every 150 ms while typing
            // instead of 400 ms after the last keystroke (spec/SYNC.md, "Latency").
            if self.save_pending.replace(true) {
                return;
            }
            let this = Rc::downgrade(self);
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(LAN_SAVE_INTERVAL_MS),
                move || {
                    if let Some(this) = this.upgrade() {
                        this.save_pending.set(false);
                        this.save_now();
                    }
                },
            );
            return;
        }
        let generation = self.save_generation.get().wrapping_add(1);
        self.save_generation.set(generation);
        let this = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(SAVE_DELAY_MS), move || {
            if let Some(this) = this.upgrade()
                && this.save_generation.get() == generation
            {
                this.save_now();
            }
        });
    }

    fn save_now(self: &Rc<Self>) {
        if !self.dirty.replace(false) {
            return;
        }
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let mut document = self.editor.document();
        let loaded = self.loaded.borrow().clone();
        // Undo brought back a deleted image: it returns as a copy (decision 0015).
        let revived = self.session.borrow_mut().store.revive_attachments(
            &id,
            &document,
            &mut self.revived.borrow_mut(),
        );
        let revived = match revived {
            Ok(revived) => revived,
            Err(e) => return self.toast(&e.to_string()),
        };
        if let Some(revived) = &revived {
            document = revived.clone();
        }
        let result = {
            let mut session = self.session.borrow_mut();
            match &loaded {
                Some(loaded) => session.store.save_document_merging(&id, loaded, &document),
                None => session.store.save_document(&id, &document).map(|()| None),
            }
        };
        match result {
            Ok(Some(merged)) => {
                // Sync changed the note while it was being edited: show the merged version.
                let cursor = self.editor.cursor_offset();
                self.editor.set_document(&merged);
                self.editor.set_cursor_offset(cursor);
            }
            Ok(None) => {
                if revived.is_some() {
                    self.editor.update_document(&document);
                }
            }
            Err(e) => {
                self.toast(&e.to_string());
                return;
            }
        }
        let stored = self.session.borrow().store.document(&id).ok();
        // Images and files the save dropped (removed, cropped, drawn on) are deleted now, so
        // the server drops them too; their bytes stay here for undo until the app closes.
        if let (Some(before), Some(after)) = (&loaded, &stored) {
            let now: HashSet<String> = after.attachment_ids().into_iter().collect();
            let dropped: Vec<String> = before
                .attachment_ids()
                .into_iter()
                .filter(|id| !now.contains(id))
                .collect();
            if !dropped.is_empty() {
                let result = self
                    .session
                    .borrow_mut()
                    .store
                    .delete_unused_attachments(&dropped, true);
                self.report(result.map(|_| ()));
            }
        }
        *self.loaded.borrow_mut() = stored;
        if let Ok(summary) = self.session.borrow().store.note_summary(&id) {
            self.editor
                .set_dates(summary.updated_at, summary.created_at);
        }
        self.editor_page.set_title(&{
            let title = document.title();
            if title.is_empty() {
                "New Note".to_owned()
            } else {
                title
            }
        });
        self.refresh_list();
        self.refresh_sidebar();
    }

    /// Saves pending changes and drops the note if it was left empty.
    fn leave_current_note(self: &Rc<Self>) {
        self.save_now();
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let removed = self
            .session
            .borrow_mut()
            .store
            .discard_if_empty(&id)
            .unwrap_or(false);
        if removed {
            *self.current.borrow_mut() = None;
            self.refresh_list();
            self.refresh_sidebar();
        }
    }

    /// Deletes attachments no note refers to that older versions or an interrupted session
    /// left behind (decision 0015). Keeps the open note's, and anything from the last day: a
    /// note referring to it may still be on its way.
    fn sweep_attachments(&self) {
        if self.swept.replace(true) {
            return;
        }
        let keep: HashSet<String> = self
            .editor
            .document()
            .attachment_ids()
            .into_iter()
            .collect();
        let result = self
            .session
            .borrow_mut()
            .store
            .sweep_unused_attachments(&keep, now_ms() - 86_400_000);
        if result.is_ok_and(|n| n > 0) {
            self.sync_if_dirty();
        }
    }

    fn new_note(self: &Rc<Self>) {
        self.leave_current_note();
        let folder = match &*self.filter.borrow() {
            NoteFilter::Folder(Some(id)) => Some(id.clone()),
            _ => None,
        };
        if matches!(
            &*self.filter.borrow(),
            NoteFilter::Trash | NoteFilter::Smart(_) | NoteFilter::Tag(_)
        ) {
            *self.filter.borrow_mut() = NoteFilter::All;
            self.list_title.set_title("All Notes");
        }
        self.search_bar.set_search_mode(false);
        let new_document = if self.settings.borrow().start_with_title() {
            NoteDocument::empty_note()
        } else {
            NoteDocument::new(vec![Block::Text(TextBlock::new(
                BlockStyle::Body,
                RichText::default(),
            ))])
        };
        let result = self
            .session
            .borrow_mut()
            .store
            .create_note(folder.as_deref(), &new_document);
        match result {
            Ok(id) => {
                *self.current.borrow_mut() = None;
                self.show_note(Some(id));
                self.refresh_list();
                self.refresh_sidebar();
                self.inner.set_show_content(true);
                self.editor.grab_focus();
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn with_current(
        self: &Rc<Self>,
        f: impl FnOnce(&mut Session, &str) -> Result<(), StoreError>,
        message: Option<&str>,
    ) {
        self.save_now();
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let result = f(&mut self.session.borrow_mut(), &id);
        match result {
            Ok(()) => {
                if let Some(message) = message {
                    self.toast(message);
                }
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn trash_current(self: &Rc<Self>) {
        if self.trash_bar.is_visible() {
            return self.delete_current_forever();
        }
        self.with_current(
            |s, id| s.store.trash_note(id),
            Some("Moved to Recently Deleted"),
        );
        self.after_note_removed();
    }

    fn after_note_removed(self: &Rc<Self>) {
        self.set_expanded(false);
        *self.current.borrow_mut() = None;
        self.show_note(None);
        self.refresh_list();
        self.refresh_sidebar();
        self.inner.set_show_content(false);
    }

    fn restore_current(self: &Rc<Self>) {
        self.with_current(|s, id| s.store.restore_note(id), Some("Note restored"));
        self.after_note_removed();
    }

    fn delete_current_forever(self: &Rc<Self>) {
        let dialog = adw::AlertDialog::new(
            Some("Delete Note Permanently?"),
            Some("This cannot be undone."),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("delete", "_Delete")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let this = Rc::downgrade(self);
        dialog.connect_response(Some("delete"), move |_, _| {
            let Some(this) = this.upgrade() else { return };
            this.with_current(|s, id| s.store.delete_note_permanently(id), None);
            this.after_note_removed();
        });
        dialog.present(Some(&self.window));
    }

    fn empty_trash(self: &Rc<Self>) {
        let result = self.session.borrow_mut().store.empty_trash();
        self.report(result);
        self.after_note_removed();
    }

    fn duplicate_current(self: &Rc<Self>) {
        self.save_now();
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let result = self.session.borrow_mut().store.duplicate_note(&id);
        match result {
            Ok(copy) => {
                self.refresh_list();
                self.refresh_sidebar();
                self.open_note(&copy);
                self.refresh_list();
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn move_current(self: &Rc<Self>, folder: Option<String>) {
        self.with_current(
            |s, id| s.store.move_note(id, folder.as_deref()),
            Some("Note moved"),
        );
        self.refresh_list();
        self.refresh_sidebar();
    }

    fn link_dialog(self: &Rc<Self>) {
        if !self.editor.has_selection() && self.editor.link_at_cursor().is_none() {
            self.toast("Select the text to link first");
            return;
        }
        let entry = gtk::Entry::builder()
            .placeholder_text("https://…")
            .activates_default(true)
            .build();
        entry.set_text(&self.editor.link_at_cursor().unwrap_or_default());
        let dialog = adw::AlertDialog::new(Some("Link"), None);
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[
            ("cancel", "_Cancel"),
            ("remove", "_Remove"),
            ("apply", "_Apply"),
        ]);
        dialog.set_default_response(Some("apply"));
        dialog.set_response_appearance("apply", adw::ResponseAppearance::Suggested);
        let editor = self.editor.clone();
        dialog.connect_response(None, move |_, response| match response {
            "apply" => editor.set_link(&entry.text()),
            "remove" => editor.set_link(""),
            _ => {}
        });
        dialog.present(Some(&self.window));
    }

    fn can_edit_current(&self) -> bool {
        self.current.borrow().is_some() && self.editor.view.is_editable()
    }

    fn insert_table(self: &Rc<Self>) {
        if !self.can_edit_current() {
            return;
        }
        let row = || TableRow {
            id: new_id(),
            cells: vec![RichText::default(); 2],
        };
        self.editor.insert_block(Block::Table(TableBlock {
            id: new_id(),
            rows: vec![row(), row()],
            header_row: false,
        }));
    }

    /// Stores bytes as an attachment of the current note and inserts it at the cursor.
    /// Runs `work` on a background thread with its own connection to the notes (big files,
    /// crops, backups – they would freeze the window), then `done` on the main loop. The
    /// pointer shows "busy" meanwhile.
    fn in_background<T: Send + 'static>(
        self: &Rc<Self>,
        work: impl FnOnce(&mut Session) -> T + Send + 'static,
        done: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let session = match self.session.borrow().reopen() {
            Ok(session) => session,
            Err(e) => return self.toast(&e.to_string()),
        };
        self.busy.set(self.busy.get() + 1);
        self.window.set_cursor_from_name(Some("progress"));
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                let mut session = session;
                work(&mut session)
            })
            .await;
            let Some(this) = this.upgrade() else { return };
            this.busy.set(this.busy.get() - 1);
            if this.busy.get() == 0 {
                this.window.set_cursor_from_name(None);
            }
            match result {
                Ok(value) => done(&this, value),
                Err(_) => this.toast("Something went wrong in the background"),
            }
        });
    }

    /// Inserts attachments that were stored for `note` while it may have been closed: into the
    /// editor if it is still open, else at the end of the stored note.
    fn insert_attachments(self: &Rc<Self>, note: &str, attachments: Vec<Attachment>) {
        let blocks = attachments.into_iter().map(|a| {
            Block::Attachment(AttachmentBlock {
                id: String::new(),
                attachment_id: a.id,
                caption: String::new(),
                ..Default::default()
            })
        });
        if self.current.borrow().as_deref() == Some(note) && self.can_edit_current() {
            for block in blocks {
                self.editor.insert_block(block);
            }
            return;
        }
        let result = (|| {
            let mut session = self.session.borrow_mut();
            let mut document = session.store.document(note)?;
            document.blocks.extend(blocks);
            session.store.save_document(note, &document)
        })();
        match result {
            Ok(()) => {
                self.refresh_list();
                self.toast("Attached to the note it was dropped on");
            }
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn attach_bytes(self: &Rc<Self>, bytes: &[u8], mime: &str, name: &str) {
        let Some(note) = self.current.borrow().clone() else {
            return;
        };
        let size = image_size(bytes, mime);
        let result = self.session.borrow_mut().store.add_attachment(
            &note,
            bytes,
            mime,
            name,
            size.map(|s| s.0),
            size.map(|s| s.1),
        );
        match result {
            Ok(attachment) => self.editor.insert_block(Block::Attachment(AttachmentBlock {
                id: String::new(),
                attachment_id: attachment.id,
                caption: String::new(),
                ..Default::default()
            })),
            Err(e) => self.toast(&e.to_string()),
        }
    }

    fn insert_file(self: &Rc<Self>) {
        if !self.can_edit_current() {
            return;
        }
        self.open_file("Attach File", |w, path| w.attach_paths(&[path]));
    }

    fn open_drawing(self: &Rc<Self>) {
        if !self.can_edit_current() {
            return;
        }
        let this = Rc::downgrade(self);
        crate::drawing::open(&self.window, move |png, _, _| {
            if let Some(this) = this.upgrade() {
                this.attach_bytes(&png, "image/png", "Drawing.png");
            }
        });
    }

    fn insert_image(self: &Rc<Self>) {
        if self.current.borrow().is_none() {
            return;
        }
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Images"));
        filter.add_mime_type("image/*");
        let filters = gio::ListStore::new::<gtk::FileFilter>();
        filters.append(&filter);
        let dialog = gtk::FileDialog::builder()
            .title("Insert Image")
            .filters(&filters)
            .modal(true)
            .build();
        let this = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let (Some(this), Ok(file)) = (this.upgrade(), result) else {
                return;
            };
            let Some(path) = file.path() else { return };
            this.attach_paths(&[path]);
        });
    }

    // endregion

    // region Files (decision 0018)

    /// Attaches files (picked or dropped) to the open note at the cursor.
    /// Reads, encrypts and stores files on a background thread (up to 100 MB each), then
    /// inserts them into the note they were added to.
    fn attach_paths(self: &Rc<Self>, paths: &[PathBuf]) {
        if !self.can_edit_current() {
            return;
        }
        let Some(note) = self.current.borrow().clone() else {
            return;
        };
        let paths = paths.to_vec();
        let target = note.clone();
        self.in_background(
            move |session| {
                paths
                    .iter()
                    .map(|path| {
                        let (bytes, mime, name) = read_user_file(path)?;
                        let (w, h) = image_size(&bytes, &mime).unzip();
                        session
                            .store
                            .add_attachment(&target, &bytes, &mime, &name, w, h)
                            .map_err(|e| e.to_string())
                    })
                    .collect::<Vec<_>>()
            },
            move |this, results| {
                let mut added = Vec::new();
                for result in results {
                    match result {
                        Ok(attachment) => added.push(attachment),
                        Err(e) => this.toast(&e),
                    }
                }
                this.insert_attachments(&note, added);
            },
        );
    }

    /// Accepts files dropped onto the note: they are attached where they were dropped.
    fn connect_file_drop(self: &Rc<Self>) {
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        // Before the text view's own drop handling, which would insert the file names.
        drop.set_propagation_phase(gtk::PropagationPhase::Capture);
        let this = Rc::downgrade(self);
        drop.connect_drop(move |target, value, x, y| {
            let (Some(this), Ok(list)) = (this.upgrade(), value.get::<gdk::FileList>()) else {
                return false;
            };
            if !this.can_edit_current() {
                return false;
            }
            let view = &this.editor.view;
            if let Some(widget) = target.widget()
                && let Some(point) =
                    widget.compute_point(view, &gtk::graphene::Point::new(x as f32, y as f32))
            {
                let (bx, by) = view.window_to_buffer_coords(
                    gtk::TextWindowType::Widget,
                    point.x() as i32,
                    point.y() as i32,
                );
                if let Some(iter) = view.iter_at_location(bx, by) {
                    view.buffer().place_cursor(&iter);
                }
            }
            view.grab_focus();
            let paths: Vec<PathBuf> = list.files().iter().filter_map(|f| f.path()).collect();
            this.attach_paths(&paths);
            true
        });
        self.editor.widget.add_controller(drop);
    }

    /// Pins files to the clipboard, read and encrypted on a background thread.
    fn add_file_clips(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.in_background(
            move |session| {
                paths
                    .iter()
                    .map(|path| {
                        let (bytes, mime, name) = read_user_file(path)?;
                        let (w, h) = image_size(&bytes, &mime).unzip();
                        session
                            .store
                            .add_file_clip(&bytes, &mime, &name, w, h)
                            .map(|_| ())
                            .map_err(|e| e.to_string())
                    })
                    .collect::<Vec<_>>()
            },
            |this, results| {
                for result in results {
                    match result {
                        Ok(()) => this.after_clip_change(Ok(())),
                        Err(e) => this.toast(&e),
                    }
                }
            },
        );
    }

    /// Pins a file to the clipboard (refused over 100 MB) and sends it at once.
    fn add_file_clip(self: &Rc<Self>, bytes: &[u8], mime: &str, name: &str) {
        let size = image_size(bytes, mime);
        let result = self.session.borrow_mut().store.add_file_clip(
            bytes,
            mime,
            name,
            size.map(|s| s.0),
            size.map(|s| s.1),
        );
        self.after_clip_change(result.map(|_| ()));
    }

    fn preview_attachment(self: &Rc<Self>, id: &str) {
        let Ok(record) = self.session.borrow().store.attachment(id) else {
            return self.toast("The attachment is missing");
        };
        let info = FileInfo {
            name: record.file_name,
            mime_type: record.mime_type,
            byte_size: record.byte_size,
            added_at: record.created_at,
        };
        self.show_file_preview("attachment", id, info);
    }

    fn preview_clip(self: &Rc<Self>, id: &str) {
        let Ok(clip) = self.session.borrow().store.clip(id) else {
            return;
        };
        let Some(file) = clip.file else { return };
        let info = FileInfo {
            name: file.file_name,
            mime_type: file.mime_type,
            byte_size: file.byte_size,
            added_at: clip.created_at,
        };
        self.show_file_preview("clip", id, info);
    }

    fn show_file_preview(self: &Rc<Self>, record_type: &'static str, id: &str, info: FileInfo) {
        let name = info.name.clone();
        let on_device = {
            let this = Rc::downgrade(self);
            let id = id.to_owned();
            move || {
                this.upgrade().is_some_and(|this| {
                    this.session
                        .borrow()
                        .store
                        .has_attachment_bytes(&id)
                        .unwrap_or(false)
                })
            }
        };
        let load = {
            let this = Rc::downgrade(self);
            let id = id.to_owned();
            move |done: Box<dyn FnOnce(Option<Vec<u8>>)>| match this.upgrade() {
                Some(this) => this.load_file_bytes(&id, done),
                None => done(None),
            }
        };
        let fetch = self.sync_account.borrow().is_some().then(|| {
            let this = Rc::downgrade(self);
            let id = id.to_owned();
            Box::new(move |done: Fetched| {
                if let Some(this) = this.upgrade() {
                    this.fetch_file(record_type, &id, done);
                }
            }) as Box<dyn Fn(Fetched)>
        });
        let save = {
            let this = Rc::downgrade(self);
            let name = name.clone();
            move |bytes: Vec<u8>| {
                if let Some(this) = this.upgrade() {
                    this.save_bytes(&name, bytes);
                }
            }
        };
        let open = {
            let this = Rc::downgrade(self);
            move |bytes: Vec<u8>| {
                if let Some(this) = this.upgrade() {
                    this.open_bytes(&name, &bytes);
                }
            }
        };
        file_preview::show(
            &self.window,
            info,
            file_preview::Actions {
                on_device: Box::new(on_device),
                load: Box::new(load),
                fetch,
                save: Box::new(save),
                open: Box::new(open),
            },
        );
    }

    /// Decrypts a file's bytes on a background thread (up to 100 MB take a moment).
    fn load_file_bytes(self: &Rc<Self>, id: &str, done: impl FnOnce(Option<Vec<u8>>) + 'static) {
        let id = id.to_owned();
        self.in_background(
            move |session| session.store.attachment_bytes(&id).ok().flatten(),
            move |_, bytes| done(bytes),
        );
    }

    /// "Download…" of a file clip: saves a copy, downloading it first if needed.
    fn save_clip_file(self: &Rc<Self>, id: &str) {
        let Some(file) = self
            .session
            .borrow()
            .store
            .clip(id)
            .ok()
            .and_then(|c| c.file)
        else {
            return;
        };
        let on_device = self
            .session
            .borrow()
            .store
            .has_attachment_bytes(id)
            .unwrap_or(false);
        let name = file.file_name;
        if on_device {
            let this = Rc::downgrade(self);
            return self.load_file_bytes(id, move |bytes| {
                if let (Some(this), Some(bytes)) = (this.upgrade(), bytes) {
                    this.save_bytes(&name, bytes);
                }
            });
        }
        let this = Rc::downgrade(self);
        let id = id.to_owned();
        self.fetch_file(
            "clip",
            &id.clone(),
            Box::new(move |result| {
                let Some(this) = this.upgrade() else { return };
                match result {
                    Ok(true) => this.load_file_bytes(&id, {
                        let this = Rc::downgrade(&this);
                        move |bytes| match (this.upgrade(), bytes) {
                            (Some(this), Some(bytes)) => this.save_bytes(&name, bytes),
                            (Some(this), None) => this.toast("The file is not on the server yet"),
                            _ => {}
                        }
                    }),
                    Err(e) => this.toast(&format!("Download failed: {e}")),
                    Ok(false) => this.toast("The file is not on the server yet"),
                }
            }),
        );
    }

    /// Downloads a file from the sync server; `done` runs on the main loop.
    fn fetch_file(self: &Rc<Self>, record_type: &str, id: &str, done: Fetched) {
        let worker = self.sync.borrow();
        let Some(worker) = worker
            .as_ref()
            .filter(|_| self.sync_account.borrow().is_some())
        else {
            return done(Err("Sync is off on this device".into()));
        };
        let mut pending = self.pending_files.borrow_mut();
        let waiting = pending.entry(id.to_owned()).or_default();
        waiting.push(done);
        if waiting.len() == 1 {
            worker.download_file(record_type, id);
        }
    }

    /// Runs `f` once every file is on this device (backups must be complete); without sync at
    /// once.
    fn with_all_files(self: &Rc<Self>, f: impl FnOnce(&Rc<Window>) + 'static) {
        let worker = self.sync.borrow();
        let Some(worker) = worker
            .as_ref()
            .filter(|_| self.sync_account.borrow().is_some())
        else {
            drop(worker);
            return f(self);
        };
        let mut waiting = self.after_all_files.borrow_mut();
        waiting.push(Box::new(f));
        if waiting.len() == 1 {
            self.toast("Downloading files from the sync server…");
            worker.download_all_files();
        }
    }

    fn save_bytes(self: &Rc<Self>, name: &str, bytes: Vec<u8>) {
        self.save_file("Download", name, move |w, path| {
            match std::fs::write(&path, bytes) {
                Ok(()) => w.toast("Saved"),
                Err(e) => w.toast(&format!("Could not save the file: {e}")),
            }
        });
    }

    /// Writes the bytes into the cache (removed at the next start) and opens them with the
    /// system's default app.
    fn open_bytes(&self, name: &str, bytes: &[u8]) {
        let dir = self.session.borrow().paths().cache_dir.join("open");
        let name: String = name
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | '\0'))
            .collect();
        let path = dir.join(if name.trim().is_empty() {
            "file".to_owned()
        } else {
            name
        });
        if std::fs::create_dir_all(&dir)
            .and_then(|_| std::fs::write(&path, bytes))
            .is_err()
        {
            return self.toast("Could not open the file");
        }
        gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
            Some(&self.window),
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    // endregion

    // region Folders

    fn name_dialog(
        self: &Rc<Self>,
        title: &str,
        initial: &str,
        confirm: &str,
        f: impl Fn(&Rc<Window>, String) + 'static,
    ) {
        let entry = gtk::Entry::builder()
            .text(initial)
            .activates_default(true)
            .build();
        let dialog = adw::AlertDialog::new(Some(title), None);
        dialog.set_extra_child(Some(&entry));
        dialog.add_responses(&[("cancel", "_Cancel"), ("ok", confirm)]);
        dialog.set_default_response(Some("ok"));
        dialog.set_response_appearance("ok", adw::ResponseAppearance::Suggested);
        dialog.set_response_enabled("ok", !initial.trim().is_empty());
        let d = dialog.downgrade();
        entry.connect_changed(move |e| {
            if let Some(d) = d.upgrade() {
                d.set_response_enabled("ok", !e.text().trim().is_empty());
            }
        });
        let this = Rc::downgrade(self);
        dialog.connect_response(Some("ok"), move |_, _| {
            if let Some(this) = this.upgrade() {
                f(&this, entry.text().to_string());
            }
        });
        dialog.present(Some(&self.window));
    }

    fn new_folder_dialog(self: &Rc<Self>, parent: Option<String>) {
        self.name_dialog("New Folder", "", "_Create", move |w, name| {
            let result = w
                .session
                .borrow_mut()
                .store
                .create_folder(&name, parent.as_deref());
            match result {
                Ok(_) => {
                    // Show the new subfolder right away.
                    match &parent {
                        Some(parent) => w.set_folder_expanded(parent, true),
                        None => w.refresh_sidebar(),
                    }
                }
                Err(e) => w.toast(&e.to_string()),
            }
        });
    }

    fn rename_folder_dialog(self: &Rc<Self>, id: String) {
        let name = self
            .session
            .borrow()
            .store
            .folder(&id)
            .map(|f| f.name)
            .unwrap_or_default();
        self.name_dialog("Rename Folder", &name, "_Rename", move |w, name| {
            let result = w.session.borrow_mut().store.rename_folder(&id, &name);
            w.report(result);
            w.refresh_sidebar();
            if *w.filter.borrow() == NoteFilter::Folder(Some(id.clone())) {
                w.list_title.set_title(&name);
            }
        });
    }

    fn delete_folder_dialog(self: &Rc<Self>, id: String) {
        let name = self
            .session
            .borrow()
            .store
            .folder(&id)
            .map(|f| f.name)
            .unwrap_or_default();
        let dialog = adw::AlertDialog::new(
            Some(&format!("Delete “{name}”?")),
            Some("Its notes and subfolders are moved to Recently Deleted."),
        );
        dialog.add_responses(&[("cancel", "_Cancel"), ("delete", "_Delete")]);
        dialog.set_response_appearance("delete", adw::ResponseAppearance::Destructive);
        let this = Rc::downgrade(self);
        dialog.connect_response(Some("delete"), move |_, _| {
            let Some(this) = this.upgrade() else { return };
            this.leave_current_note();
            let result = this.session.borrow_mut().store.delete_folder(&id);
            this.report(result);
            this.refresh_sidebar();
            this.select_filter(NoteFilter::All);
            this.refresh_sidebar();
        });
        dialog.present(Some(&self.window));
    }

    // endregion

    // region Files

    fn save_file(
        self: &Rc<Self>,
        title: &str,
        name: &str,
        f: impl FnOnce(&Rc<Window>, PathBuf) + 'static,
    ) {
        let dialog = gtk::FileDialog::builder()
            .title(title)
            .initial_name(name)
            .modal(true)
            .build();
        let this = Rc::downgrade(self);
        dialog.save(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(this), Ok(file)) = (this.upgrade(), result)
                && let Some(path) = file.path()
            {
                f(&this, path);
            }
        });
    }

    fn open_file(self: &Rc<Self>, title: &str, f: impl FnOnce(&Rc<Window>, PathBuf) + 'static) {
        let dialog = gtk::FileDialog::builder().title(title).modal(true).build();
        let this = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(this), Ok(file)) = (this.upgrade(), result)
                && let Some(path) = file.path()
            {
                f(&this, path);
            }
        });
    }

    fn file_name_for_current(&self, extension: &str) -> String {
        let title = self.editor.document().title();
        let clean: String = title
            .chars()
            .filter(|c| c.is_alphanumeric() || " _-".contains(*c))
            .take(60)
            .collect();
        let clean = clean.trim();
        format!(
            "{}.{extension}",
            if clean.is_empty() { "Note" } else { clean }
        )
    }

    fn export_note(self: &Rc<Self>) {
        self.save_now();
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let name = self.file_name_for_current("opennote");
        self.save_file("Share Note", &name, move |w, path| {
            // The note's files must be on this device to go into the file.
            w.with_all_files(move |w| {
                w.in_background(
                    move |session| session.export_shared_note(&id, &path),
                    |w, result| match result {
                        Ok(()) => w.toast("Note exported"),
                        Err(e) => w.toast(&e.to_string()),
                    },
                );
            });
        });
    }

    fn export_markdown(self: &Rc<Self>) {
        self.save_now();
        if self.current.borrow().is_none() {
            return;
        }
        let document = self.editor.document();
        let name = self.file_name_for_current("md");
        self.save_file("Export as Markdown", &name, move |w, path| {
            let names = {
                let session = w.session.borrow();
                document
                    .attachment_ids()
                    .into_iter()
                    .filter_map(|id| {
                        session
                            .store
                            .attachment(&id)
                            .ok()
                            .map(|a| (id, a.file_name))
                    })
                    .collect::<HashMap<_, _>>()
            };
            let markdown =
                opennotes_app::opennotes_core::markdown::export_markdown(&document, |id| {
                    names.get(id).cloned()
                });
            match std::fs::write(&path, markdown) {
                Ok(()) => w.toast("Markdown exported"),
                Err(e) => w.toast(&e.to_string()),
            }
        });
    }

    fn import_note(self: &Rc<Self>) {
        self.open_file("Import Shared Note", |w, path| {
            let folder = match &*w.filter.borrow() {
                NoteFilter::Folder(Some(id)) => Some(id.clone()),
                _ => None,
            };
            w.in_background(
                move |session| session.import_shared_note(&path, folder.as_deref()),
                |w, result| match result {
                    Ok(id) => {
                        w.refresh_sidebar();
                        w.open_note_anywhere(&id);
                        w.toast("Note imported");
                    }
                    Err(e) => w.toast(&format!("Import failed: {e}")),
                },
            );
        });
    }

    fn export_backup_dialog(self: &Rc<Self>) {
        self.save_now();
        let dialog = adw::AlertDialog::new(
            Some("Export All Notes"),
            Some(
                "An encrypted backup gets a password you choose next; only it opens the backup. A plain backup can be read by anyone who has the file.",
            ),
        );
        dialog.add_responses(&[
            ("cancel", "_Cancel"),
            ("plain", "_Not Encrypted"),
            ("encrypted", "_Encrypted"),
        ]);
        dialog.set_response_appearance("encrypted", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some("encrypted"));
        let this = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            let Some(this) = this.upgrade() else { return };
            let encrypted = match response {
                "encrypted" => true,
                "plain" => false,
                _ => return,
            };
            let date = glib::DateTime::now_local()
                .ok()
                .and_then(|d| d.format("%Y-%m-%d").ok())
                .map(|s| s.to_string())
                .unwrap_or_default();
            let name = format!(
                "open-notes-{date}.{}",
                if encrypted { "onbackup" } else { "zip" }
            );
            let save = move |w: &Rc<Window>, password: Option<(String, Option<String>)>| {
                w.save_file("Export Backup", &name.clone(), move |w, path| {
                    // Files other than images may still be on the server only (decision 0018).
                    w.with_all_files(move |w| {
                        let encrypted = password.is_some();
                        w.toast("Exporting…");
                        w.in_background(
                            move |session| {
                                let password =
                                    password.as_ref().map(|(p, h)| (p.as_str(), h.as_deref()));
                                session.export_backup(&path, password)
                            },
                            move |w, result| match result {
                                Ok(n) => w.toast(&format!(
                                    "Exported {n} notes{}",
                                    if encrypted { " (encrypted)" } else { "" }
                                )),
                                Err(e) => w.toast(&e.to_string()),
                            },
                        );
                    });
                });
            };
            if encrypted {
                crate::dialogs::new_password(
                    &this,
                    "Password for This Backup",
                    "The backup is encrypted with this password; you need it to import the backup. It can’t be reset – if you forget it, the backup can’t be opened.",
                    move |w, password, hint| save(w, Some((password.to_owned(), hint.map(str::to_owned)))),
                );
            } else {
                save(&this, None);
            }
        });
        dialog.present(Some(&self.window));
    }

    fn import_backup(self: &Rc<Self>) {
        self.open_file(
            "Import Backup",
            |w, path| match Session::is_encrypted_backup(&path) {
                Ok(true) => w.ask_backup_password(path, false),
                Ok(false) => w.run_import(path, None),
                Err(e) => w.toast(&e.to_string()),
            },
        );
    }

    fn ask_backup_password(self: &Rc<Self>, path: PathBuf, again: bool) {
        let (title, body) = ("Encrypted Backup", "Enter the password of the backup.");
        let import = move |w: &Rc<Window>, password: &str| {
            w.run_import(path.clone(), Some(password.to_owned()));
            true
        };
        if again {
            crate::dialogs::ask_password_again(self, title, body, import);
        } else {
            crate::dialogs::ask_password(self, title, body, import);
        }
    }

    /// Imports a backup on a background thread; the notes can't be changed meanwhile. A wrong
    /// password asks again.
    fn run_import(self: &Rc<Self>, path: PathBuf, password: Option<String>) {
        self.leave_current_note();
        self.outer.set_sensitive(false);
        self.toast("Importing…");
        let source = path.clone();
        self.in_background(
            move |session| session.import_backup(&source, password.as_deref()),
            move |w, result| {
                w.outer.set_sensitive(true);
                match result {
                    Ok(r) => {
                        w.images.clear();
                        w.refresh_sidebar();
                        w.refresh_list();
                        w.toast(&format!(
                            "Imported {} new and {} updated notes",
                            r.notes_added, r.notes_updated
                        ));
                    }
                    Err(opennotes_app::AppError::WrongPassword) => {
                        w.ask_backup_password(path, true);
                    }
                    Err(e) => w.toast(&format!("Import failed: {e}")),
                }
            },
        );
    }

    // endregion

    // region Test helpers (used by examples/tour.rs)

    #[doc(hidden)]
    pub fn test_select_sidebar(&self, title: &str) {
        let index = self
            .sidebar_items
            .borrow()
            .iter()
            .position(|i| i.as_ref().is_some_and(|i| i.title == title));
        if let Some(row) = index.and_then(|i| self.sidebar.row_at_index(i as i32)) {
            self.sidebar.select_row(Some(&row));
            row.activate();
        }
    }

    #[doc(hidden)]
    pub fn test_open_note(self: &Rc<Self>, title: &str) {
        let index = self
            .list_items
            .borrow()
            .iter()
            .position(|n| n.title == title);
        if let Some(i) = index {
            self.list.select(i, true);
            self.activate_position(i);
        }
    }

    /// Drops the note with `title` on the sidebar entry `target` (as drag and drop does).
    #[doc(hidden)]
    pub fn test_drop(self: &Rc<Self>, title: &str, target: &str) {
        let id = self
            .list_items
            .borrow()
            .iter()
            .find(|n| n.title == title)
            .map(|n| n.id.clone());
        let filter = self
            .sidebar_items
            .borrow()
            .iter()
            .flatten()
            .find(|i| i.title == target)
            .map(|i| i.filter.clone());
        if let (Some(id), Some(filter)) = (id, filter) {
            self.drop_notes(&[id], &filter);
        }
    }

    #[doc(hidden)]
    pub fn test_find(&self, query: &str) {
        self.find.toggle.set_active(true);
        self.find.entry.set_text(query);
    }

    /// A left click on the note with this title, with or without Ctrl/Shift.
    #[doc(hidden)]
    pub fn test_click_note(self: &Rc<Self>, title: &str, ctrl: bool, shift: bool) {
        let index = self
            .list_items
            .borrow()
            .iter()
            .position(|n| n.title == title);
        if let Some(i) = index {
            self.click_position(i, ctrl, shift);
        }
    }

    /// A click outside the note rows.
    #[doc(hidden)]
    pub fn test_click_outside(&self) {
        self.collapse_selection();
    }

    /// Selects the notes with these titles in the list (as Ctrl+click would).
    #[doc(hidden)]
    pub fn test_select_notes(&self, titles: &[&str]) {
        let positions: Vec<usize> = self
            .list_items
            .borrow()
            .iter()
            .enumerate()
            .filter(|(_, note)| titles.contains(&note.title.as_str()))
            .map(|(i, _)| i)
            .collect();
        self.list.set_selected(&positions);
    }

    /// Opens the right-click menu of the note with this title.
    #[doc(hidden)]
    pub fn test_context_menu(self: &Rc<Self>, title: &str) {
        let index = self
            .list_items
            .borrow()
            .iter()
            .position(|n| n.title == title);
        let Some(i) = index else { return };
        let key = self.list.entries()[i].key.clone();
        self.list.focus(i);
        let row = self
            .list
            .row_widget(&key)
            .unwrap_or_else(|| self.list.view.clone().upcast());
        self.note_context_menu(&row, i, 40.0, 20.0);
    }

    #[doc(hidden)]
    pub fn test_action(&self, name: &str) {
        let _ =
            gtk::prelude::WidgetExt::activate_action(&self.window, &format!("win.{name}"), None);
    }

    /// Shows a sync status as if a pass had reported it (the tour's "storage full").
    #[doc(hidden)]
    pub fn test_sync_status(self: &Rc<Self>, status: SyncStatus) {
        self.on_sync_event(SyncEvent::Status(status));
    }

    #[doc(hidden)]
    pub fn test_action_with(&self, name: &str, value: &str) {
        let _ = gtk::prelude::WidgetExt::activate_action(
            &self.window,
            &format!("win.{name}"),
            Some(&value.to_variant()),
        );
    }

    /// Pins `text` to the clipboard (as the entry does).
    #[doc(hidden)]
    pub fn test_add_clip(self: &Rc<Self>, text: &str) {
        if let Some(add) = self.clipboard.callbacks.borrow().add.as_ref() {
            add(text.to_owned());
        }
    }

    /// Pins a file to the clipboard (as a drop or "Add File" does).
    #[doc(hidden)]
    pub fn test_add_file_clip(self: &Rc<Self>, bytes: &[u8], mime: &str, name: &str) {
        self.add_file_clip(bytes, mime, name);
    }

    /// Opens the preview of the clip or open note's attachment named `name`.
    #[doc(hidden)]
    pub fn test_preview_file(self: &Rc<Self>, name: &str) {
        let (clip, attachment) = {
            let session = self.session.borrow();
            let clip = session
                .store
                .clips()
                .unwrap_or_default()
                .into_iter()
                .find(|c| c.file.as_ref().is_some_and(|f| f.file_name == name));
            let attachment = self.current.borrow().as_ref().and_then(|note| {
                session
                    .store
                    .attachments_of(note)
                    .unwrap_or_default()
                    .into_iter()
                    .find(|a| a.file_name == name)
            });
            (clip, attachment)
        };
        if let Some(clip) = clip {
            self.preview_clip(&clip.id);
        } else if let Some(a) = attachment {
            self.preview_attachment(&a.id);
        }
    }

    /// Shows the clipboard (as its sidebar row does).
    #[doc(hidden)]
    pub fn test_show_clipboard(self: &Rc<Self>) {
        self.show_clipboard();
    }

    /// The current list's sort as the menu shows it.
    #[doc(hidden)]
    pub fn test_sort_state(&self) -> String {
        self.sort_action
            .state()
            .and_then(|v| v.str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// Folds the folders column (the button at its bottom).
    #[doc(hidden)]
    pub fn test_fold_sidebar(&self, folded: bool) {
        self.outer.set_show_sidebar(!folded);
    }

    /// Drops the folder `name` before / after / into the folder `target` (as drag and drop does).
    #[doc(hidden)]
    pub fn test_place_folder(self: &Rc<Self>, name: &str, target: &str, how: &str) {
        let id_of = |n: &str| {
            self.session
                .borrow()
                .store
                .folders()
                .unwrap_or_default()
                .into_iter()
                .find(|f| f.folder.name == n)
                .map(|f| f.folder.id)
        };
        let drop = match how {
            "before" => FolderDrop::Before,
            "after" => FolderDrop::After,
            _ => FolderDrop::Into,
        };
        if let (Some(id), Some(target)) = (id_of(name), id_of(target)) {
            self.drop_folder(&id, Some((target, drop)));
        }
    }

    /// Creates folder `name` inside the folder named `parent` (top level if there is none) and
    /// shows or hides `parent`'s subfolders.
    #[doc(hidden)]
    pub fn test_subfolder(self: &Rc<Self>, name: &str, parent: &str, expanded: bool) {
        let parent_id = (|| {
            let mut session = self.session.borrow_mut();
            let store = &mut session.store;
            let existing = store.folders().ok()?;
            let id = match existing.iter().find(|f| f.folder.name == parent) {
                Some(f) => f.folder.id.clone(),
                None => store.create_folder(parent, None).ok()?.id,
            };
            if !existing.iter().any(|f| f.folder.name == name) {
                store.create_folder(name, Some(&id)).ok()?;
            }
            Some(id)
        })();
        if let Some(id) = parent_id {
            self.set_folder_expanded(&id, expanded);
        }
    }

    #[doc(hidden)]
    pub fn test_show_text_options(&self, show: bool) {
        // The bar is: find row, formatting panel, buttons.
        if let Some(container) = self
            .format_bar
            .first_child()
            .and_then(|find| find.next_sibling())
            .and_downcast::<gtk::Revealer>()
        {
            container.set_reveal_child(show);
        }
    }

    #[doc(hidden)]
    pub fn test_insert_drawing(self: &Rc<Self>) {
        self.attach_bytes(&crate::drawing::test_png(), "image/png", "Drawing.png");
    }

    #[doc(hidden)]
    pub fn test_open_drawing_dialog(self: &Rc<Self>) -> adw::Dialog {
        crate::drawing::open(&self.window, |_, _, _| {})
    }

    #[doc(hidden)]
    pub fn test_set_pinned(&self, pinned: bool) {
        self.pin_action.change_state(&pinned.to_variant());
    }

    /// Rebuilds the notes list as an autosave or sync does (for `examples/list_bench.rs`).
    #[doc(hidden)]
    pub fn test_refresh_list(self: &Rc<Self>) {
        self.refresh_list();
    }

    /// Types into the open note and saves at once, as the autosave does.
    #[doc(hidden)]
    pub fn test_type_and_save(self: &Rc<Self>, text: &str) {
        let buffer = self.editor.view.buffer();
        buffer.insert(&mut buffer.end_iter(), text);
        self.dirty.set(true);
        self.save_now();
    }

    #[doc(hidden)]
    pub fn test_search(self: &Rc<Self>, query: &str) {
        self.search_bar.set_search_mode(true);
        self.search_entry.set_text(query);
        // At once, not after the entry's typing delay.
        self.refresh_list();
    }

    #[doc(hidden)]
    pub fn test_new_note(self: &Rc<Self>) {
        self.new_note();
    }

    #[doc(hidden)]
    /// Moves to the note with this title with the arrow keys (GTK selects the row); returns the
    /// title of the note that is open afterwards.
    #[doc(hidden)]
    pub fn test_arrow_to(&self, title: &str) -> Option<String> {
        let index = self
            .list_items
            .borrow()
            .iter()
            .position(|n| n.title == title)?;
        self.list.test_user_select(index);
        let current = self.current.borrow().clone()?;
        let items = self.list_items.borrow();
        items
            .iter()
            .find(|n| n.id == current)
            .map(|n| n.title.clone())
    }

    pub fn test_current_note(&self) -> Option<String> {
        self.current.borrow().clone()
    }

    #[doc(hidden)]
    pub fn editor(&self) -> &Rc<Editor> {
        &self.editor
    }

    /// Renders the window into a PNG file.
    #[doc(hidden)]
    #[doc(hidden)]
    pub fn test_show_update_popover(&self) {
        self.update_button.popup();
    }

    pub fn test_snapshot(&self, path: &std::path::Path) {
        crate::snapshot(self.window.upcast_ref(), path);
    }

    /// Opens the last image of the current note in the viewer (optionally in crop mode) and
    /// returns the viewer window.
    #[doc(hidden)]
    pub fn test_show_last_image(self: &Rc<Self>, cropping: bool) -> Option<gtk::Window> {
        let images: Vec<ImageEntry> = self
            .editor
            .document()
            .blocks
            .into_iter()
            .filter_map(|b| match b {
                Block::Attachment(a) => Some(a),
                _ => None,
            })
            .map(|block| {
                let editor = Rc::downgrade(&self.editor);
                let on_change: Box<dyn Fn(AttachmentBlock)> = Box::new(move |block| {
                    if let Some(editor) = editor.upgrade() {
                        editor.test_replace_image(block);
                    }
                });
                (block, on_change)
            })
            .collect();
        let last = images.len().checked_sub(1)?;
        self.show_images(images, last, cropping)
    }

    /// Adds an image from bytes to the open note (for tests).
    #[doc(hidden)]
    pub fn test_attach_image(self: &Rc<Self>, bytes: &[u8], mime: &str, name: &str) {
        self.attach_bytes(bytes, mime, name);
    }

    /// Sets the display width of the last image (for tests).
    #[doc(hidden)]
    pub fn test_last_image_width(&self, percent: Option<u32>) {
        if let Some(mut block) = self.test_last_image() {
            block.width = percent;
            self.editor.test_replace_image(block);
        }
    }

    /// Crops the last image (for tests).
    #[doc(hidden)]
    pub fn test_crop_last_image(self: &Rc<Self>, corners: Corners) {
        if let Some(block) = self.test_last_image() {
            let editor = self.editor.clone();
            let apply = move |block| editor.test_replace_image(block);
            if let Err(message) = self.crop_block(&block, &corners, &apply) {
                println!("crop failed: {message}");
            }
        }
    }

    /// Opens "Draw on Image" on the note's last image.
    #[doc(hidden)]
    pub fn test_draw_on_last_image(self: &Rc<Self>) -> Option<adw::Dialog> {
        let block = self.test_last_image()?;
        let editor = self.editor.clone();
        self.draw_on_image((
            block,
            Box::new(move |block| editor.test_replace_image(block)),
        ))
    }

    /// Bakes a sample drawing into the note's last image, as saving the pad would.
    #[doc(hidden)]
    pub fn test_bake_drawing_on_last_image(self: &Rc<Self>) {
        let Some(block) = self.test_last_image() else {
            return;
        };
        let Some((image, jpeg)) = self.upright_image(&block.attachment_id) else {
            return;
        };
        let bytes = crate::drawing::test_render_on_image(&image, jpeg);
        let editor = self.editor.clone();
        let apply = move |block| editor.test_replace_image(block);
        self.replace_image(
            &block,
            &apply,
            &bytes,
            jpeg,
            (image.width(), image.height()),
        );
    }

    /// One step through the notes search (Enter / Shift+Enter); returns the open note's title
    /// and the current hit and number of hits in it.
    #[doc(hidden)]
    pub fn test_step_search(self: &Rc<Self>, delta: i32) -> (String, usize, usize) {
        self.step_search(delta);
        let title = self
            .current
            .borrow()
            .as_ref()
            .and_then(|id| self.session.borrow().store.note_summary(id).ok())
            .map(|n| n.title)
            .unwrap_or_default();
        let (i, n) = self.editor.find_position();
        (title, i, n)
    }

    /// Whether background jobs (`in_background`) are still running.
    #[doc(hidden)]
    pub fn test_busy(&self) -> bool {
        self.busy.get() > 0
    }

    /// Attaches files to the open note as dropping them does (in the background).
    #[doc(hidden)]
    pub fn test_attach_paths(self: &Rc<Self>, paths: &[PathBuf]) {
        self.attach_paths(paths);
    }

    /// Pins files to the clipboard as "Add File" does (in the background).
    #[doc(hidden)]
    pub fn test_add_file_clips(self: &Rc<Self>, paths: Vec<PathBuf>) {
        self.add_file_clips(paths);
    }

    /// File names of the open note's attachments, in document order.
    #[doc(hidden)]
    pub fn test_attachment_names(&self) -> Vec<String> {
        let session = self.session.borrow();
        self.editor
            .document()
            .attachment_ids()
            .iter()
            .filter_map(|id| session.store.attachment(id).ok().map(|a| a.file_name))
            .collect()
    }

    /// Crops the last image like the viewer does (in the background); `done` gets the result.
    #[doc(hidden)]
    pub fn test_crop_last_image_in_background(
        self: &Rc<Self>,
        corners: Corners,
        done: impl FnOnce(Result<String, String>) + 'static,
    ) {
        let Some(block) = self.test_last_image() else {
            return done(Err("no image".into()));
        };
        let editor = self.editor.clone();
        let apply: Rc<dyn Fn(AttachmentBlock)> = Rc::new(move |b| editor.test_replace_image(b));
        self.crop_block_in_background(&block, corners, apply, move |r| {
            done(r.map(|b| b.attachment_id))
        });
    }

    /// Exports a plain or encrypted backup (in the background).
    #[doc(hidden)]
    pub fn test_export_backup(self: &Rc<Self>, path: PathBuf, password: Option<&str>) {
        let password = password.map(|p| (p.to_owned(), None::<String>));
        self.in_background(
            move |session| {
                let password = password.as_ref().map(|(p, h)| (p.as_str(), h.as_deref()));
                session.export_backup(&path, password)
            },
            |w, result| match result {
                Ok(n) => w.toast(&format!("Exported {n} notes")),
                Err(e) => w.toast(&e.to_string()),
            },
        );
    }

    /// Imports a backup as the import dialog does (in the background).
    #[doc(hidden)]
    pub fn test_import_backup(self: &Rc<Self>, path: PathBuf, password: Option<&str>) {
        self.run_import(path, password.map(str::to_owned));
    }

    /// Notes in the store (not only the list).
    #[doc(hidden)]
    pub fn test_note_count(&self) -> u32 {
        self.session.borrow().store.counts().map_or(0, |c| c.all)
    }

    /// Clips in the store.
    #[doc(hidden)]
    pub fn test_clip_names(&self) -> Vec<String> {
        self.session
            .borrow()
            .store
            .clips()
            .unwrap_or_default()
            .into_iter()
            .map(|c| c.file.map_or(c.text, |f| f.file_name))
            .collect()
    }

    /// Whether the password dialog is open (after a wrong backup password).
    #[doc(hidden)]
    pub fn test_dialog_title(&self) -> Option<String> {
        self.window
            .visible_dialog()
            .and_then(|d| d.downcast::<adw::AlertDialog>().ok())
            .and_then(|d| d.heading())
            .map(|h| h.to_string())
    }

    fn test_last_image(&self) -> Option<AttachmentBlock> {
        self.editor
            .document()
            .blocks
            .into_iter()
            .rev()
            .find_map(|b| match b {
                Block::Attachment(a) => Some(a),
                _ => None,
            })
    }

    // endregion

    // region Sync

    /// Starts the sync worker; its events arrive on the main loop.
    fn start_sync(self: &Rc<Self>) {
        let (sender, receiver) = async_channel::unbounded::<SyncEvent>();
        let worker = self.session.borrow().start_sync(move |event| {
            let _ = sender.send_blocking(event);
        });
        match worker {
            Ok(worker) => {
                worker.set_lan_enabled(self.prefs.borrow().lan_sync);
                *self.sync.borrow_mut() = Some(worker);
            }
            Err(e) => return self.toast(&format!("Sync is unavailable: {e}")),
        }
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while let Ok(event) = receiver.recv().await {
                match this.upgrade() {
                    Some(this) => this.on_sync_event(event),
                    None => break,
                }
            }
        });
    }

    pub fn sync_now(&self) {
        if let Some(sync) = self.sync.borrow().as_ref() {
            sync.sync_now();
        }
    }

    /// Asks for a pass if local changes wait to be pushed (called after every list refresh,
    /// which follows every change).
    fn sync_if_dirty(&self) {
        if self.sync_account.borrow().is_none() {
            return;
        }
        if self.session.borrow().store.dirty_count().unwrap_or(0) > 0 {
            self.sync_now();
        }
    }

    /// The open settings dialog (for the tour).
    #[doc(hidden)]
    pub fn test_settings_dialog(&self) -> Option<Rc<crate::settings::SettingsDialog>> {
        self.settings_dialog.borrow().clone()
    }

    /// The open sync dialog (for the tours).
    #[doc(hidden)]
    pub fn test_sync_dialog(&self) -> Option<Rc<crate::sync_dialog::SyncDialog>> {
        self.sync_dialog.borrow().clone()
    }

    /// Runs `f` with the sync worker (account actions from the sync dialog).
    pub fn with_sync(&self, f: impl FnOnce(&opennotes_app::sync::SyncWorker)) {
        if let Some(sync) = self.sync.borrow().as_ref() {
            f(sync);
        }
    }

    /// Closes the sync dialog (its `closed` handler borrows `sync_dialog`, so take it first).
    fn close_sync_dialog(&self) {
        let dialog = self.sync_dialog.borrow_mut().take();
        if let Some(dialog) = dialog {
            dialog.dialog.close();
        }
    }

    pub fn show_sync_dialog(self: &Rc<Self>) {
        let dialog = crate::sync_dialog::SyncDialog::present(
            self,
            self.sync_account.borrow().as_ref(),
            &self.sync_status.borrow(),
        );
        let this = Rc::downgrade(self);
        dialog.dialog.connect_closed(move |_| {
            if let Some(this) = this.upgrade() {
                this.sync_dialog.borrow_mut().take();
            }
        });
        *self.sync_dialog.borrow_mut() = Some(dialog);
        if self.sync_account.borrow().is_some()
            && let Some(sync) = self.sync.borrow().as_ref()
        {
            sync.list_devices();
            sync.load_storage();
        }
    }

    fn on_sync_event(self: &Rc<Self>, event: SyncEvent) {
        match event {
            SyncEvent::Status(status) => {
                if status == SyncStatus::LoggedOut && *self.sync_status.borrow() != status {
                    self.toast("Sync: this device was logged out – add it again");
                }
                if status == SyncStatus::Removed && *self.sync_status.borrow() != status {
                    self.toast("This device was removed from sync – its notes stay here");
                }
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.set_status(&status);
                }
                *self.sync_status.borrow_mut() = status;
                self.update_sync_icon();
            }
            SyncEvent::Account(account) => {
                let joined = account.is_some() && self.sync_dialog.borrow().is_some();
                // A new account's passphrase stays on screen until it was saved.
                let keep = self
                    .sync_dialog
                    .borrow()
                    .as_ref()
                    .is_some_and(|d| d.showing_passphrase());
                if !keep {
                    self.close_sync_dialog();
                }
                if joined {
                    self.toast("Sync is on");
                } else if account.is_none()
                    && self.sync_account.borrow().is_some()
                    && *self.sync_status.borrow() != SyncStatus::Removed
                {
                    self.toast("Sync is off – notes stay on this device");
                }
                *self.sync_account.borrow_mut() = account;
                self.update_sync_icon();
            }
            SyncEvent::Devices(devices) => {
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.set_devices(&devices);
                }
            }
            SyncEvent::Peers(peers) => {
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.set_peers(&peers);
                }
                *self.lan_peers.borrow_mut() = peers;
            }
            SyncEvent::Storage(usage) => {
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.set_storage(&usage);
                }
            }
            SyncEvent::AccountFailed(message) | SyncEvent::ActionFailed(message) => {
                match self.sync_dialog.borrow().as_ref() {
                    Some(dialog) => dialog.show_error(&message),
                    None => self.toast(&message),
                }
            }
            SyncEvent::Registered(words) => {
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.show_passphrase(&words, false);
                }
            }
            SyncEvent::Regenerated(result) => match (self.sync_dialog.borrow().as_ref(), result) {
                (Some(dialog), Ok(words)) => dialog.show_passphrase(&words, true),
                (Some(dialog), Err(e)) => dialog.show_error(&e),
                (None, Err(e)) => self.toast(&e),
                (None, Ok(_)) => {}
            },
            SyncEvent::Pairing(event) => {
                if let Some(dialog) = self.sync_dialog.borrow().as_ref() {
                    dialog.on_pairing(event);
                }
            }
            SyncEvent::FileDownloaded { id, result } => {
                let waiting = self
                    .pending_files
                    .borrow_mut()
                    .remove(&id)
                    .unwrap_or_default();
                for done in waiting {
                    done(result.clone());
                }
            }
            SyncEvent::AllFilesDownloaded(result) => {
                if let Err(e) = &result {
                    self.toast(&format!("Some files could not be downloaded: {e}"));
                }
                let waiting = std::mem::take(&mut *self.after_all_files.borrow_mut());
                for f in waiting {
                    f(self);
                }
            }
            SyncEvent::Finished(report) => {
                self.sweep_attachments();
                if report.changed.is_empty() {
                    return;
                }
                for (kind, id) in &report.changed {
                    if kind == "attachment" {
                        self.images.forget(id);
                    }
                }
                let changed = |kind: &str| report.changed.iter().any(|(k, _)| k == kind);
                if changed("settings") {
                    self.reload_settings();
                }
                if changed("clip") {
                    self.refresh_clipboard();
                }
                let current = self.current.borrow().clone();
                if let Some(id) = current
                    && report.changed.iter().any(|(_, changed)| *changed == id)
                {
                    self.reload_current_after_sync(&id);
                }
                self.refresh_sidebar();
                self.refresh_list();
            }
        }
    }

    /// The open note changed on another device: merge pending edits or show the new version,
    /// keeping the cursor.
    fn reload_current_after_sync(self: &Rc<Self>, id: &str) {
        if self.dirty.get() {
            // save_now merges the edits with the stored version and shows the result.
            return self.save_now();
        }
        let (summary, document) = {
            let session = self.session.borrow();
            (session.store.note_summary(id), session.store.document(id))
        };
        let (Ok(summary), Ok(document)) = (summary, document) else {
            return self.show_note(None);
        };
        let was_in_trash = !self.format_bar.is_visible();
        if summary.trashed_at.is_some() != was_in_trash {
            return self.show_note(Some(id.to_owned()));
        }
        if self.loaded.borrow().as_ref() == Some(&document) {
            return;
        }
        let cursor = self.editor.cursor_offset();
        self.editor.set_document(&document);
        self.editor.set_cursor_offset(cursor);
        self.editor
            .set_dates(summary.updated_at, summary.created_at);
        self.editor_page.set_title(if summary.title.is_empty() {
            "New Note"
        } else {
            &summary.title
        });
        *self.loaded.borrow_mut() = Some(document);
    }

    /// Same states and texts as the Android indicator: synced, synchronizing (turning), cloud
    /// storage full (with a banner above the notes list) or offline (other problems count as
    /// offline: nothing reaches the server). Hidden while sync is off.
    fn update_sync_icon(&self) {
        let status = self.sync_status.borrow();
        let configured = self.sync_account.borrow().is_some();
        let visible = configured || *status == SyncStatus::LoggedOut;
        let (name, text) = match &*status {
            SyncStatus::Syncing => ("sync-busy-symbolic", "Synchronizing…".to_owned()),
            SyncStatus::Off | SyncStatus::UpToDate(_) => {
                ("sync-done-symbolic", "All notes are up to date.".to_owned())
            }
            SyncStatus::Offline(_) => (
                "sync-offline-symbolic",
                "Offline – changes are kept on this device and sent later.".to_owned(),
            ),
            SyncStatus::LoggedOut => (
                "sync-offline-symbolic",
                "Not syncing: this device was logged out. Add it again in the menu → Sync."
                    .to_owned(),
            ),
            SyncStatus::Removed => (
                "sync-offline-symbolic",
                "Not syncing: this device was removed from the account.".to_owned(),
            ),
            SyncStatus::StorageFull(_) => (
                "sync-full-symbolic",
                "The cloud storage is full: new changes stay on this device until there is space \
                 (Settings → Sync → Cloud Storage)."
                    .to_owned(),
            ),
            SyncStatus::Error(e) => ("sync-offline-symbolic", format!("Not syncing: {e}")),
        };
        // The clipboard has its own copy, so uploads of new clips show there too.
        for icon in [&self.sync_icon, &self.clipboard.sync_icon] {
            icon.set_visible(visible);
            icon.set_icon_name(Some(name));
            icon.set_tooltip_text(Some(&text));
            if matches!(&*status, SyncStatus::Syncing) {
                icon.add_css_class("sync-turning");
            } else {
                icon.remove_css_class("sync-turning");
            }
        }
        self.storage_banner
            .set_revealed(matches!(&*status, SyncStatus::StorageFull(_)));
        drop(status);
        self.refresh_settings_dialog();
    }

    /// "user on server · status" for the Sync row in Settings, or `None` without an account.
    pub fn sync_summary(&self) -> Option<String> {
        let account = self.sync_account.borrow();
        let account = account.as_ref()?;
        Some(format!(
            "{} on {} · {}",
            account.username,
            account
                .server_url
                .trim_start_matches("https://")
                .trim_end_matches('/'),
            crate::sync_dialog::status_text(&self.sync_status.borrow()),
        ))
    }

    // region Updates (decision 0023)

    /// Shows a known update and checks once a day (at start, then hourly whether a day passed).
    fn start_update_checks(self: &Rc<Self>) {
        self.refresh_update_icon();
        self.check_updates(false);
        let this = Rc::downgrade(self);
        glib::timeout_add_seconds_local(60 * 60, move || {
            let Some(this) = this.upgrade() else {
                return glib::ControlFlow::Break;
            };
            this.check_updates(false);
            glib::ControlFlow::Continue
        });
    }

    /// Asks GitHub off the main thread: when due, or at once with `now` (Settings → Check Now).
    pub fn check_updates(self: &Rc<Self>, now: bool) {
        let due = {
            let prefs = self.prefs.borrow();
            if now {
                prefs.update_check && opennotes_app::updates::is_release_build()
            } else {
                opennotes_app::updates::check_due(&prefs)
            }
        };
        if !due || self.checking_updates.replace(true) {
            return;
        }
        self.refresh_settings_dialog();
        let this = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(opennotes_app::updates::check).await;
            let Some(this) = this.upgrade() else { return };
            this.checking_updates.set(false);
            match result {
                Ok(Ok(found)) => this.update_prefs(|p| opennotes_app::updates::record(p, found)),
                Ok(Err(e)) => {
                    log::info!("update check failed: {e}");
                    if now {
                        this.toast("Couldn’t reach GitHub to check for updates");
                    }
                }
                Err(_) => {}
            }
            this.refresh_update_icon();
            this.refresh_settings_dialog();
        });
    }

    /// Turns the daily check on or off (Settings).
    pub fn set_update_check(self: &Rc<Self>, on: bool) {
        self.update_prefs(|p| p.update_check = on);
        self.refresh_update_icon();
        if on {
            self.check_updates(false);
        }
    }

    pub fn update_check_enabled(&self) -> bool {
        self.prefs.borrow().update_check
    }

    pub fn checking_updates(&self) -> bool {
        self.checking_updates.get()
    }

    /// The newer release, if one is known.
    pub fn known_update(&self) -> Option<opennotes_app::updates::KnownUpdate> {
        opennotes_app::updates::known(&self.prefs.borrow()).cloned()
    }

    /// When GitHub last answered (seconds since 1970, 0: never).
    pub fn last_update_check(&self) -> u64 {
        self.prefs.borrow().last_update_check
    }

    /// Opens a release page in the browser.
    pub fn open_release_page(&self, url: &str) {
        gtk::UriLauncher::new(url).launch(Some(&self.window), gio::Cancellable::NONE, |_| {});
    }

    fn refresh_update_icon(self: &Rc<Self>) {
        let known = self.known_update();
        for button in [&self.update_button, &self.clipboard.update_button] {
            button.set_visible(known.is_some());
            let Some(update) = &known else { continue };
            button.set_tooltip_text(Some(&format!("Open Notes {} is available", update.version)));
            button.set_popover(Some(&self.update_popover(update)));
        }
    }

    /// "Open Notes v… is available" with a button to its release page.
    fn update_popover(self: &Rc<Self>, update: &opennotes_app::updates::KnownUpdate) -> gtk::Popover {
        let content = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_top(12)
            .margin_bottom(12)
            .margin_start(12)
            .margin_end(12)
            .build();
        let title = gtk::Label::builder()
            .label(format!("Open Notes {} is available", update.version))
            .xalign(0.0)
            .css_classes(["heading"])
            .build();
        let text = gtk::Label::builder()
            .label(format!(
                "You have {}. Download the new version from its release page.",
                opennotes_version::VERSION
            ))
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(36)
            .css_classes(["dim-label"])
            .build();
        let open = gtk::Button::builder()
            .label("Open Release Page")
            .css_classes(["suggested-action", "pill"])
            .margin_top(6)
            .halign(gtk::Align::Center)
            .build();
        content.append(&title);
        content.append(&text);
        content.append(&open);
        let popover = gtk::Popover::builder().child(&content).build();
        let this = Rc::downgrade(self);
        let url = update.page_url.clone();
        let weak_popover = popover.downgrade();
        open.connect_clicked(move |_| {
            if let Some(this) = this.upgrade() {
                this.open_release_page(&url);
            }
            if let Some(popover) = weak_popover.upgrade() {
                popover.popdown();
            }
        });
        popover
    }

    // endregion

    fn refresh_settings_dialog(&self) {
        let dialog = self.settings_dialog.borrow().clone();
        if let Some(dialog) = dialog {
            dialog.refresh(self);
        }
    }

    fn show_settings_dialog(self: &Rc<Self>) {
        let dialog = crate::settings::SettingsDialog::present(self);
        let this = Rc::downgrade(self);
        dialog.dialog.connect_closed(move |_| {
            if let Some(this) = this.upgrade() {
                this.settings_dialog.borrow_mut().take();
            }
        });
        *self.settings_dialog.borrow_mut() = Some(dialog);
    }

    // endregion

    pub fn session(&self) -> std::cell::Ref<'_, Session> {
        self.session.borrow()
    }

    pub fn toast(&self, message: &str) {
        self.toasts.add_toast(adw::Toast::new(message));
    }

    fn report(&self, result: Result<(), StoreError>) {
        if let Err(e) = result {
            self.toast(&e.to_string());
        }
    }
}

/// Light, dark or the system's color scheme (`DesktopSettings::theme`).
fn apply_theme(theme: &str) {
    adw::StyleManager::default().set_color_scheme(match theme {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    });
}

/// A search snippet as Pango markup: matches (between `⟦` and `⟧`) bold and underlined (readable
/// on selected rows as well).
fn marked_snippet(snippet: &str) -> String {
    glib::markup_escape_text(&snippet.replace('\n', " "))
        .replace('⟦', "<span weight=\"bold\" underline=\"single\">")
        .replace('⟧', "</span>")
}

/// The pill saying how often a search result matches ("3 matches").
fn match_count_label(count: u32) -> gtk::Label {
    gtk::Label::builder()
        .label(format!("{count} matches"))
        .tooltip_text(format!("{count} places match the search"))
        .valign(gtk::Align::Center)
        .css_classes(["caption", "numeric", "match-count"])
        .build()
}

/// The list's subtitle while searching: "3 notes · 1 clip".
fn search_subtitle(notes: usize, clips: usize) -> String {
    let plural =
        |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    match (notes, clips) {
        (0, 0) => "No results".into(),
        (n, 0) => plural(n, "note", "notes"),
        (n, c) => format!(
            "{} · {}",
            plural(n, "note", "notes"),
            plural(c, "clip", "clips")
        ),
    }
}

/// The upright size of an image file; a small decode is enough to learn it (and quick for
/// JPEG). `None` for other files.
fn image_size(bytes: &[u8], mime: &str) -> Option<(i32, i32)> {
    mime.starts_with("image/")
        .then(|| decode_pixbuf(bytes, Some(64)).map(|(_, natural)| natural))
        .flatten()
}

/// The cut-out of an image as JPEG (for a JPEG) or PNG, with its size; runs off the main thread.
fn encode_crop(bytes: &[u8], jpeg: bool, corners: &Corners) -> Result<(Vec<u8>, u32, u32), String> {
    let (pixbuf, _) = decode_pixbuf(&bytes, None).ok_or("The image could not be read")?;
    let pixbuf = pixbuf
        .add_alpha(false, 0, 0, 0)
        .map_err(|e| e.to_string())?;
    let (pixels, width, height) = imaging::warp_rgba(
        &pixbuf.read_pixel_bytes(),
        pixbuf.width() as u32,
        pixbuf.height() as u32,
        pixbuf.rowstride() as usize,
        corners,
    )
    .ok_or("These corners don't make a crop")?;
    let encoded = if jpeg {
        let rgb: Vec<u8> = pixels
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|[r, g, b, _]| [*r, *g, *b])
            .collect();
        gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from_owned(rgb),
            gdk_pixbuf::Colorspace::Rgb,
            false,
            8,
            width as i32,
            height as i32,
            width as i32 * 3,
        )
        .save_to_bufferv("jpeg", &[("quality", "90")])
    } else {
        gdk_pixbuf::Pixbuf::from_bytes(
            &glib::Bytes::from_owned(pixels),
            gdk_pixbuf::Colorspace::Rgb,
            true,
            8,
            width as i32,
            height as i32,
            width as i32 * 4,
        )
        .save_to_bufferv("png", &[])
    }
    .map_err(|e| e.to_string())?;
    Ok((encoded, width, height))
}

/// The update icon of a header bar (hidden until an update is known).
pub fn new_update_button() -> gtk::MenuButton {
    let button = gtk::MenuButton::builder()
        .icon_name("software-update-available-symbolic")
        .visible(false)
        .build();
    button.add_css_class("flat");
    button.add_css_class("accent");
    button
}
