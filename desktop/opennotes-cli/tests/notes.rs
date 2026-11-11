//! The agent operations and the MCP server on a real (encrypted, temporary) store.

use std::cell::RefCell;

use opennotes_app::opennotes_store::Store;
use opennotes_app::{AppPaths, KeyStore, Session, Startup};
use opennotes_cli::{Error, Notes, iso, mcp};
use serde_json::{Value, json};
use zeroize::Zeroizing;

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

fn session(name: &str) -> Session {
    let dir = std::env::temp_dir().join(format!("opennotes-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = MemoryKeys(RefCell::new(None));
    match opennotes_app::start(&AppPaths::in_dir(&dir), &keys).unwrap() {
        Startup::Ready(session) => session,
        Startup::KeyLost => unreachable!(),
    }
}

fn seed(store: &mut Store) {
    let work = store.create_folder("Work", None).unwrap();
    store.create_folder("Projects", Some(&work.id)).unwrap();
    let mut notes = Notes::new(store, false);
    notes
        .create(
            "Milk\n- [ ] eggs\n- [x] milk powder",
            Some("Groceries"),
            None,
        )
        .unwrap();
    notes
        .create(
            "# Roadmap\nShip the milk feature",
            None,
            Some("Work/Projects"),
        )
        .unwrap();
}

#[test]
fn read_write_and_lookup() {
    let mut session = session("ops");
    seed(&mut session.store);
    let mut notes = Notes::new(&mut session.store, false);

    let groceries = notes.read("groc").unwrap();
    assert_eq!(groceries["title"], "Groceries");
    assert_eq!(groceries["folder"], "Notes");
    assert_eq!(groceries["checklist"], "1/2");
    assert_eq!(
        groceries["markdown"],
        "# Groceries\n\nMilk\n\n- [ ] eggs\n- [x] milk powder\n"
    );
    let roadmap = notes.read("Roadmap").unwrap();
    assert_eq!(roadmap["folder"], "Work / Projects");

    let found = notes.search("milk").unwrap();
    let hits = found["notes"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    let g = hits.iter().find(|n| n["title"] == "Groceries").unwrap();
    assert_eq!(g["matches"], 2);

    notes.append("Groceries", "- [ ] bread").unwrap();
    let after = notes.read("Groceries").unwrap();
    assert!(
        after["markdown"]
            .as_str()
            .unwrap()
            .ends_with("- [ ] bread\n")
    );
    assert_eq!(after["checklist"], "1/3");

    let listed = notes.list(Some("Work"), None).unwrap();
    assert_eq!(listed["notes"].as_array().unwrap().len(), 1);
    let folders = notes.folders().unwrap();
    let paths: Vec<&str> = folders["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["path"].as_str().unwrap())
        .collect();
    assert_eq!(paths, ["Notes", "Work", "Work / Projects"]);

    notes.replace("Roadmap", "Roadmap\nDone").unwrap();
    assert_eq!(
        notes.read("roadmap").unwrap()["markdown"],
        "# Roadmap\n\nDone\n"
    );

    notes.add_clip("door code 4711").unwrap();
    let found = notes.search("door").unwrap();
    assert_eq!(found["clips"][0]["snippet"], "⟦door⟧ code 4711");

    assert!(matches!(notes.read("nothing"), Err(Error::NotFound(_))));
    notes.create("Groceries 2", None, None).unwrap();
    assert!(matches!(notes.read("Groc"), Err(Error::Ambiguous(_))));
    // An exact title wins over prefixes.
    assert_eq!(notes.read("groceries").unwrap()["title"], "Groceries");

    notes.trash("Roadmap").unwrap();
    assert!(matches!(notes.read("Roadmap"), Err(Error::NotFound(_))));
}

#[test]
fn read_only_refuses_writes() {
    let mut session = session("ro");
    seed(&mut session.store);
    let mut notes = Notes::new(&mut session.store, true);
    assert!(notes.read("Groceries").is_ok());
    assert!(matches!(
        notes.append("Groceries", "x"),
        Err(Error::ReadOnly)
    ));
    assert!(matches!(
        notes.create("x", None, None),
        Err(Error::ReadOnly)
    ));
    assert!(matches!(notes.trash("Groceries"), Err(Error::ReadOnly)));
}

#[test]
fn mcp_protocol() {
    let mut session = session("mcp");
    seed(&mut session.store);
    let store = &mut session.store;
    let init = mcp::handle(
        &json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-03-26","capabilities":{},"clientInfo":{"name":"t","version":"1"}}}),
        false,
        store,
    )
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2025-03-26");
    assert!(
        mcp::handle(
            &json!({"jsonrpc":"2.0","method":"notifications/initialized"}),
            false,
            store
        )
        .is_none()
    );

    let names = |read_only: bool, store: &mut Store| -> Vec<String> {
        let list = mcp::handle(
            &json!({"jsonrpc":"2.0","id":2,"method":"tools/list"}),
            read_only,
            store,
        )
        .unwrap();
        list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap().to_owned())
            .collect()
    };
    assert!(names(false, store).contains(&"append_to_note".to_owned()));
    assert!(!names(true, store).contains(&"append_to_note".to_owned()));

    let call = |name: &str, args: Value, store: &mut Store| -> Value {
        mcp::handle(
            &json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":name,"arguments":args}}),
            false,
            store,
        )
        .unwrap()["result"]
            .clone()
    };
    let created = call(
        "create_note",
        json!({"markdown":"Plan\n- [ ] a", "folder":"Work"}),
        store,
    );
    assert_eq!(created["isError"], false);
    assert_eq!(created["structuredContent"]["folder"], "Work");
    let read = call("read_note", json!({"note":"Plan"}), store);
    assert_eq!(read["structuredContent"]["markdown"], "# Plan\n\n- [ ] a\n");
    let missing = call("read_note", json!({}), store);
    assert_eq!(missing["isError"], true);

    let unknown = mcp::handle(
        &json!({"jsonrpc":"2.0","id":4,"method":"nope"}),
        false,
        store,
    )
    .unwrap();
    assert_eq!(unknown["error"]["code"], -32601);
}

#[test]
fn iso_dates() {
    assert_eq!(iso(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso(1_794_427_200_000), "2026-11-11T20:00:00Z");
}
