//! Screenshots of list indentation, find in note, zoom and multi-selection:
//! `dbus-run-session -- mutter --headless --wayland --no-x11 --virtual-monitor 1400x900 -- target/debug/examples/ui_check <dir>`

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::{Block, BlockStyle, NoteDocument, RichText, TextBlock};
use opennotes_app::{AppPaths, KeyStore, Startup};
use opennotes_gtk::window::Window;
use zeroize::Zeroizing;

#[derive(Default)]
struct MemoryKeys(RefCell<Option<Vec<u8>>>);

impl KeyStore for MemoryKeys {
    fn load(&self) -> opennotes_app::Result<Option<Zeroizing<Vec<u8>>>> {
        Ok(self.0.borrow().clone().map(Zeroizing::new))
    }
    fn save(&self, key: &[u8]) -> opennotes_app::Result<()> {
        *self.0.borrow_mut() = Some(key.to_vec());
        Ok(())
    }
}

type Step = (&'static str, Box<dyn Fn(&Rc<Window>)>);

fn line(style: BlockStyle, text: &str, indent: i32) -> Block {
    let mut block = TextBlock::new(style, RichText::plain(text));
    block.indent = indent;
    Block::Text(block)
}

fn main() -> glib::ExitCode {
    let out =
        std::path::PathBuf::from(std::env::args().nth(1).unwrap_or_else(|| "ui-check".into()));
    std::fs::create_dir_all(&out).unwrap();
    let base = std::env::temp_dir().join(format!("opennotes-ui-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let app = adw::Application::new(
        Some("com.example.OpenNotes.UiCheck"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let paths = AppPaths::in_dir(&base);
        let Ok(Startup::Ready(mut session)) = opennotes_app::start(&paths, &MemoryKeys::default()) else { panic!() };
        let long = "This list item is long enough to wrap onto a second and even a third line, so the \
                    wrapped lines show whether they start below the text or at the page margin.";
        session.store.create_note(None, &NoteDocument::new(vec![
            line(BlockStyle::Title, "Lists", 0),
            line(BlockStyle::Body, "A paragraph with lorem ipsum before the lists, lorem again.", 0),
            line(BlockStyle::Bullet, long, 0),
            line(BlockStyle::Bullet, long, 1),
            line(BlockStyle::Numbered, long, 0),
            line(BlockStyle::Checklist, long, 0),
            line(BlockStyle::Dashed, "short lorem item", 0),
        ])).unwrap();
        for title in ["Second", "Third"] {
            session.store.create_note(None, &NoteDocument::from_plain_text(&format!("{title}\nbody"))).unwrap();
        }
        session.store.create_note(None, &NoteDocument::from_plain_text("Apples\nbody")).unwrap();
        for name in ["Work", "Home", "Trips"] {
            session.store.create_folder(name, None).unwrap();
        }
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();
        let steps: Vec<Step> = vec![
            ("1-lists", Box::new(|w| w.test_open_note("Lists"))),
            ("2-find", Box::new(|w| w.test_find("lorem"))),
            ("3-zoom-150", Box::new(|w| { w.test_action("zoom-in"); w.test_action("zoom-in"); })),
            ("4a-plain-then-ctrl", Box::new(|w| { w.test_action("zoom-reset"); w.test_click_note("Lists", false, false); w.test_click_note("Second", true, false); })),
            ("4b-ctrl-deselect", Box::new(|w| w.test_click_note("Lists", true, false))),
            ("4c-plain-click", Box::new(|w| { w.test_click_note("Lists", true, false); w.test_click_note("Third", false, false); })),
            ("4d-shift-range", Box::new(|w| w.test_click_note("Lists", false, true))),
            ("4e-click-outside", Box::new(|w| w.test_click_outside())),
            ("4-multi-select", Box::new(|w| { w.test_click_note("Third", false, false); w.test_click_note("Second", true, false); })),
            ("5-context-menu", Box::new(|w| w.test_context_menu("Third"))),
            ("6-pinned-both", Box::new(|w| w.test_action("notes-pin"))),
            ("7-deleted-both", Box::new(|w| { w.test_select_notes(&["Second", "Third"]); w.test_context_menu("Second"); w.test_action("notes-delete"); })),
            ("8-sorted-by-title", Box::new(|w| { w.test_action("notes-undo-trash"); w.test_action_with("sort", "title"); })),
            ("9-folders-reordered", Box::new(|w| { w.test_place_folder("Trips", "Work", "before"); w.test_place_folder("Home", "Work", "into"); })),
            ("10-folders-folded", Box::new(|w| { w.test_action_with("sort", "edited"); w.test_fold_sidebar(true); })),
            ("11-folders-unfolded", Box::new(|w| w.test_fold_sidebar(false))),
            ("12-clipboard", Box::new(|w| {
                w.test_add_clip("https://example.org/a/very/long/link/that/goes/on/and/on?with=query&and=more");
                w.test_add_clip("4711");
                w.test_add_clip(&(1..=14).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\n"));
                w.test_add_clip(&"A long paragraph without breaks that wraps again and again. ".repeat(12));
                w.test_add_clip("Meeting room B, 3rd floor\nDoor code 2580");
                w.test_select_sidebar("Clipboard");
            })),
            ("13-clipboard-folded", Box::new(|w| w.test_fold_sidebar(true))),
            ("14-sort-per-folder", Box::new(|w| {
                w.test_fold_sidebar(false);
                w.test_select_sidebar("Trips");
                w.test_action_with("sort", "title");
                w.test_select_sidebar("All Notes");
                assert_eq!(w.test_sort_state(), "edited", "All Notes keeps its own sort");
                w.test_select_sidebar("Trips");
                assert_eq!(w.test_sort_state(), "title", "Trips remembers its sort");
            })),
            ("16-search-steps", Box::new(|w| {
                w.test_select_sidebar("All Notes");
                w.test_search("lorem");
                let steps: Vec<_> = (0..4).map(|_| w.test_step_search(1)).collect();
                let hits: Vec<_> = steps.iter().map(|(t, i, n)| format!("{t} {}/{n}", i + 1)).collect();
                assert_eq!(hits, ["Lists 1/3", "Lists 2/3", "Lists 3/3", "Lists 1/3"], "hits in one note, then around");
                assert_eq!(w.test_step_search(-1).1, 2, "Shift goes back to the last hit");
                w.test_search("");
                w.test_search("body");
                let titles: Vec<_> = (0..4).map(|_| w.test_step_search(1).0).collect();
                assert_eq!(titles.len(), 4);
                assert_ne!(titles[0], titles[1], "one hit per note: the next note");
                assert_ne!(titles[1], titles[2]);
                assert_eq!(titles[3], titles[0], "after the last result it starts over");
                assert_eq!(w.test_step_search(-1).0, titles[2], "and Shift goes back a note");
            })),
            ("17-slash-menu", Box::new(|w| {
                use gtk::gdk::Key;
                w.test_search("");
                w.test_new_note();
                let e = w.editor().clone();
                e.grab_focus();
                e.type_text("Slash");
                e.type_text("\n");
                e.type_text("/");
                assert_eq!(e.test_slash_menu().len(), 17, "all commands on a bare slash");
                e.type_text("che");
                assert_eq!(e.test_slash_menu(), ["checklist"], "typing filters");
                assert!(e.test_slash_key(Key::Return));
                assert!(e.test_slash_menu().is_empty(), "applied and closed");
                assert_eq!(e.test_cursor_style(), opennotes_app::opennotes_core::BlockStyle::Checklist);
                assert_eq!(e.test_cursor_line_text(), "", "the typed /che is gone");
                e.type_text("buy milk");
                e.type_text("\n");
                e.type_text("/");
                e.type_text("li");
                assert_eq!(e.test_slash_menu(), ["bullet", "dashed", "numbered", "link", "divider"]);
                assert!(e.test_slash_key(Key::Down));
                assert!(e.test_slash_key(Key::Down));
            })),
            // The menu stays open into the next step, so it is on screen for its picture.
            ("17b-slash-menu-open", Box::new(|w| {
                use gtk::gdk::Key;
                let e = w.editor().clone();
                let shot = std::env::temp_dir().join("opennotes-slash-menu.png");
                e.test_slash_snapshot(&shot);
                println!("slash menu: {}", shot.display());
                assert!(e.test_slash_key(Key::Tab));
                assert_eq!(e.test_cursor_style(), opennotes_app::opennotes_core::BlockStyle::Numbered);
                // Escape keeps the text and closes the menu for this line.
                e.type_text("/");
                assert!(!e.test_slash_menu().is_empty());
                assert!(e.test_slash_key(Key::Escape));
                assert!(e.test_slash_menu().is_empty());
                e.type_text("x");
                assert!(e.test_slash_menu().is_empty(), "/x is no command, and the line was dismissed");
                // Not in the middle of text.
                e.type_text("\n");
                e.type_text("a/");
                assert!(e.test_slash_menu().is_empty());
            })),
            ("15-arrow-keys", Box::new(|w| {
                w.test_select_sidebar("All Notes");
                w.test_open_note("Lists");
                assert_eq!(w.test_arrow_to("Apples").as_deref(), Some("Apples"), "arrow keys open the note");
                assert_eq!(w.test_arrow_to("Third").as_deref(), Some("Third"), "and the next one");
            })),
        ];
        let index = Rc::new(Cell::new(0usize));
        let (app, out) = (app.clone(), out.clone());
        glib::timeout_add_local(std::time::Duration::from_millis(1200), move || {
            let i = index.get();
            if i > 0 {
                window.test_snapshot(&out.join(format!("{}.png", steps[i - 1].0)));
            }
            if i == steps.len() {
                window.window.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            (steps[i].1)(&window);
            index.set(i + 1);
            glib::ControlFlow::Continue
        });
    });
    app.run_with_args::<&str>(&[])
}
