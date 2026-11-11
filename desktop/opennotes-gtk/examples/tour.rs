//! A scripted tour through the real window for visual checks and smoke tests:
//! `cargo run -p opennotes-gtk --example tour -- <screenshot dir> [backup file] [password]`.
//! Uses a temporary data directory and an in-memory key store (never the system keyring).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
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

thread_local! {
    // The drawing dialog opened in one step and closed in the next.
    static DIALOG: RefCell<Option<adw::Dialog>> = const { RefCell::new(None) };
}

/// A 2400 × 1600 "photo" (JPEG): a white page with a blue border, seen at an angle, on a
/// dark table.
fn photo_jpeg() -> Vec<u8> {
    let (w, h) = (2400i64, 1600i64);
    let page = [[600, 250], [1900, 400], [2050, 1450], [450, 1350]];
    // Signed distance-ish test: inside when on the right side of every edge (clockwise).
    let side = |p: [i64; 2], a: [i64; 2], b: [i64; 2]| {
        ((b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])) as f64
            / ((b[0] - a[0]) as f64).hypot((b[1] - a[1]) as f64)
    };
    let mut rgb = Vec::with_capacity((w * h * 3) as usize);
    for y in 0..h {
        for x in 0..w {
            let d = (0..4)
                .map(|i| side([x, y], page[i], page[(i + 1) % 4]))
                .fold(f64::INFINITY, f64::min);
            let px = if d < 0.0 {
                [40, 36, 32]
            } else if d < 40.0 {
                [40, 90, 200]
            } else if (y / 80) % 2 == 0 {
                [250, 250, 245]
            } else {
                [225, 225, 220]
            };
            rgb.extend_from_slice(&px);
        }
    }
    gtk::gdk_pixbuf::Pixbuf::from_bytes(
        &glib::Bytes::from_owned(rgb),
        gtk::gdk_pixbuf::Colorspace::Rgb,
        false,
        8,
        w as i32,
        h as i32,
        w as i32 * 3,
    )
    .save_to_bufferv("jpeg", &[("quality", "90")])
    .unwrap()
}

