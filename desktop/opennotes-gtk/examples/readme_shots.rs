//! Screenshots for the README: seeds a few demo notes and captures the real window.
//! `just desktop-screenshots` runs it: `readme_shots <screenshot dir> [backup file]`; with a
//! backup file it also exports the demo notes there (plain backup, for the Android shots).
//! Uses a temporary data directory and an in-memory key store (never the system keyring).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use opennotes_app::opennotes_core::codec;
use opennotes_app::opennotes_core::smart_filter::SmartFilter;
use opennotes_app::{AppPaths, KeyStore, Session, Startup};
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

/// One text block; `spans` is a JSON list body (may be empty).
fn text(style: &str, content: &str, spans: &str) -> String {
    let content = serde_json::to_string(content).unwrap();
    format!(
        r#"{{"type":"text","style":"{style}","content":{{"text":{content},"spans":[{spans}]}}}}"#
    )
}

fn check(content: &str, done: bool) -> String {
    let block = text("checklist", content, "");
    if done {
        format!(r#"{},"checked":true}}"#, &block[..block.len() - 1])
    } else {
        block
    }
}

/// A span over `needle` inside `haystack` (ASCII text only).
fn span(haystack: &str, needle: &str, kind: &str) -> String {
    let start = haystack.find(needle).expect("needle");
    format!(
        r#"{{"start":{start},"end":{},"type":"{kind}"}}"#,
        start + needle.len()
    )
}

fn table(rows: &[&[&str]]) -> String {
    let rows: Vec<String> = rows
        .iter()
        .map(|cells| {
            let cells: Vec<String> = cells
                .iter()
                .map(|c| format!(r#"{{"text":{}}}"#, serde_json::to_string(c).unwrap()))
                .collect();
            format!(r#"{{"cells":[{}]}}"#, cells.join(","))
        })
        .collect();
    format!(
        r#"{{"type":"table","headerRow":true,"rows":[{}]}}"#,
        rows.join(",")
    )
}

fn note(session: &mut Session, folder: Option<&str>, blocks: &[String]) -> String {
    let json = format!(r#"{{"version":1,"blocks":[{}]}}"#, blocks.join(","));
    let doc = codec::decode_document(&json).expect("demo note");
    session
        .store
        .create_note(folder, &doc)
        .expect("create note")
}

fn seed(session: &mut Session) {
    let s = &mut session.store;
    let personal = s.create_folder("Personal", None).unwrap().id;
    let work = s.create_folder("Work", None).unwrap().id;
    let projects = s.create_folder("Projects", Some(&work)).unwrap().id;
    let study = s.create_folder("Study", None).unwrap().id;
    let filter = SmartFilter {
        tags: vec!["travel".into()],
        ..SmartFilter::default()
    };
    s.save_smart_folder(None, "Travel", &filter).unwrap();

    note(
        session,
        Some(&personal),
        &[
            text("title", "Book club", ""),
            text(
                "body",
                "Next meeting on Thursday at Mia's place. #books",
                "",
            ),
            text("dashed", "The Left Hand of Darkness", ""),
            text("dashed", "Piranesi", ""),
            text("dashed", "Klara and the Sun", ""),
        ],
    );
    note(
        session,
        Some(&study),
        &[
            text("title", "Physics revision", ""),
            text("heading", "Mechanics", ""),
            {
                let t = "Kinetic energy E = \\frac{1}{2} m v^2 and momentum p = m v";
                text(
                    "body",
                    t,
                    &[
                        span(t, "E = \\frac{1}{2} m v^2", "math"),
                        span(t, "p = m v", "math"),
                    ]
                    .join(","),
                )
            },
            text("heading", "Waves", ""),
            {
                let t = "\\lambda = \\frac{c}{f}";
                text("body", t, &span(t, t, "math"))
            },
            text("bullet", "Revise the Doppler effect", ""),
            text("bullet", "Past paper 2023, questions 4 to 7", ""),
            text("heading", "Exam", ""),
            text(
                "quote",
                "2 December, 9:00, room B12. Calculator allowed.",
                "",
            ),
        ],
    );
    note(
        session,
        Some(&projects),
        &[
            text("title", "Alpha – kickoff", ""),
            text(
                "body",
                "Notes from the kickoff call with the design team. #alpha",
                "",
            ),
            text("heading", "Decisions", ""),
            text("numbered", "Ship the beta to 50 testers in January", ""),
            text("numbered", "Weekly demo every Friday", ""),
            text("numbered", "Keep the scope small", ""),
            text("heading", "Action items", ""),
            check("Draft the onboarding flow", true),
            check("Collect feedback from the pilot", false),
            check("Book the room for the retro", false),
        ],
    );
    note(
        session,
        Some(&work),
        &[
            text("title", "1:1 with Sam", ""),
            text("bullet", "Career goals for next year", ""),
            text("bullet", "Conference budget", ""),
            text("bullet", "Feedback on the release process", ""),
        ],
    );
    note(
        session,
        None,
        &[
            text("title", "Groceries", ""),
            check("Oat milk", true),
            check("Eggs", true),
            check("Tomatoes", false),
            check("Feta", false),
            check("Sourdough bread", false),
            check("Coffee beans", false),
        ],
    );
    let lisbon = note(
        session,
        Some(&personal),
        &[
            text("title", "Trip to Lisbon", ""),
            {
                let t = "Five days in May with Lea and Tom. #travel";
                text("body", t, &span(t, "Five days in May", "bold"))
            },
            text("heading", "Packing", ""),
            check("Passport", true),
            check("Rail pass", true),
            check("Sunscreen", false),
            check("Camera charger", false),
            text("heading", "Budget", ""),
            table(&[
                &["Item", "Per person"],
                &["Flights", "180 EUR"],
                &["Apartment", "240 EUR"],
                &["Food", "150 EUR"],
            ]),
            text("heading", "Ideas", ""),
            text("bullet", "Tram 28 to Alfama early in the morning", ""),
            text("bullet", "Day trip to Sintra", ""),
            {
                let t = "Pasteis de nata at the bakery in Belem";
                text("bullet", t, &span(t, "Pasteis de nata", "italic"))
            },
        ],
    );
    session.store.set_pinned(&lisbon, true).unwrap();
}

fn main() -> glib::ExitCode {
    let out = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "screenshots".into()),
    );
    std::fs::create_dir_all(&out).unwrap();
    let backup = std::env::args().nth(2).map(PathBuf::from);

    let app = adw::Application::new(
        Some("com.example.OpenNotes.Screenshots"),
        gio::ApplicationFlags::NON_UNIQUE,
    );
    app.connect_activate(move |app| {
        opennotes_gtk::install_resources();
        let data = std::env::temp_dir().join(format!("opennotes-shots-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let paths = AppPaths::in_dir(&data);
        let Ok(Startup::Ready(mut session)) = opennotes_app::start(&paths, &MemoryKeys::default())
        else {
            panic!("start")
        };
        seed(&mut session);
        if let Some(backup) = &backup {
            session
                .export_backup(backup, None)
                .expect("export demo backup");
        }
        let window = Window::new(app, session);
        window.window.set_default_size(1400, 860);
        window.window.present();

        // `$OPENNOTES_SHOTS_COLOR` (design experiments): that color theme, light and dark.
        let only = std::env::var("OPENNOTES_SHOTS_COLOR").ok();
        let steps: Vec<Step> = if let Some(color) = only {
            let (light, dark) = (color.clone(), color);
            vec![
                (
                    "desktop-light",
                    Box::new(move |w| {
                        w.test_action_with("theme", "light");
                        w.test_action_with("color-theme", &light);
                        w.test_open_note("Trip to Lisbon");
                    }),
                ),
                (
                    "desktop-dark",
                    Box::new(move |w| {
                        w.test_action_with("theme", "dark");
                        w.test_action_with("color-theme", &dark);
                        w.test_select_sidebar("All Notes");
                        w.test_open_note("Physics revision");
                    }),
                ),
            ]
        } else {
            vec![
                // Same themes as the desktop panels in scripts/collage.py.
                (
                    "desktop-light",
                    Box::new(|w| {
                        w.test_action_with("theme", "light");
                        w.test_action_with("color-theme", "amber");
                        w.test_open_note("Trip to Lisbon");
                    }),
                ),
                (
                    "desktop-dark",
                    Box::new(|w| {
                        w.test_action_with("theme", "dark");
                        w.test_action_with("color-theme", "lavender");
                        w.test_select_sidebar("All Notes");
                        w.test_open_note("Physics revision");
                    }),
                ),
            ]
        };
        let index = Rc::new(Cell::new(0usize));
        let app = app.clone();
        glib::timeout_add_local(std::time::Duration::from_millis(1500), {
            let out = out.clone();
            move || {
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
            }
        });
    });
    app.run_with_args::<&str>(&[])
}
