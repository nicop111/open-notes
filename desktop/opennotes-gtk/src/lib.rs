//! Open Notes for the GNOME desktop (GTK 4 + libadwaita).

pub mod clipboard;
pub mod crop;
pub mod dialogs;
pub mod drawing;
pub mod editor;
pub mod file_preview;
pub mod formula;
pub mod images;
pub mod note_list;
pub mod note_view;
pub mod settings;
pub mod slash_menu;
pub mod sync_dialog;
pub mod viewer;
pub mod window;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::{AppPaths, Startup, SystemKeyStore};

pub const APP_ID: &str = "com.example.OpenNotes";

/// The color themes of the shared palette (design/palette.json): the chosen theme, its colors
/// needed outside CSS, and listeners for changes of the theme or the light/dark scheme.
pub mod palette {
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    include!(concat!(env!("OUT_DIR"), "/palette.rs"));

    type Listener = (u64, Rc<dyn Fn()>);

    thread_local! {
        static CURRENT: Cell<&'static Theme> = Cell::new(theme(DEFAULT_THEME));
        static LISTENERS: RefCell<Vec<Listener>> = const { RefCell::new(Vec::new()) };
        static NEXT_ID: Cell<u64> = const { Cell::new(0) };
    }

    /// The theme with this id; unknown ids (and "") get the default theme.
    pub fn theme(id: &str) -> &'static Theme {
        THEMES
            .iter()
            .find(|t| t.id == id)
            .or_else(|| THEMES.iter().find(|t| t.id == DEFAULT_THEME))
            .expect("default theme")
    }

    pub fn current() -> &'static Theme {
        CURRENT.with(Cell::get)
    }

    /// Switches to the theme `id` (`DesktopSettings::color_theme`) and tells the listeners.
    pub fn set_current(id: &str) {
        let theme = theme(id);
        if theme.id != current().id {
            CURRENT.with(|c| c.set(theme));
            changed();
        }
    }

    /// Calls `f` whenever the colors change: another theme or the light/dark switch.
    pub fn connect_changed(f: impl Fn() + 'static) -> u64 {
        let id = NEXT_ID.with(|n| n.replace(n.get() + 1));
        LISTENERS.with(|l| l.borrow_mut().push((id, Rc::new(f))));
        id
    }

    pub fn disconnect(id: u64) {
        LISTENERS.with(|l| l.borrow_mut().retain(|(i, _)| *i != id));
    }

    /// Runs the listeners (from [`set_current`] and libadwaita's dark notification).
    pub fn changed() {
        let listeners: Vec<Rc<dyn Fn()>> =
            LISTENERS.with(|l| l.borrow().iter().map(|(_, f)| f.clone()).collect());
        for f in listeners {
            f();
        }
    }

    pub fn scheme(dark: bool) -> &'static Scheme {
        let theme = current();
        if dark { &theme.dark } else { &theme.light }
    }

    pub fn primary(dark: bool) -> &'static str {
        scheme(dark).primary
    }

    pub fn on_surface(dark: bool) -> &'static str {
        scheme(dark).on_surface
    }

    pub fn tertiary(dark: bool) -> &'static str {
        scheme(dark).tertiary
    }

    pub fn surface_container_highest(dark: bool) -> &'static str {
        scheme(dark).surface_container_highest
    }

    pub fn surface_container_lowest(dark: bool) -> &'static str {
        scheme(dark).surface_container_lowest
    }

    pub fn on_primary(dark: bool) -> &'static str {
        scheme(dark).on_primary
    }

    pub fn primary_container(dark: bool) -> &'static str {
        scheme(dark).primary_container
    }
}

