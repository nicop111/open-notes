//! The main window: folders | notes | note, following the GNOME triple-pane layout
//! (`AdwOverlaySplitView` around an `AdwNavigationSplitView`, collapsing on narrow windows).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::Session;
use opennotes_app::opennotes_core::{
    AttachmentBlock, Block, BlockStyle, DividerBlock, Mark, NoteDocument, derived,
};
use opennotes_app::opennotes_store::{NoteFilter, NoteSummary, StoreError};

use crate::editor::{Editor, EditorHost};

const SAVE_DELAY_MS: u64 = 400;

type WindowAction = Box<dyn Fn(&Rc<Window>)>;
type FolderAction = Box<dyn Fn(&Rc<Window>, String)>;

#[derive(Clone)]
struct SidebarItem {
    filter: NoteFilter,
    title: String,
}

pub struct Window {
    pub window: adw::ApplicationWindow,
    session: RefCell<Session>,
    toasts: adw::ToastOverlay,
    outer: adw::OverlaySplitView,
    inner: adw::NavigationSplitView,
    sidebar: gtk::ListBox,
    sidebar_items: RefCell<Vec<Option<SidebarItem>>>,
    list: gtk::ListBox,
    list_stack: gtk::Stack,
    list_items: RefCell<Vec<NoteSummary>>,
    list_title: adw::WindowTitle,
    search_bar: gtk::SearchBar,
    search_entry: gtk::SearchEntry,
    editor: Rc<Editor>,
    editor_page: adw::NavigationPage,
    editor_stack: gtk::Stack,
    format_bar: gtk::Box,
    trash_bar: gtk::Box,
    note_menu_button: gtk::MenuButton,
    pin_button: gtk::ToggleButton,
    filter: RefCell<NoteFilter>,
    current: RefCell<Option<String>>,
    save_generation: Cell<u32>,
    dirty: Cell<bool>,
    updating: Cell<bool>,
    thumbnails: RefCell<HashMap<String, Option<gdk::Texture>>>,
}

struct Host(Weak<Window>);

impl EditorHost for Host {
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