/// Closes the dialogs shown over the window (file previews).
fn close_dialogs(w: &Window) {
    if let Some(dialog) = w.window.visible_dialog() {
        dialog.close();
    }
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let out = PathBuf::from(args.get(1).cloned().unwrap_or_else(|| "tour".into()));
    let backup = args.get(2).cloned();
    let password = args.get(3).cloned();
    std::fs::create_dir_all(&out).unwrap();

    let app = adw::Application::new(
        Some("com.example.OpenNotes.Tour"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let data = std::env::temp_dir().join(format!("opennotes-tour-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let paths = AppPaths::in_dir(&data);
        let Ok(Startup::Ready(mut session)) = opennotes_app::start(&paths, &MemoryKeys::default())
        else {
            panic!("start")
        };
        if let Some(backup) = &backup {
            let result = session
                .import_backup(std::path::Path::new(backup), password.as_deref())
                .expect("import");
            println!("imported {} notes", result.notes_added);
        }
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 900);
        window.window.present();

        let steps: Vec<Step> = vec![
            ("01-all-notes", Box::new(|_| {})),
            ("02-groceries", Box::new(|w| w.test_open_note("Groceries"))),
            ("02b-dates", Box::new(|w| w.editor().reveal_dates())),
            (
                "03-folder-work",
                Box::new(|w| w.test_select_sidebar("Work")),
            ),
            (
                "03b-dropped-into-work",
                Box::new(|w| {
                    w.test_select_sidebar("All Notes");
                    w.test_drop("Meeting", "Work");
                }),
            ),
            (
                "03c-subfolders-folded",
                Box::new(|w| {
                    w.test_subfolder("Folded Child", "Folded Parent", false);
                }),
            ),
            (
                "03d-subfolders-expanded",
                Box::new(|w| w.test_subfolder("Folded Child", "Folded Parent", true)),
            ),
            (
                "04-new-note",
                Box::new(|w| {
                    w.test_select_sidebar("All Notes");
                    // Checking "buy milk" in 04b then moves it below "call Ada".
                    w.test_action("sort-checked");
                    w.test_new_note();
                    let e = w.editor();
                    e.type_text("Desktop test");
                    e.type_text("\n");
                    e.type_text("Plain text with a #desktop tag");
                    e.type_text("\n");
                    e.type_text("-");
                    e.type_text(" ");
                    e.type_text("first item");
                    e.type_text("\n");
                    e.type_text("second item");
                    e.type_text("\n");
                    e.type_text("\n");
                    e.type_text("[]");
                    e.type_text(" ");
                    e.type_text("buy milk");
                    e.type_text("\n");
                    e.type_text("call Ada");
                    e.type_text("\n");
                    e.type_text("\n");
                    e.type_text("1.");
                    e.type_text(" ");
                    e.type_text("one");
                    e.type_text("\n");
                    e.type_text("two");
                    e.type_text("\n");
                    e.type_text("\n");
                    e.toggle_mark(opennotes_app::opennotes_core::Mark::Bold);
                    e.type_text("bold");
                    e.toggle_mark(opennotes_app::opennotes_core::Mark::Bold);
                    e.type_text(" and normal");
                }),
            ),
            (
                "04b-edited",
                Box::new(|w| {
                    w.editor().backspace_at_start_of("two");
                    w.editor().check_item("buy milk");
                }),
            ),
            (
                "04c-text-options-table",
                Box::new(|w| {
                    w.test_show_text_options(true);
                    w.editor().move_to_end();
                    w.test_action("insert-table");
                    w.editor().set_table_cell(0, 0, "Item");
                    w.editor().set_table_cell(0, 1, "Price");
                    w.editor().set_table_cell(1, 0, "Bread");
                    w.editor().set_table_cell(1, 1, "2.50");
                }),
            ),
            (
                "04c2-in-table",
                Box::new(|w| {
                    w.test_show_text_options(false);
                    w.editor().focus_table_cell(1, 1);
                }),
            ),
            (
                "04c3-link",
                Box::new(|w| {
                    w.editor().grab_focus();
                    w.editor().move_to_end();
                    w.editor().type_text("Read the docs here");
                    w.editor().select_text("docs");
                    w.editor().set_link("https://example.com/docs");
                    w.editor().move_to_end();
                    println!("link at 'docs': {:?}", w.editor().link_at_text("docs"));
                    println!("link at 'Read': {:?}", w.editor().link_at_text("Read"));
                }),
            ),
            (
                "04c3b-list-move",
                Box::new(|w| {
                    let e = w.editor();
                    e.grab_focus();
                    e.move_to_end();
                    e.type_text("\n");
                    e.type_text("*");
                    e.type_text(" ");
                    e.type_text("Fruit");
                    e.type_text("\n");
                    e.indent(1);
                    e.type_text("Apples");
                    e.type_text("\n");
                    e.type_text("Pears");
                    e.type_text("\n");
                    e.indent(-1);
                    e.type_text("Bread");
                    e.type_text("\n");
                    e.type_text("Cheese");
                    e.type_text("\n");
                    e.type_text("\n");
                    e.type_text("Visit www.example.org/page?utm_source=news&id=7 today");
                    let order = |e: &opennotes_gtk::editor::Editor| {
                        e.document()
                            .blocks
                            .iter()
                            .filter_map(|b| b.as_text())
                            .filter(|t| t.style.is_list())
                            .map(|t| {
                                format!("{}{}", "  ".repeat(t.indent as usize), t.content.text)
                            })
                            .collect::<Vec<_>>()
                            .join(" | ")
                    };
                    println!("list before: {}", order(e));
                    e.select_text("Pears");
                    println!("Pears up: {}", e.move_list_item(true));
                    println!("Pears up again (first child): {}", e.move_list_item(true));
                    println!("list after Pears up: {}", order(e));
                    e.select_text("Fruit");
                    println!("Fruit down: {}", e.move_list_item(false));
                    println!("list after Fruit down: {}", order(e));
                    println!("cursor stayed in: {:?}", e.test_cursor_line_text());
                    println!("Fruit down again: {}", e.move_list_item(false));
                    println!("Fruit down (last): {}", e.move_list_item(false));
                    println!("list at the end: {}", order(e));
                    println!("auto link: {:?}", e.link_at_text("example.org"));
                }),
            ),
            (
                "04c4-formula",
                Box::new(|w| {
                    let e = w.editor();
                    e.grab_focus();
                    e.move_to_end();
                    e.type_text("\nEuler ");
                    e.insert_formula(r"e^{i\pi}+1=0");
                    e.type_text(" and a fraction ");
                    e.insert_formula(r"\frac{a+b}{c}");
                    e.type_text(" in the text, plus ");
                    e.insert_formula(r"\sqrt{x^2+y^2}");
                    e.type_text(".");
                    let doc = e.document();
                    let last = doc.blocks.iter().rev().find_map(|b| b.as_text()).unwrap();
                    println!("formula paragraph: {:?}", last.content);
                    println!(
                        "formula markdown: {}",
                        opennotes_app::opennotes_core::markdown::inline(&last.content)
                    );
                    e.set_document(&doc);
                    println!("formula round trip equal: {}", e.document() == doc);
                    println!("formulas: {:?}", e.formula_sources());
                    e.move_to_end();
                }),
            ),
            (
                "04c5-formula-dialog",
                Box::new(|w| {
                    let dialog = w.editor().new_formula().expect("editable");
                    if let Some(entry) = dialog
                        .extra_child()
                        .and_then(|c| c.first_child())
                        .and_downcast::<gtk::Entry>()
                    {
                        entry.set_text(r"\sum_{k=1}^{n} k^2 = \frac{n(n+1)(2n+1)}{6}");
                    }
                    DIALOG.with(|d| *d.borrow_mut() = Some(dialog.upcast()));
                }),
            ),
            (
                "04c6-formula-error",
                Box::new(|_| {
                    if let Some(entry) = DIALOG
                        .with(|d| d.borrow().clone())
                        .and_downcast::<adw::AlertDialog>()
                        .and_then(|d| d.extra_child())
                        .and_then(|c| c.first_child())
                        .and_downcast::<gtk::Entry>()
                    {
                        entry.set_text(r"\frac{1");
                    }
                }),
            ),
            (
                "04d-drawing-dialog",
                Box::new(|w| {
                    if let Some(d) = DIALOG.with(|d| d.borrow_mut().take()) {
                        d.close();
                    }
                    let dialog = w.test_open_drawing_dialog();
                    DIALOG.with(|d| *d.borrow_mut() = Some(dialog));
                }),
            ),
            (
                "04e-drawing-inserted-pinned",
                Box::new(|w| {
                    if let Some(d) = DIALOG.with(|d| d.borrow_mut().take()) {
                        d.close();
                    }
                    w.test_show_text_options(false);
                    w.test_insert_drawing();
                    w.test_set_pinned(true);
                }),
            ),
            (
                "04e2-viewer",
                Box::new(|w| {
                    if let Some(viewer) = w.test_show_last_image(false) {
                        let out = std::env::args().nth(1).unwrap_or_else(|| "tour".into());
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(900),
                            move || {
                                opennotes_gtk::snapshot(
                                    viewer.upcast_ref(),
                                    &std::path::Path::new(&out).join("04e3-viewer-window.png"),
                                );
                                viewer.close();
                            },
                        );
                    }
                }),
            ),
            (
                "04e4-photo",
                Box::new(|w| {
                    w.editor().move_to_end();
                    w.test_attach_image(&photo_jpeg(), "image/jpeg", "photo.jpg");
                }),
            ),
            (
                "04e5-photo-half",
                Box::new(|w| {
                    w.test_last_image_width(Some(50));
                    w.editor().scroll_to_end();
                }),
            ),
            (
                "04e6-crop-view",
                Box::new(|w| {
                    if let Some(viewer) = w.test_show_last_image(true) {
                        let out = std::env::args().nth(1).unwrap_or_else(|| "tour".into());
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(900),
                            move || {
                                opennotes_gtk::snapshot(
                                    viewer.upcast_ref(),
                                    &std::path::Path::new(&out).join("04e6b-crop-window.png"),
                                );
                                viewer.close();
                            },
                        );
                    }
                }),
            ),
            (
                "04e7-cropped",
                Box::new(|w| {
                    // The page of the generated photo, straightened.
                    w.test_crop_last_image([[600, 250], [1900, 400], [2050, 1450], [450, 1350]]);
                    w.test_last_image_width(Some(100));
                }),
            ),
            ("04e8-cropped-shown", Box::new(|w| w.editor().scroll_to_end())),
            (
                "04e8b-draw-on-image",
                Box::new(|w| {
                    if let Some(dialog) = w.test_draw_on_last_image() {
                        DIALOG.with(|d| *d.borrow_mut() = Some(dialog));
                    }
                }),
            ),
            (
                "04e8c-drawn-on",
                Box::new(|w| {
                    if let Some(d) = DIALOG.with(|d| d.borrow_mut().take()) {
                        d.close();
                    }
                    w.test_bake_drawing_on_last_image();
                    w.editor().scroll_to_end();
                }),
            ),
            (
                "04e9-viewer-two-images",
                Box::new(|w| {
                    if let Some(viewer) = w.test_show_last_image(false) {
                        let out = std::env::args().nth(1).unwrap_or_else(|| "tour".into());
                        glib::timeout_add_local_once(
                            std::time::Duration::from_millis(900),
                            move || {
                                opennotes_gtk::snapshot(
                                    viewer.upcast_ref(),
                                    &std::path::Path::new(&out).join("04e9b-viewer-window.png"),
                                );
                                viewer.close();
                            },
                        );
                    }
                }),
            ),
            (
                "04h-file-card",
                Box::new(|w| {
                    let text = "# Packing list\n\n- Passport\n- Charger\n- Sunscreen\n".repeat(8);
                    w.test_attach_image(text.as_bytes(), "text/markdown", "packing-list.md");
                    w.test_attach_image(b"%PDF-1.7 fake", "application/pdf", "Ticket.pdf");
                    w.editor().scroll_to_end();
                }),
            ),
            (
                "04i-text-file-preview",
                Box::new(|w| w.test_preview_file("packing-list.md")),
            ),
            (
                "04j-pdf-preview",
                Box::new(|w| {
                    close_dialogs(w);
                    w.test_preview_file("Ticket.pdf");
                }),
            ),
            (
                "04k-clipboard-files",
                Box::new(|w| {
                    close_dialogs(w);
                    w.test_show_clipboard();
                    w.test_add_clip("https://example.org/boarding-pass");
                    w.test_add_file_clip(b"%PDF-1.7 fake", "application/pdf", "Boarding pass.pdf");
                    w.test_add_file_clip(b"name,seat\nAnn,12A\n", "text/csv", "seats.csv");
                    w.test_add_file_clip(&photo_jpeg(), "image/jpeg", "Gate.jpg");
                }),
            ),
            (
                "04l-clip-preview",
                Box::new(|w| w.test_preview_file("seats.csv")),
            ),
            (
                "04m-back-to-notes",
                Box::new(|w| {
                    close_dialogs(w);
                    w.test_select_sidebar("All Notes");
                    w.test_open_note("Groceries");
                }),
            ),
            ("04f-expanded", Box::new(|w| w.test_action("toggle-expand"))),
            (
                "04g-collapsed-again",
                Box::new(|w| w.test_action("toggle-expand")),
            ),
            ("05-search", Box::new(|w| w.test_search("milk"))),
            (
                "05-search-open-note",
                Box::new(|w| {
                    w.test_search("");
                    w.test_search("milk one");
                    w.test_open_note("Desktop test");
                }),
            ),
            (
                "05-search-clips",
                Box::new(|w| {
                    w.test_search("");
                    w.test_search("boarding");
                }),
            ),
            (
                "05-search-shortcut",
                Box::new(|w| {
                    w.test_search("");
                    w.test_show_clipboard();
                    w.test_action("search-all");
                }),
            ),
            ("05b-settings", Box::new(|w| w.test_action("settings"))),
            (
                "05b2-settings-encryption",
                Box::new(|w| {
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.test_open_sync_privacy();
                    }
                }),
            ),
            (
                "05b3-settings-shortcuts",
                Box::new(|w| {
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.test_show_page("shortcuts");
                    }
                }),
            ),
            (
                "05b4-settings-general",
                Box::new(|w| {
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.test_show_page("general");
                    }
                }),
            ),
            (
                "05c-settings-light",
                Box::new(|w| w.test_action_with("theme", "light")),
            ),
            (
                "05d-color-ocean",
                Box::new(|w| {
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.dialog.close();
                    }
                    w.test_action("settings");
                    w.test_action_with("color-theme", "ocean");
                }),
            ),
            (
                "05e-color-rose-dark",
                Box::new(|w| {
                    w.test_action_with("theme", "dark");
                    w.test_action_with("color-theme", "rose");
                }),
            ),
            (
                "05f-color-forest-light",
                Box::new(|w| {
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.dialog.close();
                    }
                    w.test_action_with("theme", "light");
                    w.test_action_with("color-theme", "forest");
                }),
            ),
            (
                "05g-color-lavender-dark",
                Box::new(|w| {
                    w.test_action_with("theme", "dark");
                    w.test_action_with("color-theme", "lavender");
                }),
            ),
            (
                "06-medium-width",
                Box::new(|w| {
                    w.test_action_with("theme", "system");
                    w.test_action_with("color-theme", "amber");
                    if let Some(dialog) = w.test_settings_dialog() {
                        dialog.dialog.close();
                    }
                    w.test_search("");
                    w.window.set_default_size(820, 760);
                }),
            ),
            (
                "06z-code-and-formula-lines",
                Box::new(|w| {
                    use opennotes_app::opennotes_core::{Block, DividerBlock, codec};
                    w.test_new_note();
                    let e = w.editor();
                    let text = |text: &str, spans: &str| {
                        format!(
                            r#"{{"type":"text","style":"body","content":{{"text":"{text}","spans":[{spans}]}}}}"#
                        )
                    };
                    let code = |n: usize| format!(r#"{{"start":0,"end":{n},"type":"code"}}"#);
                    let blocks = [
                        r#"{"type":"text","style":"title","content":{"text":"Code and formulas"}}"#
                            .to_owned(),
                        text("Some text", ""),
                        text("", ""),
                        text("After the divider, a code block:", ""),
                        text("let x = 1;", &code(10)),
                        text(r#"println!(\"{x}\");"#, &code(16)),
                        text("Text with `inline code` and x^2", r#"{"start":11,"end":22,"type":"code"},{"start":28,"end":31,"type":"math"}"#),
                        text(r"\\sum_{i=1}^n i = \\frac{n(n+1)}{2}", r#"{"start":0,"end":33,"type":"math"}"#),
                        text("One code line:", ""),
                        text("cargo test", &code(10)),
                    ];
                    let json = format!(r#"{{"version":1,"blocks":[{}]}}"#, blocks.join(","));
                    e.set_document(&codec::decode_document(&json).unwrap());
                    // The empty third line becomes the divider, without empty lines around it.
                    e.set_cursor_offset("Code and formulas\nSome text\n".chars().count() as i32);
                    e.insert_block(Block::Divider(DividerBlock { id: String::new() }));
                    let doc = e.document();
                    assert_eq!(doc.blocks.len(), 10, "the divider took the empty line's place");
                    assert!(matches!(doc.blocks[2], Block::Divider(_)));
                }),
            ),
            (
                "07-narrow-width",
                Box::new(|w| w.window.set_default_size(420, 760)),
            ),
        ];
        let index = Rc::new(Cell::new(0usize));
        let new_note = Rc::new(RefCell::new(None::<String>));
        let app = app.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(1500), {
            let out = out.clone();
            move || {
                let i = index.get();
                if i > 0 {
                    window.test_snapshot(&out.join(format!("{}.png", steps[i - 1].0)));
                    if steps[i - 1].0 == "04b-edited" {
                        *new_note.borrow_mut() = window.test_current_note();
                    }
                }
                if i == steps.len() {
                    // Print what was saved for the typed note.
                    window.window.close();
                    if let Some(id) = new_note.borrow().clone() {
                        let doc = window.session().store.document(&id).expect("saved note");
                        println!(
                            "{}",
                            opennotes_app::opennotes_core::codec::encode_document(&doc).unwrap()
                        );
                    }
                    app.quit();
                    return glib::ControlFlow::Break;
                }
                (steps[i].1)(&window);
                index.set(i + 1);
                glib::ControlFlow::Continue
            }
        });
    });
    app.run_with_args::<&str>(&[])
}