/// Maps the shared palette onto libadwaita's colors; the three columns get their own
/// backgrounds (folders, notes, note) so they separate clearly.
const THEME_CSS: &str = "
:root {
  --accent-bg-color: var(--palette-selection);
  --accent-fg-color: var(--palette-on-selection);
  --accent-color: var(--palette-primary);
  --window-bg-color: var(--palette-note-background);
  --window-fg-color: var(--palette-on-surface);
  --view-bg-color: var(--palette-note-background);
  --view-fg-color: var(--palette-on-surface);
  --headerbar-bg-color: var(--palette-note-background);
  --headerbar-fg-color: var(--palette-on-surface);
  --sidebar-bg-color: var(--palette-folders-background);
  --sidebar-fg-color: var(--palette-on-surface);
  --sidebar-backdrop-color: var(--palette-folders-background);
  --secondary-sidebar-bg-color: var(--palette-notes-background);
  --secondary-sidebar-fg-color: var(--palette-on-surface);
  --secondary-sidebar-backdrop-color: var(--palette-notes-background);
  --card-bg-color: var(--palette-card);
  --card-fg-color: var(--palette-on-surface);
  --popover-bg-color: var(--palette-popover);
  --popover-fg-color: var(--palette-on-surface);
  --dialog-bg-color: var(--palette-popover);
  --dialog-fg-color: var(--palette-on-surface);
  --border-color: var(--palette-border);
  --destructive-bg-color: var(--palette-error);
  --destructive-fg-color: var(--palette-on-error);
}
.folders-pane { background-color: var(--palette-folders-background); }
.notes-pane { background-color: var(--palette-notes-background); }
.note-pane { background-color: var(--palette-note-background); }
.folders-pane headerbar, .notes-pane headerbar, .note-pane headerbar { background: none; box-shadow: none; }
/* Floating panels: the folders color is the window background; the notes list (or the
   clipboard) and the note float on it as rounded panels with gaps between them. */
window.open-notes { background-color: var(--palette-folders-background); }
window.open-notes navigation-split-view > separator,
window.open-notes overlay-split-view > separator { background: none; min-width: 0; min-height: 0; }
.notes-pane, .note-pane {
  margin: 8px 8px 8px 0;
  border-radius: 16px;
  box-shadow: 0 0 0 1px var(--palette-border), 0 2px 10px alpha(black, 0.05);
}
.notes-pane > *, .note-pane > * { border-radius: 16px; }
/* Full-window note and narrow windows: the panel keeps its gaps on every side. */
.note-pane.alone, .notes-pane.alone { margin-left: 8px; }
";

const CSS: &str = "
/* Settings → Color: round swatches, the chosen one ringed. */
button.theme-swatch { min-width: 26px; min-height: 26px; padding: 0; border-radius: 50%; box-shadow: inset 0 0 0 1px alpha(black, 0.1); }
button.theme-swatch:checked { box-shadow: 0 0 0 2px var(--card-bg-color), 0 0 0 4px var(--palette-on-surface); }
.note-editor, .note-marker { font-size: 1.08em; }
textview.note-editor.zoom-125 { font-size: 1.35em; }
textview.note-editor.zoom-150 { font-size: 1.62em; }
textview.note-editor.zoom-175 { font-size: 1.89em; }
/* Text view children sit on the text baseline with their bottom edge; move them down by the
   font's descent so markers line up with the text. */