        let this = Rc::new_cyclic(|weak: &Weak<Window>| {
            let editor = Editor::new(Rc::new(Host(weak.clone())));
            Self::build(window.clone(), session, editor)
        });
        this.connect();
        this.install_actions(app);
        this.refresh_sidebar();
        this.select_filter(NoteFilter::All);
        this
    }

    fn build(window: adw::ApplicationWindow, session: Session, editor: Rc<Editor>) -> Window {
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
        let primary_menu = gio::Menu::new();
        let backup_section = gio::Menu::new();
        backup_section.append(Some("_Import Backup…"), Some("win.import-backup"));
        backup_section.append(Some("_Export Backup…"), Some("win.export-backup"));
        backup_section.append(Some("Import _Shared Note…"), Some("win.import-note"));
        primary_menu.append_section(None, &backup_section);
        let settings_section = gio::Menu::new();
        settings_section.append(Some("Encryption _Password…"), Some("win.set-password"));
        settings_section.append(Some("_About Open Notes"), Some("app.about"));
        primary_menu.append_section(None, &settings_section);
        let menu_button = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&primary_menu)
            .primary(true)
            .tooltip_text("Main Menu")
            .build();
        sidebar_header.pack_end(&menu_button);
        let sidebar_view = adw::ToolbarView::new();
        sidebar_view.add_css_class("folders-pane");
        sidebar_view.add_top_bar(&sidebar_header);
        sidebar_view.set_content(Some(
            &gtk::ScrolledWindow::builder()
                .child(&sidebar)
                .vexpand(true)
                .build(),
        ));

        // Notes column.
        let list = gtk::ListBox::builder().css_classes(["note-list"]).build();
        let list_title = adw::WindowTitle::new("All Notes", "");
        let list_header = adw::HeaderBar::builder().title_widget(&list_title).build();
        let show_sidebar = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Show Folders")
            .build();
        list_header.pack_start(&show_sidebar);
        let new_note = icon_button("document-new-symbolic", "New Note");
        new_note.set_action_name(Some("win.new-note"));
        list_header.pack_end(&new_note);
        let search_button = gtk::ToggleButton::builder()
            .icon_name("edit-find-symbolic")
            .tooltip_text("Search")
            .build();
        list_header.pack_end(&search_button);
        let search_entry = gtk::SearchEntry::builder()
            .placeholder_text("Search notes")
            .hexpand(true)
            .build();
        let search_bar = gtk::SearchBar::builder()
            .child(
                &adw::Clamp::builder()
                    .child(&search_entry)
                    .maximum_size(400)
                    .build(),
            )
            .build();
        search_bar.connect_entry(&search_entry);
        search_bar
            .bind_property("search-mode-enabled", &search_button, "active")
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
                .child(&list)
                .vexpand(true)
                .build(),
            Some("list"),
        );
        list_stack.add_named(&empty_list, Some("empty"));
        let list_view = adw::ToolbarView::new();
        list_view.add_css_class("notes-pane");
        list_view.add_top_bar(&list_header);
        list_view.add_top_bar(&search_bar);
        list_view.set_content(Some(&list_stack));
        let list_page = adw::NavigationPage::builder()
            .title("Notes")
            .tag("notes")
            .child(&list_view)
            .build();

        // Note column.
        let editor_header = adw::HeaderBar::builder().show_title(false).build();
        let pin_button = gtk::ToggleButton::builder()
            .icon_name("view-pin-symbolic")
            .tooltip_text("Pin Note")
            .build();
        let note_menu_button = gtk::MenuButton::builder()
            .icon_name("view-more-symbolic")
            .tooltip_text("Note Menu")
            .build();
        editor_header.pack_end(&note_menu_button);
        editor_header.pack_end(&pin_button);
        let format_bar = Self::build_format_bar(&editor);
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
                .icon_name("emblem-documents-symbolic")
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
        // Scrolls horizontally when the window is narrower than the bar.
        let format_scroller = gtk::ScrolledWindow::builder()
            .child(&format_bar)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .build();
        format_bar
            .bind_property("visible", &format_scroller, "visible")
            .sync_create()
            .build();
        editor_view.add_bottom_bar(&format_scroller);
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
        let outer = adw::OverlaySplitView::builder()
            .sidebar(&sidebar_view)
            .content(&inner)
            .min_sidebar_width(200.0)
            .max_sidebar_width(280.0)
            .build();
        outer
            .bind_property("collapsed", &show_sidebar, "visible")
            .sync_create()
            .build();
        outer
            .bind_property("show-sidebar", &show_sidebar, "active")
            .bidirectional()
            .sync_create()
            .build();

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
            list_title,
            search_bar,
            search_entry,
            editor,
            editor_page,
            editor_stack,
            format_bar,
            trash_bar,
            note_menu_button,
            pin_button,
            filter: RefCell::new(NoteFilter::All),
            current: RefCell::new(None),
            save_generation: Cell::new(0),
            dirty: Cell::new(false),
            updating: Cell::new(false),
            thumbnails: RefCell::new(HashMap::new()),
        }
    }

    fn build_format_bar(editor: &Rc<Editor>) -> gtk::Box {
        let bar = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::Center)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let styles = [
            ("Title", BlockStyle::Title),
            ("Heading", BlockStyle::Heading),
            ("Subheading", BlockStyle::Subheading),
            ("Body", BlockStyle::Body),
            ("Monospaced", BlockStyle::Monospaced),
            ("Quote", BlockStyle::Quote),
        ];
        let style_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .build();
        let style_popover = gtk::Popover::builder().child(&style_box).build();
        for (label, style) in styles {
            let button = gtk::Button::builder()
                .label(label)
                .css_classes(["flat"])
                .build();
            if let Some(l) = button.child().and_downcast::<gtk::Label>() {
                l.set_xalign(0.0)
            }
            let editor = editor.clone();
            let popover = style_popover.clone();
            button.connect_clicked(move |_| {
                popover.popdown();
                editor.set_style(style);
                editor.grab_focus();
            });
            style_box.append(&button);
        }
        let style_button = gtk::MenuButton::builder()
            .label("Aa")
            .tooltip_text("Paragraph Style")
            .popover(&style_popover)
            .css_classes(["flat"])
            .build();
        bar.append(&style_button);
        bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        for (icon, tooltip, mark) in [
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
        ] {
            let button = icon_button(icon, tooltip);
            button.add_css_class("flat");
            let editor = editor.clone();
            button.connect_clicked(move |_| {
                editor.toggle_mark(mark);
                editor.grab_focus();
            });
            bar.append(&button);
        }
        bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        for (icon, tooltip, style) in [
            (
                "checkbox-checked-symbolic",
                "Checklist",
                BlockStyle::Checklist,
            ),
            (
                "view-list-bullet-symbolic",
                "Bulleted List",
                BlockStyle::Bullet,
            ),
            (
                "view-list-ordered-symbolic",
                "Numbered List",
                BlockStyle::Numbered,
            ),
        ] {
            let button = icon_button(icon, tooltip);
            button.add_css_class("flat");
            let editor = editor.clone();
            button.connect_clicked(move |_| {
                editor.toggle_list(style);
                editor.grab_focus();
            });
            bar.append(&button);
        }
        for (icon, tooltip, delta) in [
            ("format-indent-less-symbolic", "Outdent", -1),
            ("format-indent-more-symbolic", "Indent", 1),
        ] {
            let button = icon_button(icon, tooltip);
            button.add_css_class("flat");
            let editor = editor.clone();
            button.connect_clicked(move |_| {
                editor.indent(delta);
                editor.grab_focus();
            });
            bar.append(&button);
        }
        bar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
        for (icon, tooltip, action) in [
            ("insert-link-symbolic", "Link (Ctrl+K)", "win.link"),
            ("insert-image-symbolic", "Insert Image", "win.insert-image"),
        ] {
            let button = icon_button(icon, tooltip);
            button.add_css_class("flat");
            button.set_action_name(Some(action));
            bar.append(&button);
        }
        bar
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
                this.select_filter(item.filter);
                if this.outer.is_collapsed() {
                    this.outer.set_show_sidebar(false);
                }
            }
        });

        let this = Rc::downgrade(self);
        self.list.connect_row_activated(move |_, row| {
            let Some(this) = this.upgrade() else {
                return;
            };
            let id = this
                .list_items
                .borrow()
                .get(row.index() as usize)
                .map(|n| n.id.clone());
            if let Some(id) = id {
                this.open_note(&id);
                this.inner.set_show_content(true);
            }
        });
        let this = Rc::downgrade(self);
        self.list.set_header_func(move |row, before| {
            let Some(this) = this.upgrade() else { return };
            let items = this.list_items.borrow();
            let group = |i: i32| -> Option<String> {
                let note = items.get(i as usize)?;
                if note.snippet.is_some() {
                    return None;
                }
                Some(if note.pinned && note.trashed_at.is_none() {
                    "Pinned".into()
                } else {
                    date_group(note.updated_at)
                })
            };
            let current = group(row.index());
            let previous = before.and_then(|b| group(b.index()));
            if let Some(current) = current.filter(|c| Some(c) != previous.as_ref()) {
                let label = gtk::Label::builder()
                    .label(current)
                    .xalign(0.0)
                    .css_classes(["heading", "dim-label"])
                    .margin_start(12)
                    .margin_top(12)
                    .margin_bottom(4)
                    .build();
                row.set_header(Some(&label));
            } else {
                row.set_header(None::<&gtk::Widget>);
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
            .connect_search_mode_enabled_notify(move |bar| {
                let Some(this) = this.upgrade() else { return };
                if !bar.is_search_mode() {
                    this.search_entry.set_text("");
                    this.refresh_list();
                }
            });

        let this = Rc::downgrade(self);
        self.editor.connect_changed(move || {
            if let Some(this) = this.upgrade() {
                this.schedule_save();
            }
        });

        let this = Rc::downgrade(self);
        self.pin_button.connect_toggled(move |button| {
            let Some(this) = this.upgrade() else { return };
            if this.updating.get() {
                return;
            }
            let Some(id) = this.current.borrow().clone() else {
                return;
            };
            let result = this
                .session
                .borrow_mut()
                .store
                .set_pinned(&id, button.is_active());
            this.report(result);
            this.refresh_list();
        });

        let this = Rc::downgrade(self);
        self.window.connect_close_request(move |_| {
            if let Some(this) = this.upgrade() {
                this.leave_current_note();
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
            Box::new(|w| w.search_bar.set_search_mode(true)),
        );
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
        add(
            "set-password",
            &[],
            Box::new(crate::dialogs::password_settings),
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
        add("insert-image", &[], Box::new(|w| w.insert_image()));
        add(
            "insert-divider",
            &[],
            Box::new(|w| {
                w.editor
                    .insert_block(Block::Divider(DividerBlock { id: String::new() }))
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
        with_folder(
            "delete-folder",
            Box::new(|w, id| w.delete_folder_dialog(id)),
        );
        with_folder(
            "new-subfolder",
            Box::new(|w, id| w.new_folder_dialog(Some(id))),
        );
        with_folder(
            "move-note",
            Box::new(|w, id| w.move_current(if id.is_empty() { None } else { Some(id) })),
        );
    }

    // endregion

    // region Sidebar

    fn refresh_sidebar(self: &Rc<Self>) {
        let (counts, folders, smart, tags) = {
            let session = self.session.borrow();
            let store = &session.store;
            (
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
                       folder_id: Option<&str>| {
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
            let row = gtk::ListBoxRow::builder().child(&row_box).build();
            if let Some(id) = folder_id {
                self.attach_folder_menu(&row, id);
            }
            if matches!(filter, NoteFilter::Folder(_) | NoteFilter::Trash) {
                self.attach_drop_target(&row, &filter);
            }
            self.sidebar.append(&row);
            items.push(Some(SidebarItem {
                filter,
                title: title.to_owned(),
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
            Some("folders-symbolic"),
            "All Notes",
            Some(counts.all),
            0,
            NoteFilter::All,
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
        for (depth, f) in &ordered {
            add_row(
                &mut items,
                Some("folder-symbolic"),
                &f.folder.name,
                Some(f.note_count),
                *depth,
                NoteFilter::Folder(Some(f.folder.id.clone())),
                Some(&f.folder.id),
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
        );

        let selected = self.filter.borrow().clone();
        if let Some(index) = items
            .iter()
            .position(|i| i.as_ref().is_some_and(|i| i.filter == selected))
        {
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

    /// Notes can be dragged from the list onto folders, "Notes" and "Recently Deleted".
    fn attach_drop_target(self: &Rc<Self>, row: &gtk::ListBoxRow, filter: &NoteFilter) {
        let target = gtk::DropTarget::new(String::static_type(), gdk::DragAction::MOVE);
        let this = Rc::downgrade(self);
        let filter = filter.clone();
        target.connect_drop(move |_, value, _, _| {
            let (Some(this), Ok(id)) = (this.upgrade(), value.get::<String>()) else {
                return false;
            };
            this.drop_note(&id, &filter);
            true
        });
        row.add_controller(target);
    }

    fn attach_drag_source(self: &Rc<Self>, row: &gtk::ListBoxRow, note_id: &str) {
        let source = gtk::DragSource::builder()
            .actions(gdk::DragAction::MOVE)
            .build();
        let id = note_id.to_owned();
        source
            .connect_prepare(move |_, _, _| Some(gdk::ContentProvider::for_value(&id.to_value())));
        let row_ref = row.downgrade();
        source.connect_drag_begin(move |source, _| {
            if let Some(row) = row_ref.upgrade() {
                source.set_icon(Some(&gtk::WidgetPaintable::new(Some(&row))), 0, 0);
            }
        });
        row.add_controller(source);
    }

    fn drop_note(self: &Rc<Self>, note_id: &str, target: &NoteFilter) {
        let is_current = self.current.borrow().as_deref() == Some(note_id);
        if is_current {
            self.save_now();
        }
        let result = {
            let mut session = self.session.borrow_mut();
            match target {
                NoteFilter::Folder(folder) => session.store.move_note(note_id, folder.as_deref()),
                NoteFilter::Trash => session.store.trash_note(note_id),
                _ => return,
            }
        };
        if let Err(e) = result {
            return self.toast(&e.to_string());
        }
        let name = match target {
            NoteFilter::Trash => "Recently Deleted".to_owned(),
            NoteFilter::Folder(folder) => self.folder_label(folder.as_deref()),
            _ => String::new(),
        };
        self.toast(&format!("Moved to {name}"));
        if is_current && *target == NoteFilter::Trash {
            self.after_note_removed();
        } else {
            self.refresh_list();
            self.refresh_sidebar();
        }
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
            .find(|i| i.filter == filter)
            .map(|i| i.title.clone())
            .unwrap_or_else(|| "All Notes".into());
        self.list_title.set_title(&title);
        *self.filter.borrow_mut() = filter;
        self.refresh_list();
        self.show_note(None);
    }

    fn refresh_list(self: &Rc<Self>) {
        if !self.search_entry.text().is_empty() {
            self.show_search(&self.search_entry.text());
            return;
        }
        let filter = self.filter.borrow().clone();
        let notes = self.session.borrow().store.notes(&filter);
        match notes {
            Ok(notes) => self.fill_list(notes),
            Err(e) => self.toast(&e.to_string()),
        }
        let count = self.list_items.borrow().len();
        self.list_title.set_subtitle(&if count == 1 {
            "1 note".to_owned()
        } else {
            format!("{count} notes")
        });
    }

    fn show_search(self: &Rc<Self>, query: &str) {
        let results = self.session.borrow().store.search(query);
        match results {
            Ok(results) => self.fill_list(results),
            Err(e) => self.toast(&e.to_string()),
        }
        self.list_title.set_subtitle("Search");
    }

    fn folder_label(&self, folder_id: Option<&str>) -> String {
        let Some(id) = folder_id else {
            return "Notes".into();
        };
        let session = self.session.borrow();
        let folders: Vec<_> = session.store.folders().unwrap_or_default();
        let parents: Vec<(String, Option<String>)> = folders
            .iter()
            .map(|f| (f.folder.id.clone(), f.folder.parent_id.clone()))
            .collect();
        opennotes_app::opennotes_core::folders::folder_path(id, &parents, None)
            .iter()
            .filter_map(|p| {
                folders
                    .iter()
                    .find(|f| &f.folder.id == p)
                    .map(|f| f.folder.name.clone())
            })
            .collect::<Vec<_>>()
            .join(" / ")
    }

    fn thumbnail(&self, attachment_id: &str) -> Option<gdk::Texture> {
        if let Some(t) = self.thumbnails.borrow().get(attachment_id) {
            return t.clone();
        }
        let texture = {
            let session = self.session.borrow();
            session
                .store
                .attachment(attachment_id)
                .ok()
                .filter(|a| a.mime_type.starts_with("image/"))
                .and_then(|_| session.store.attachment_bytes(attachment_id).ok().flatten())
                .and_then(|bytes| gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)).ok())
        };
        self.thumbnails
            .borrow_mut()
            .insert(attachment_id.to_owned(), texture.clone());
        texture
    }

    fn fill_list(self: &Rc<Self>, notes: Vec<NoteSummary>) {
        self.updating.set(true);
        self.list.remove_all();
        let show_folder = !matches!(&*self.filter.borrow(), NoteFilter::Folder(None));
        for note in &notes {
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
                Some(snippet) => {
                    let escaped = glib::markup_escape_text(snippet)
                        .replace('⟦', "<b>")
                        .replace('⟧', "</b>");
                    gtk::Label::builder()
                        .label(escaped)
                        .use_markup(true)
                        .build()
                }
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
            text.append(&detail);
            if show_folder {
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
                        .label(self.folder_label(note.folder_id.as_deref()))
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
            if let Some(texture) = note
                .first_attachment_id
                .as_deref()
                .and_then(|id| self.thumbnail(id))
            {
                let image = gtk::Image::builder()
                    .paintable(&texture)
                    .pixel_size(44)
                    .valign(gtk::Align::Center)
                    .build();
                image.add_css_class("note-thumbnail");
                row_box.append(&image);
            }
            let row = gtk::ListBoxRow::builder().child(&row_box).build();
            self.attach_drag_source(&row, &note.id);
            self.list.append(&row);
        }
        *self.list_items.borrow_mut() = notes;
        self.list_stack
            .set_visible_child_name(if self.list_items.borrow().is_empty() {
                "empty"
            } else {
                "list"
            });
        self.list.invalidate_headers();
        let current = self.current.borrow().clone();
        if let Some(index) =
            current.and_then(|id| self.list_items.borrow().iter().position(|n| n.id == id))
        {
            self.list
                .select_row(self.list.row_at_index(index as i32).as_ref());
        }
        self.updating.set(false);
    }

    // endregion

    // region Current note

    fn open_note(self: &Rc<Self>, id: &str) {
        if self.current.borrow().as_deref() == Some(id) {
            return;
        }
        self.leave_current_note();
        self.show_note(Some(id.to_owned()));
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
        *self.current.borrow_mut() = id.clone();
        let Some(id) = id else {
            self.editor_stack.set_visible_child_name("empty");
            self.format_bar.set_visible(false);
            self.trash_bar.set_visible(false);
            self.pin_button.set_visible(false);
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
        self.pin_button.set_active(summary.pinned);
        self.updating.set(false);
        self.pin_button.set_visible(!in_trash);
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
        let move_menu = gio::Menu::new();
        let notes = gio::MenuItem::new(Some("Notes"), None);
        notes.set_action_and_target_value(Some("win.move-note"), Some(&"".to_variant()));
        move_menu.append_item(&notes);
        let folders = self.session.borrow().store.folders().unwrap_or_default();
        for f in folders {
            let item = gio::MenuItem::new(Some(&self.folder_label(Some(&f.folder.id))), None);
            item.set_action_and_target_value(
                Some("win.move-note"),
                Some(&f.folder.id.to_variant()),
            );
            move_menu.append_item(&item);
        }
        menu.append_submenu(Some("_Move To"), &move_menu);
        menu.append(Some("D_uplicate"), Some("win.duplicate-note"));
        let insert = gio::Menu::new();
        insert.append(Some("Insert _Divider"), Some("win.insert-divider"));
        menu.append_section(None, &insert);
        let share = gio::Menu::new();
        share.append(Some("Share as Open Notes _File…"), Some("win.export-note"));
        share.append(Some("Export as _Markdown…"), Some("win.export-markdown"));
        menu.append_section(None, &share);
        let delete = gio::Menu::new();
        delete.append(Some("_Delete Note"), Some("win.delete-note"));
        menu.append_section(None, &delete);
        menu
    }

    fn schedule_save(self: &Rc<Self>) {
        self.dirty.set(true);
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
        let document = self.editor.document();
        let result = self
            .session
            .borrow_mut()
            .store
            .save_document(&id, &document);
        if let Err(e) = result {
            self.toast(&e.to_string());
            return;
        }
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
        let result = self
            .session
            .borrow_mut()
            .store
            .create_note(folder.as_deref(), &NoteDocument::empty_note());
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
            let Ok(bytes) = std::fs::read(&path) else {
                return this.toast("Could not read the image");
            };
            let texture = gdk::Texture::from_bytes(&glib::Bytes::from(&bytes)).ok();
            let mime = gio::content_type_guess(Some(&path), Some(bytes.as_slice())).0;
            let mime = gio::content_type_get_mime_type(&mime)
                .map(|m| m.to_string())
                .unwrap_or_else(|| "image/png".into());
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let Some(note) = this.current.borrow().clone() else {
                return;
            };
            let result = this.session.borrow_mut().store.add_attachment(
                &note,
                &bytes,
                &mime,
                &name,
                texture.as_ref().map(|t| t.width()),
                texture.as_ref().map(|t| t.height()),
            );
            match result {
                Ok(attachment) => this.editor.insert_block(Block::Attachment(AttachmentBlock {
                    id: String::new(),
                    attachment_id: attachment.id,
                    caption: String::new(),
                })),
                Err(e) => this.toast(&e.to_string()),
            }
        });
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
                Ok(_) => w.refresh_sidebar(),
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
            let result = w.session.borrow().export_shared_note(&id, &path);
            match result {
                Ok(()) => w.toast("Note exported"),
                Err(e) => w.toast(&e.to_string()),
            }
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
            let result = w
                .session
                .borrow_mut()
                .import_shared_note(&path, folder.as_deref());
            match result {
                Ok(id) => {
                    w.refresh_sidebar();
                    w.open_note_anywhere(&id);
                    w.toast("Note imported");
                }
                Err(e) => w.toast(&format!("Import failed: {e}")),
            }
        });
    }

    fn export_backup_dialog(self: &Rc<Self>) {
        self.save_now();
        let has_password = self.session.borrow().has_password();
        let dialog = adw::AlertDialog::new(
            Some("Export All Notes"),
            Some(if has_password {
                "An encrypted backup can only be opened with your encryption password. A plain backup can be read by anyone who has the file."
            } else {
                "Set an encryption password first to create an encrypted backup. A plain backup can be read by anyone who has the file."
            }),
        );
        dialog.add_responses(&[
            ("cancel", "_Cancel"),
            ("plain", "_Not Encrypted"),
            ("encrypted", "_Encrypted"),
        ]);
        dialog.set_response_enabled("encrypted", has_password);
        dialog.set_response_appearance("encrypted", adw::ResponseAppearance::Suggested);
        dialog.set_default_response(Some(if has_password { "encrypted" } else { "cancel" }));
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
            this.save_file("Export Backup", &name, move |w, path| {
                let result = w.session.borrow().export_backup(&path, encrypted);
                match result {
                    Ok(n) => w.toast(&format!(
                        "Exported {n} notes{}",
                        if encrypted { " (encrypted)" } else { "" }
                    )),
                    Err(e) => w.toast(&e.to_string()),
                }
            });
        });
        dialog.present(Some(&self.window));
    }

    fn import_backup(self: &Rc<Self>) {
        self.open_file(
            "Import Backup",
            |w, path| match Session::is_encrypted_backup(&path) {
                Ok(true) => crate::dialogs::ask_password(
                    w,
                    "Encrypted Backup",
                    "Enter the encryption password of the backup.",
                    {
                        let path = path.clone();
                        move |w, password| w.run_import(&path, Some(password))
                    },
                ),
                Ok(false) => {
                    w.run_import(&path, None);
                }
                Err(e) => w.toast(&e.to_string()),
            },
        );
    }

    /// Returns false if the password was wrong (the dialog stays open).
    fn run_import(self: &Rc<Self>, path: &std::path::Path, password: Option<&str>) -> bool {
        self.leave_current_note();
        let result = self.session.borrow_mut().import_backup(path, password);
        match result {
            Ok(r) => {
                self.thumbnails.borrow_mut().clear();
                self.refresh_sidebar();
                self.refresh_list();
                self.toast(&format!(
                    "Imported {} new and {} updated notes",
                    r.notes_added, r.notes_updated
                ));
                true
            }
            Err(opennotes_app::AppError::WrongPassword) => false,
            Err(e) => {
                self.toast(&format!("Import failed: {e}"));
                true
            }
        }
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
    pub fn test_open_note(&self, title: &str) {
        let index = self
            .list_items
            .borrow()
            .iter()
            .position(|n| n.title == title);
        if let Some(row) = index.and_then(|i| self.list.row_at_index(i as i32)) {
            self.list.select_row(Some(&row));
            row.activate();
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
            self.drop_note(&id, &filter);
        }
    }

    #[doc(hidden)]
    pub fn test_search(&self, query: &str) {
        self.search_bar.set_search_mode(true);
        self.search_entry.set_text(query);
    }

    #[doc(hidden)]
    pub fn test_new_note(self: &Rc<Self>) {
        self.new_note();
    }

    #[doc(hidden)]
    pub fn test_current_note(&self) -> Option<String> {
        self.current.borrow().clone()
    }

    #[doc(hidden)]
    pub fn editor(&self) -> &Rc<Editor> {
        &self.editor
    }

    /// Renders the window into a PNG file.
    #[doc(hidden)]
    pub fn test_snapshot(&self, path: &std::path::Path) {
        let widget = self.window.upcast_ref::<gtk::Widget>();
        let paintable = gtk::WidgetPaintable::new(Some(widget));
        let (w, h) = (widget.width() as f64, widget.height() as f64);
        let snapshot = gtk::Snapshot::new();
        paintable.snapshot(&snapshot, w, h);
        let Some(node) = snapshot.to_node() else {
            return;
        };
        let Some(renderer) = widget.native().and_then(|n| n.renderer()) else {
            return;
        };
        let texture = renderer.render_texture(
            &node,
            Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
        );
        let _ = texture.save_to_png(path);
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
