//! Open Notes for the GNOME desktop (GTK 4 + libadwaita).

pub mod dialogs;
pub mod editor;
pub mod window;

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use opennotes_app::{AppPaths, Startup, SystemKeyStore};

pub const APP_ID: &str = "com.example.OpenNotes";

pub const CSS: &str = "
.note-editor, .note-marker { font-size: 1.08em; }
/* Text view children sit on the text baseline with their bottom edge; move them down by the
   font's descent so markers line up with the text. */
.note-marker { transform: translateY(5px); }
.note-check { transform: translateY(4px); }
.navigation-sidebar row:drop(active) { background-color: alpha(var(--accent-bg-color), 0.25); box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
.note-dates { font-size: 0.85em; }

/* The active folder and note use the accent color. */
.folder-sidebar row:selected { background-color: var(--accent-bg-color); color: var(--accent-fg-color); }
.folder-sidebar row:selected .dim-label { color: var(--accent-fg-color); opacity: 0.8; }

/* Notes as separate cards. */
.note-list { background: none; padding: 4px 0 12px; }
.note-list row {
  margin: 4px 10px;
  padding: 2px 4px;
  border-radius: 12px;
  background-color: var(--card-bg-color);
  box-shadow: 0 0 0 1px var(--border-color), 0 1px 3px 1px rgb(0 0 0 / 0.07);
}
.note-list row:hover { background-color: color-mix(in srgb, var(--card-bg-color), currentColor 4%); }
.note-list row:selected { background-color: var(--accent-bg-color); color: var(--accent-fg-color); box-shadow: none; }
.note-list row:selected .dim-label { color: var(--accent-fg-color); opacity: 0.85; }
.note-list row:drop(active) { box-shadow: inset 0 0 0 2px var(--accent-bg-color); }
.note-table { padding: 8px 12px; }
.note-editor text { background: transparent; }
.note-image { border-radius: 8px; }
.note-thumbnail { border-radius: 6px; }
.note-table label { border-bottom: 1px solid alpha(currentColor, 0.1); }
";

thread_local! {
    static WINDOW: RefCell<Option<Rc<window::Window>>> = const { RefCell::new(None) };
}

/// Runs the application.
pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::empty())
        .build();
    app.connect_startup(|app| {
        install_resources();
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

/// Loads the app's style sheet and icons (compiled into the binary as a GResource).
pub fn install_resources() {
    gio::resources_register_include!("opennotes.gresource").expect("bundled resources");
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        gtk::IconTheme::for_display(&display).add_resource_path("/com/example/OpenNotes/icons");
    }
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
        Ok(Startup::NeedsPassword { hint }) => unlock(app, paths, hint, None),
        Ok(Startup::Unrecoverable) => fatal(
            app,
            "Notes Cannot Be Opened",
            "The key of your notes is missing from the system keyring and no encryption password was set, \
             so the encrypted notes cannot be opened.",
        ),
        Err(e) => fatal(app, "Cannot Open Your Notes", &e.to_string()),
    }
}

fn open_main(app: &adw::Application, mut session: opennotes_app::Session) {
    let _ = session.store.purge_expired_trash();
    let window = window::Window::new(app, session);
    window.window.present();
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
}

/// The keyring has no key (e.g. a restored home directory): recover it with the password.
fn unlock(app: &adw::Application, paths: AppPaths, hint: Option<String>, error: Option<&str>) {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Open Notes")
        .default_width(480)
        .default_height(560)
        .build();
    let entry = gtk::PasswordEntry::builder()
        .show_peek_icon(true)
        .placeholder_text("Encryption password")
        .activates_default(true)
        .build();
    let button = gtk::Button::builder()
        .label("_Unlock")
        .use_underline(true)
        .css_classes(["suggested-action", "pill"])
        .halign(gtk::Align::Center)
        .build();
    let content = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(12)
        .build();
    content.append(&entry);
    if let Some(error) = error {
        content.append(
            &gtk::Label::builder()
                .label(error)
                .css_classes(["error"])
                .build(),
        );
    }
    content.append(&button);
    let mut description = "The key of your notes is not in the system keyring of this computer. Enter your encryption password to open them.".to_owned();
    if let Some(hint) = hint.as_deref() {
        description.push_str(&format!("\n\nHint: {}", glib::markup_escape_text(hint)));
    }
    let page = adw::StatusPage::builder()
        .icon_name("dialog-password-symbolic")
        .title("Unlock Your Notes")
        .description(description)
        .child(
            &adw::Clamp::builder()
                .maximum_size(320)
                .child(&content)
                .build(),
        )
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    window.set_content(Some(&view));
    window.set_default_widget(Some(&button));
    let submit = {
        let (app, window, entry) = (app.clone(), window.clone(), entry.clone());
        move || match opennotes_app::recover_with_password(
            &paths,
            &SystemKeyStore::new(),
            &entry.text(),
        ) {
            Ok(session) => {
                open_main(&app, session);
                window.close();
            }
            Err(opennotes_app::AppError::WrongPassword) => {
                window.close();
                unlock(&app, paths.clone(), hint.clone(), Some("Wrong password"));
            }
            Err(e) => {
                window.close();
                fatal(&app, "Cannot Open Your Notes", &e.to_string());
            }
        }
    };
    let submit = Rc::new(submit);
    button.connect_clicked({
        let submit = submit.clone();
        move |_| submit()
    });
    entry.connect_activate(move |_| submit());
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
        .version(env!("CARGO_PKG_VERSION"))
        .comments("Notes that stay encrypted on your devices.")
        .developer_name("Open Notes contributors")
        .build();
    about.present(app.active_window().as_ref());
}