.note-marker { transform: translateY(5px); }
.note-check { transform: translateY(4px); }
.navigation-sidebar row:drop(active) { background-color: alpha(var(--accent-bg-color), 0.25); box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
/* A folder dragged onto the edge of another goes before / after it: a line, no highlight. */
.navigation-sidebar row.drop-before:drop(active) { background: none; box-shadow: inset 0 2px var(--accent-bg-color); }
.navigation-sidebar row.drop-after:drop(active) { background: none; box-shadow: inset 0 -2px var(--accent-bg-color); }
.note-dates { font-size: 0.85em; }
/* The sync icon turns while a pass runs (like the Android indicator). */
@keyframes sync-turn { from { -gtk-icon-transform: rotate(0turn); } to { -gtk-icon-transform: rotate(-1turn); } }
.sync-turning { animation: sync-turn 1.2s linear infinite; }

/* The active folder and note: a tint of the accent with accent-colored text. */
.folder-sidebar row { border-radius: 10px; }
.folder-sidebar row:selected,
.note-list row:selected { background-color: alpha(var(--palette-primary), 0.15); color: var(--palette-primary); box-shadow: none; }
.folder-sidebar row:selected .dim-label,
.note-list row:selected .dim-label { color: var(--palette-primary); opacity: 0.8; }

/* The notes search floats over the list: a rounded field with a shadow; the list makes room
   for it while it shows (`searching`). */
.floating-search {
  margin: 6px 10px;
  border-radius: 999px;
  background-color: var(--card-bg-color);
  box-shadow: 0 1px 3px alpha(black, 0.12), 0 4px 14px alpha(black, 0.14), 0 0 0 1px alpha(currentColor, 0.07);
}
.floating-search entry { background: none; box-shadow: none; border-radius: 999px; min-height: 38px; padding: 0 12px; }
.floating-search entry:focus-within { box-shadow: inset 0 0 0 2px alpha(var(--accent-color), 0.6); }
.note-list.searching { padding-top: 56px; }
/* How often a search result matches in its note. */
.match-count { border-radius: 999px; padding: 0 7px; background-color: alpha(var(--accent-color), 0.16); color: var(--accent-color); font-weight: bold; }
.note-list row:selected .match-count { background-color: alpha(currentColor, 0.14); }
/* Notes as flat rows; hover and selection tint them. */
.note-list { background: none; padding: 4px 0 12px; }
.note-list row {
  margin: 1px 8px;
  padding: 2px 4px;
  border-radius: 10px;
  background-color: transparent;
  box-shadow: none;
}
.note-list row:hover { background-color: alpha(var(--palette-primary), 0.06); }
.note-list row:selected:hover { background-color: alpha(var(--palette-primary), 0.18); }
.note-list header label { margin-left: 18px; }
/* Clipboard snippets: cards like the notes; a click copies. */
.clip-board flowboxchild { padding: 0; border-radius: 12px; }
.pairing-code { font-family: monospace; font-size: 30px; font-weight: 700; letter-spacing: 3px; }
.clip-card {
  padding: 12px 14px 8px;
  border-radius: 12px;
  min-height: 72px;
  background-color: var(--card-bg-color);
  box-shadow: 0 0 0 1px var(--border-color), 0 1px 3px 1px rgb(0 0 0 / 0.07);
}
.clip-board flowboxchild:hover .clip-card { background-color: var(--palette-card-hover); }
.clip-board flowboxchild:focus-visible .clip-card { box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
.note-list row:drop(active) { box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
/* Tables: cells separated by 1 px lines (the grid background showing through the gaps). */
.note-table { margin: 6px 0; }
.table-grid { background-color: var(--palette-border); border: 1px solid var(--palette-border); border-radius: 8px; }
.table-grid entry.table-cell { background-color: var(--view-bg-color); border-radius: 0; box-shadow: none; outline: none; min-height: 34px; padding: 0 10px; }
.table-grid entry.table-cell:focus-within { box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
.table-grid entry.table-header { background-color: var(--palette-notes-background); font-weight: bold; }
.table-tools { margin-top: 4px; }
.image-viewer { background-color: rgb(0 0 0 / 0.92); }
.viewer-position { padding: 4px 12px; border-radius: 999px; }
.format-chip { border-radius: 999px; padding: 2px 14px; }
.drawing-paper { box-shadow: 0 1px 4px rgb(0 0 0 / 0.25); margin: 12px; }
.note-editor text { background: transparent; }
.note-image { border-radius: 8px; }
.note-thumbnail { border-radius: 6px; }
";

thread_local! {
    static WINDOW: RefCell<Option<Rc<window::Window>>> = const { RefCell::new(None) };
}

/// Runs the application.
/// Writes `log` records of Open Notes to stderr (the journal when started from GNOME):
/// warnings, plus info with `OPENNOTES_LOG=info`. Sync problems show up here.
struct StderrLogger(log::LevelFilter);

impl log::Log for StderrLogger {
    fn enabled(&self, metadata: &log::Metadata) -> bool {
        metadata.level() <= self.0 && metadata.target().starts_with("opennotes")
    }
    fn log(&self, record: &log::Record) {
        if self.enabled(record.metadata()) {
            eprintln!("open-notes {}: {}", record.level(), record.args());
        }
    }
    fn flush(&self) {}
}

fn init_logging() {
    let level = match std::env::var("OPENNOTES_LOG").as_deref() {
        Ok("debug") => log::LevelFilter::Debug,
        Ok("info") => log::LevelFilter::Info,
        _ => log::LevelFilter::Warn,
    };
    if log::set_logger(Box::leak(Box::new(StderrLogger(level)))).is_ok() {
        log::set_max_level(level);
    }
}

pub fn run() -> glib::ExitCode {
    init_logging();
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::empty())
        .build();
    app.connect_startup(|app| {
        install_resources();
        app.connect_window_added(|_, window| add_pointer_cursors(window));
        let about = gio::SimpleAction::new("about", None);
        about.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| show_about(&app)
        ));
        app.add_action(&about);
        let quit = gio::SimpleAction::new("quit", None);
        quit.connect_activate(glib::clone!(
            #[weak]
            app,
            move |_, _| app.quit()
        ));
        app.add_action(&quit);
        app.set_accels_for_action("app.quit", &["<Ctrl>q"]);
        app.set_accels_for_action("window.close", &["<Ctrl>w"]);
    });
    app.connect_activate(activate);
    app.run()
}

/// Renders a widget (e.g. a window) into a PNG file; used by the visual tour.
#[doc(hidden)]
pub fn snapshot(widget: &gtk::Widget, path: &std::path::Path) {
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let (w, h) = (widget.width() as f64, widget.height() as f64);
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(&snapshot, w, h);
    let (Some(node), Some(renderer)) = (
        snapshot.to_node(),
        widget.native().and_then(|n| n.renderer()),
    ) else {
        return;
    };
    let texture = renderer.render_texture(
        &node,
        Some(&gtk::graphene::Rect::new(0.0, 0.0, w as f32, h as f32)),
    );
    let _ = texture.save_to_png(path);
}

/// Shows the hand cursor over everything clickable in `window` (buttons, checkboxes – also the
/// ones in notes –, switches, drop-downs). GTK has no CSS for cursors, so the widget under the
/// pointer gets its cursor on first hover; this also covers widgets created later, in dialogs
/// and popovers.
pub fn add_pointer_cursors(window: &impl IsA<gtk::Widget>) {
    let motion = gtk::EventControllerMotion::builder()
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let mark = |controller: &gtk::EventControllerMotion| {
        let Some(event) = controller.current_event() else {
            return;
        };
        let (Some(surface), Some((x, y))) = (event.surface(), event.position()) else {
            return;
        };
        // The window or one of its popovers: pick in the surface the pointer is on.
        let Some(native) = gtk::Native::for_surface(&surface) else {
            return;
        };
        let (dx, dy) = native.surface_transform();
        let mut widget = native.pick(x - dx, y - dy, gtk::PickFlags::DEFAULT);
        for _ in 0..4 {
            let Some(w) = widget else { return };
            if w.is::<gtk::Button>()
                || w.is::<gtk::CheckButton>()
                || w.is::<gtk::Switch>()
                || w.is::<gtk::DropDown>()
            {
                if w.cursor().is_none() && w.is_sensitive() {
                    w.set_cursor_from_name(Some("pointer"));
                }
                return;
            }
            widget = w.parent();
        }
    };
    motion.connect_enter(move |c, _, _| mark(c));
    motion.connect_motion(move |c, _, _| mark(c));
    window.add_controller(motion);
}

/// Loads the app's style sheet and icons (compiled into the binary as a GResource).
pub fn install_resources() {
    gio::resources_register_include!("opennotes.gresource").expect("bundled resources");
    let provider = gtk::CssProvider::new();
    provider.load_from_string(&format!("{THEME_CSS}{CSS}"));
    // The current theme's palette as CSS custom properties (`--palette-<role>`), generated by
    // build.rs: its light or dark block, reloaded when either changes.
    let palette = gtk::CssProvider::new();
    let style = adw::StyleManager::default();
    let load_palette = {
        let palette = palette.clone();
        move || palette.load_from_string(palette::scheme(style.is_dark()).css)
    };
    load_palette();
    palette::connect_changed(load_palette);
    adw::StyleManager::default().connect_dark_notify(|_| palette::changed());
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &palette,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::IconTheme::for_display(&display).add_resource_path("/com/example/OpenNotes/icons");
        use_icon_theme(&display);
        load_design_overrides(&display);
    }
    // Installed by the .deb (desktop/packaging); X11 window managers show it on the window.
    gtk::Window::set_default_icon_name(APP_ID);
}

