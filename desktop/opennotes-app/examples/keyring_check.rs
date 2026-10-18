//! Stores, reads and replaces the data key in the system keyring, then starts a session with it
//! (`cargo run -p opennotes-app --example keyring_check -- <empty dir>`). Run it inside a
//! throwaway D-Bus session to keep the real keyring untouched.

use opennotes_app::{AppPaths, KeyStore, Startup, SystemKeyStore};

fn main() {
    let dir = std::env::args().nth(1).expect("directory");
    let paths = AppPaths::in_dir(std::path::Path::new(&dir));
    let keys = SystemKeyStore::new();
    println!("before: {:?}", keys.load().map(|k| k.map(|k| k.len())));
    let Startup::Ready(mut session) = opennotes_app::start(&paths, &keys).expect("start") else {
        panic!("not ready")
    };
    session
        .store
        .create_note(
            None,
            &opennotes_app::opennotes_core::NoteDocument::from_plain_text("keyring test"),
        )
        .unwrap();
    drop(session);
    println!("stored: {:?}", keys.load().map(|k| k.map(|k| k.len())));
    let Startup::Ready(session) = opennotes_app::start(&paths, &keys).expect("restart") else {
        panic!("not ready")
    };
    println!(
        "reopened with key from keyring, notes: {}",
        session.store.counts().unwrap().all
    );
}
