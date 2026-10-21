//! Runs spec/test-vectors/sync. Key derivation and envelopes come from the independent Python
//! generator; `UPDATE_VECTORS=1 cargo test -p opennotes-sync --test vectors` rewrites only the
//! expected values of merge.json (review the diff – a changed expectation is a protocol change).

use opennotes_core::NoteDocument;
use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::keys::{self, KdfParams, WrappedAccountKey};
use opennotes_sync::merge;
use opennotes_sync::protocol::Envelope;
use serde_json::Value;
use std::path::PathBuf;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/test-vectors/sync")
        .join(name)
}

fn load(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path(name)).unwrap()).unwrap()
}

fn hex(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap()).unwrap()
}

#[test]
fn key_derivation() {
    for case in load("key-derivation.json")["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let password = case["password"].as_str().unwrap();
        let wrapped: WrappedAccountKey = serde_json::from_value(case["key"].clone()).unwrap();
        let master =
            keys::master_key(password, &wrapped.salt_bytes().unwrap(), &wrapped.params()).unwrap();
        assert_eq!(master.to_vec(), hex(&case["masterKey"]), "{name}: master");
        let derived = keys::split_master_key(&master);
        assert_eq!(
            derived.wrapping_key.to_vec(),
            hex(&case["wrappingKey"]),
            "{name}"
        );
        assert_eq!(derived.auth_key.to_vec(), hex(&case["authKey"]), "{name}");
        let (account_key, _) = keys::unwrap_account_key(&wrapped, password).unwrap();
        assert_eq!(account_key.to_vec(), hex(&case["accountKey"]), "{name}");
        // Re-encoding keeps the exact shape (no hint, camelCase, memoryKiB).
        assert_eq!(
            serde_json::to_value(&wrapped).unwrap(),
            case["key"],
            "{name}"
        );
        // Our own wrapping round-trips too.
        let params = KdfParams {
            memory_kib: 64,
            passes: 1,
            parallelism: 1,
        };
        let (rewrapped, _) = keys::wrap_account_key(&account_key, password, &params).unwrap();
        assert_eq!(
            keys::unwrap_account_key(&rewrapped, password)
                .unwrap()
                .0
                .to_vec(),
            hex(&case["accountKey"])
        );
    }
}

#[test]
fn envelopes() {
    let vector = load("envelopes.json");
    let key = hex(&vector["accountKey"]);
    for case in vector["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (record_type, id, kind) = (
            case["type"].as_str().unwrap(),
            case["id"].as_str().unwrap(),
            case["kind"].as_str().unwrap(),
        );
        let revision = case["revision"].as_i64().unwrap();
        assert_eq!(
            envelope::associated_data(record_type, id, kind, revision),
            hex(&case["associatedData"]),
            "{name}: aad"
        );
        let received = Envelope {
            record_type: record_type.into(),
            id: id.into(),
            kind: kind.into(),
            revision,
            base_revision: None,
            server_seq: Some(1),
            deleted: false,
            expires_at: None,
            ciphertext: case["ciphertext"].as_str().unwrap().into(),
        };
        let json = envelope::open_envelope(&key, &received).unwrap();
        let payload = hex(&case["payload"]);
        assert_eq!(payload[0], envelope::ENCODING_JSON);
        assert_eq!(json.as_bytes(), &payload[1..], "{name}: payload");
        assert_eq!(
            serde_json::from_str::<Value>(&json).unwrap(),
            case["record"]
        );
        let wrong_revision = Envelope {
            revision: revision + 1,
            ..received.clone()
        };
        assert!(
            envelope::open_envelope(&key, &wrong_revision).is_err(),
            "{name}"
        );
        // Sealing with the same nonce reproduces the vector.
        let sealed = envelope::seal_snapshot_with_nonce(
            &key,
            &hex(&case["nonce"]),
            &SnapshotInput {
                record_type,
                id,
                base_revision: revision - 1,
                deleted: false,
                expires_at: None,
                record_json: &json,
            },
        )
        .unwrap();
        assert_eq!(sealed.ciphertext, received.ciphertext, "{name}: seal");
    }
    for case in vector["blobs"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        assert_eq!(
            envelope::blob_associated_data(id),
            hex(&case["associatedData"])
        );
        assert_eq!(
            envelope::open_blob(&key, id, &hex(&case["blob"])).unwrap(),
            hex(&case["bytes"])
        );
    }
}

#[test]
fn merges() {
    let mut vector = load("merge.json");
    let update = std::env::var("UPDATE_VECTORS").is_ok_and(|v| v == "1");
    let doc = |v: &Value| -> NoteDocument { serde_json::from_value(v.clone()).unwrap() };
    for case in vector["documents"].as_array_mut().unwrap() {
        let base = (!case["base"].is_null()).then(|| doc(&case["base"]));
        let merged =
            merge::merge_documents(base.as_ref(), &doc(&case["local"]), &doc(&case["remote"]));
        let actual = serde_json::to_value(merged).unwrap();
        if update {
            case["expected"] = actual;
        } else {
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
    for case in vector["records"].as_array_mut().unwrap() {
        let base = (!case["base"].is_null()).then(|| case["base"].clone());
        let actual = merge::merge_records(
            case["type"].as_str().unwrap(),
            base.as_ref(),
            &case["local"],
            &case["remote"],
        );
        if update {
            case["expected"] = actual;
        } else {
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
    if update {
        std::fs::write(
            path("merge.json"),
            serde_json::to_string_pretty(&vector).unwrap() + "\n",
        )
        .unwrap();
    }
}