fn activate(app: &adw::Application) {
    if let Some(window) = WINDOW.with(|w| w.borrow().clone()) {
        window.window.present();
        return;
    }
    let paths = match AppPaths::system() {
        Ok(p) => p,
        Err(e) => return fatal(app, "Cannot Start Open Notes", &e.to_string()),
    };
    match opennotes_app::start(&paths, &SystemKeyStore::new()) {
        Ok(Startup::Ready(session)) => open_main(app, session),
        Ok(Startup::KeyLost) => key_lost(app, paths),
        Err(e) => fatal(app, "Cannot Open Your Notes", &e.to_string()),
    }
}

fn open_main(app: &adw::Application, mut session: opennotes_app::Session) {
    // Plain copies of attachments opened in other apps are temporary.
    let _ = std::fs::remove_dir_all(session.paths().cache_dir.join("open"));
    let _ = session.store.purge_expired_trash();
    let window = window::Window::new(app, session);
    window.window.present();
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
}

/// The keyring has no key for the data (e.g. a home directory copied from another computer): it
/// can't be opened here. Starting over deletes it; sync or a backup bring the notes back.
fn key_lost(app: &adw::Application, paths: AppPaths) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Open Notes")
        .default_width(520)
        .default_height(560)
        .build();
    let button = gtk::Button::builder()
        .label("_Start Over")
        .use_underline(true)
        .css_classes(["destructive-action", "pill"])
        .halign(gtk::Align::Center)
        .build();
    let page = adw::StatusPage::builder()
        .icon_name("dialog-password-symbolic")
        .title("Notes Can’t Be Opened Here")
        .description(
            "The notes stored here are encrypted with a key that is not in this computer’s keyring \
             (for example after copying them from another computer).\n\nStart over, then get your notes \
             back by adding this computer to your sync account or by importing a backup.",
        )
        .child(&button)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    window.set_content(Some(&view));
    let (app2, window2) = (app.clone(), window.clone());
    button.connect_clicked(move |button| {
        let confirm = adw::AlertDialog::new(
            Some("Start Over?"),
            Some("The unreadable data on this computer is deleted. Notes on your other devices, the sync server and in backups are not affected."),
        );
        confirm.add_responses(&[("cancel", "_Cancel"), ("start", "_Start Over")]);
        confirm.set_response_appearance("start", adw::ResponseAppearance::Destructive);
        let (app, window, paths) = (app2.clone(), window2.clone(), paths.clone());
        confirm.connect_response(Some("start"), move |_, _| {
            match opennotes_app::start_over(&paths, &SystemKeyStore::new()) {
                Ok(session) => open_main(&app, session),
                Err(e) => fatal(&app, "Cannot Start Over", &e.to_string()),
            }
            window.close();
        });
        confirm.present(Some(button));
    });
    window.present();
}

