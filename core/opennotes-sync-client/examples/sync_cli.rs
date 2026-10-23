//! A tiny second device for manual tests (development only; the key file is plain):
//!
//! ```text
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> register <server> <user> [invite]
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> login <server> <user> "<12 words>"
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> join <server> <user> <code>
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> show-code <server> <user>
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> offer | accept <code> | regenerate
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> add "Title\nline 2"
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> append <title> <line>
//! cargo run -p opennotes-sync-client --example sync_cli -- <dir> sync | list | devices | listen
//! ```

use std::path::Path;
use std::sync::atomic::AtomicBool;

use opennotes_core::{NoteDocument, crypto};
use opennotes_store::{NoteFilter, Store};
use opennotes_sync_client::pairing::{Cancel, Guest, Host};
use opennotes_sync_client::{account, events, sync_once};

fn open(dir: &Path) -> Store {
    std::fs::create_dir_all(dir).unwrap();
    let key_file = dir.join("dev-key");
    let key = match std::fs::read(&key_file) {
        Ok(key) => key,
        Err(_) => {
            let key = crypto::generate_data_key().to_vec();
            std::fs::write(&key_file, &key).unwrap();
            key
        }
    };
    Store::open(dir, &key).unwrap()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (dir, command) = (Path::new(&args[0]), args[1].as_str());
    let mut store = open(dir);
    match command {
        "register" => {
            let (_, passphrase) = account::register(
                &mut store,
                &args[2],
                &args[3],
                args.get(4).map(String::as_str),
                "sync_cli",
            )
            .unwrap();
            println!("passphrase: {}", *passphrase.text());
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "join" => {
            let guest = Guest::join(&args[2], &args[3], &args[4]).unwrap();
            guest
                .complete(&mut store, "sync_cli", &Cancel::default())
                .unwrap();
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "show-code" => {
            let guest = Guest::offer(&args[2], &args[3]).unwrap();
            let shown = guest.shown().unwrap();
            println!("code: {}\nqr: {}", shown.code, shown.qr_payload);
            guest
                .complete(&mut store, "sync_cli", &Cancel::default())
                .unwrap();
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "offer" | "accept" => {
            let mut host = if command == "offer" {
                Host::offer(&store).unwrap()
            } else {
                Host::accept(&store, &args[2]).unwrap()
            };
            if let Some(shown) = host.shown() {
                println!("code: {}\nqr: {}", shown.code, shown.qr_payload);
            }
            let device = host.wait_for_device(&Cancel::default()).unwrap();
            println!("approving {}", device.name);
            host.approve(&store).unwrap();
        }
        "regenerate" => {
            let passphrase = account::regenerate(&mut store, &[]).unwrap();
            println!("new passphrase: {}", *passphrase.text());
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "login" => {
            account::login(&mut store, &args[2], &args[3], &args[4], "sync_cli", false).unwrap();
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "add" => {
            let id = store
                .create_note(
                    None,
                    &NoteDocument::from_plain_text(&args[2].replace("\\n", "\n")),
                )
                .unwrap();
            println!("{id} {:?}", sync_once(&mut store).unwrap());
        }
        "append" => {
            let note = store
                .notes(&NoteFilter::All)
                .unwrap()
                .into_iter()
                .find(|n| n.title == args[2])
                .expect("no such note");
            let mut doc = store.document(&note.id).unwrap();
            doc.blocks.extend(
                NoteDocument::from_plain_text(&format!("x\n{}", args[3]))
                    .blocks
                    .into_iter()
                    .skip(1),
            );
            store.save_document(&note.id, &doc).unwrap();
            println!("{:?}", sync_once(&mut store).unwrap());
        }
        "sync" => println!("{:?}", sync_once(&mut store).unwrap()),
        "list" => {
            sync_once(&mut store).unwrap();
            for note in store.notes(&NoteFilter::All).unwrap() {
                let doc = store.document(&note.id).unwrap();
                let lines: Vec<String> = doc
                    .blocks
                    .iter()
                    .filter_map(|b| b.as_text().map(|t| t.content.text.clone()))
                    .collect();
                println!("{lines:?}");
            }
        }
        "devices" => {
            for d in account::devices(&store).unwrap() {
                println!(
                    "{}{}{} ({})",
                    if d.current { "* " } else { "  " },
                    d.name,
                    if d.admin { " [admin]" } else { "" },
                    d.id
                );
            }
        }
        "listen" => {
            let a = store.sync_account().unwrap().unwrap();
            events::listen(&a.server_url, &a.token, &AtomicBool::new(false), |e| {
                println!("{e:?}")
            });
        }
        other => panic!("unknown command {other}"),
    }
}
