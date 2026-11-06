//! A tiny LAN peer for manual tests (development only; the key file is plain), e.g. against a
//! phone in the emulator with `adb forward`:
//!
//! ```text
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> join "<QR payload>" [host:port]
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> add "Title\nline 2"
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> image <file.png> "Title"
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> sync <host:port> [seconds]
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> serve <seconds>
//! cargo run -p opennotes-sync-client --example lan_cli -- <dir> list | devices
//! ```
//!
//! `join` connects to the address in the QR code, or to `host:port` (a forwarded port). `sync`
//! connects to a peer's LAN session, then keeps passing for `seconds` (default 10) and lists the
//! notes.

use std::path::Path;
use std::time::{Duration, Instant};

use opennotes_core::model::AttachmentBlock;
use opennotes_core::{NoteDocument, crypto};
use opennotes_store::{NoteFilter, Store, SyncStorage};
use opennotes_sync::pairing::LanInvite;
use opennotes_sync_client::group;
use opennotes_sync_client::lan::pairing;
use opennotes_sync_client::lan::{LanConfig, LanNode};
use opennotes_sync_client::pairing::Cancel;

fn key(dir: &Path) -> Vec<u8> {
    std::fs::create_dir_all(dir).unwrap();
    let key_file = dir.join("dev-key");
    match std::fs::read(&key_file) {
        Ok(key) => key,
        Err(_) => {
            let key = crypto::generate_data_key().to_vec();
            std::fs::write(&key_file, &key).unwrap();
            key
        }
    }
}

fn list(store: &Store) {
    for note in store.notes(&NoteFilter::All).unwrap() {
        println!("- {}", note.title);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let dir = Path::new(&args[0]).to_path_buf();
    let data_key = key(&dir);
    let mut store = Store::open(&dir, &data_key).unwrap();
    match args[1].as_str() {
        "join" => {
            let invite = LanInvite::parse(&args[2]).expect("a LAN pairing QR payload");
            let addr = args.get(3).cloned().unwrap_or(invite.addr.clone());
            let stream = pairing::connect(addr.parse().unwrap()).unwrap();
            pairing::new_device(
                stream,
                &mut store,
                &invite.code,
                &invite.pairing_id,
                "lan_cli",
                &Cancel::default(),
            )
            .unwrap();
            println!("joined the group");
        }
        "add" => {
            let text = args[2].replace("\\n", "\n");
            store
                .create_note(None, &NoteDocument::from_plain_text(&text))
                .unwrap();
        }
        "image" => {
            // A note with one image (PNG or JPEG), like inserting a picture.
            let bytes = std::fs::read(&args[2]).unwrap();
            let mime = if args[2].ends_with(".png") {
                "image/png"
            } else {
                "image/jpeg"
            };
            let title = args.get(3).cloned().unwrap_or_else(|| "Image".into());
            let note = store
                .create_note(None, &NoteDocument::from_plain_text(&title))
                .unwrap();
            let attachment = store
                .add_attachment(&note, &bytes, mime, &args[2], None, None)
                .unwrap();
            let mut document = store.document(&note).unwrap();
            document
                .blocks
                .push(opennotes_core::Block::Attachment(AttachmentBlock::new(
                    attachment.id.clone(),
                )));
            store.save_document(&note, &document).unwrap();
            println!("note {note}, image {}", attachment.id);
        }
        "devices" => {
            for d in group::devices(&store).unwrap() {
                println!("{} {}", d.name, d.peer_key);
            }
        }
        "list" => list(&store),
        "serve" => {
            // Listens (printing the port) and syncs with whoever connects.
            let (path, factory_key) = (dir.clone(), data_key.clone());
            let node = LanNode::start(
                Box::new(move || {
                    Ok(Box::new(Store::open(&path, &factory_key).unwrap())
                        as Box<dyn SyncStorage + Send>)
                }),
                LanConfig {
                    device_name: "laptop (lan_cli)".into(),
                    authorize: Box::new(|_| true),
                    events: Box::new(|e| println!("event: {e:?}")),
                },
            )
            .unwrap();
            println!("port {}", node.port());
            let seconds: u64 = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(30);
            let end = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < end {
                for (peer, result) in node.sync_hosts(&mut store) {
                    if let Err(e) = result {
                        println!("pass with {peer}: {e}");
                    }
                }
                node.notify_changed();
                std::thread::sleep(Duration::from_millis(500));
            }
            println!("peers: {:?}", node.peers());
            list(&store);
        }
        "sync" => {
            let (path, factory_key) = (dir.clone(), data_key.clone());
            let node = LanNode::start(
                Box::new(move || {
                    Ok(Box::new(Store::open(&path, &factory_key).unwrap())
                        as Box<dyn SyncStorage + Send>)
                }),
                LanConfig {
                    device_name: "lan_cli".into(),
                    authorize: Box::new(|_| true),
                    events: Box::new(|e| println!("event: {e:?}")),
                },
            )
            .unwrap();
            node.connect(args[2].parse().unwrap());
            let seconds: u64 = args.get(3).and_then(|s| s.parse().ok()).unwrap_or(10);
            let end = Instant::now() + Duration::from_secs(seconds);
            while Instant::now() < end {
                for (peer, result) in node.sync_hosts(&mut store) {
                    match result {
                        Ok(r) if r.pulled + r.pushed > 0 => {
                            println!("pass with {peer}: pulled {}, pushed {}", r.pulled, r.pushed)
                        }
                        Ok(_) => {}
                        Err(e) => println!("pass with {peer}: {e}"),
                    }
                }
                node.notify_changed();
                std::thread::sleep(Duration::from_millis(500));
            }
            println!("peers: {:?}", node.peers());
            list(&store);
        }
        other => panic!("unknown command {other}"),
    }
}