fn fatal(app: &adw::Application, title: &str, message: &str) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Open Notes")
        .default_width(480)
        .default_height(400)
        .build();
    let page = adw::StatusPage::builder()
        .icon_name("dialog-error-symbolic")
        .title(title)
        .description(glib::markup_escape_text(message))
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    window.set_content(Some(&view));
    window.present();
}

fn show_about(app: &adw::Application) {
    let about = adw::AboutDialog::builder()
        .application_name("Open Notes")
        .application_icon("accessories-text-editor")
        .version(opennotes_version::VERSION)
        .comments("Notes that stay encrypted on your devices.")
        .developer_name("Open Notes contributors")
        .build();
    about.present(app.active_window().as_ref());
}

/// The app's icons are Adwaita's on every desktop (the system theme – e.g. Ubuntu's Yaru – would
/// change them); kept when the desktop's theme changes while the app runs.
/// `$OPENNOTES_ICON_THEME` (design experiments) picks another one.
fn use_icon_theme(display: &gdk::Display) {
    let name = std::env::var("OPENNOTES_ICON_THEME").unwrap_or_else(|_| "Adwaita".into());
    let settings = gtk::Settings::for_display(display);
    settings.set_gtk_icon_theme_name(Some(&name));
    settings.connect_gtk_icon_theme_name_notify(move |settings| {
        if settings.gtk_icon_theme_name().as_deref() != Some(name.as_str()) {
            settings.set_gtk_icon_theme_name(Some(&name));
        }
    });
}

/// Design experiments without changing the app: `$OPENNOTES_EXTRA_CSS` (a path prefix:
/// `<prefix>-light.css` / `<prefix>-dark.css` are loaded above the app's own stylesheet,
/// following the light/dark style) and `$OPENNOTES_ICON_THEME` + `$OPENNOTES_ICON_PATH` (an icon
/// theme in that directory, used instead of the system's for this process).
fn load_design_overrides(display: &gdk::Display) {
    if let Some(prefix) = std::env::var_os("OPENNOTES_EXTRA_CSS") {
        let extra = gtk::CssProvider::new();
        let load = {
            let extra = extra.clone();
            move || {
                let dark = adw::StyleManager::default().is_dark();
                let mut path = prefix.clone();
                path.push(if dark { "-dark.css" } else { "-light.css" });
                extra.load_from_path(&path);
            }
        };
        load();
        palette::connect_changed(load);
        gtk::style_context_add_provider_for_display(
            display,
            &extra,
            gtk::STYLE_PROVIDER_PRIORITY_USER,
        );
    }
    // The theme's directory; `use_icon_theme` selects it by name.
    if let Some(dir) = std::env::var_os("OPENNOTES_ICON_PATH") {
        let theme = gtk::IconTheme::for_display(display);
        let mut paths = vec![std::path::PathBuf::from(dir)];
        paths.extend(theme.search_path());
        let paths: Vec<&std::path::Path> = paths.iter().map(|p| p.as_path()).collect();
        theme.set_search_path(&paths);
    }
}
