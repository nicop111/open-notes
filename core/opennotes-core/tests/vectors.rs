//! Runs the shared fixtures in spec/test-vectors.

use opennotes_core::{codec, crypto, markdown, structure};
use serde_json::{Value, json};
use std::path::PathBuf;

fn vectors(dir: &str) -> Vec<(String, Value)> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/test-vectors")
        .join(dir);
    let mut files: Vec<_> = std::fs::read_dir(&path)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|p| {
            (
                p.file_name().unwrap().to_string_lossy().into_owned(),
                serde_json::from_str(&std::fs::read_to_string(&p).unwrap()).unwrap(),
            )
        })
        .collect()
}

fn hex(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap()).unwrap()
}

#[test]
fn document_vectors() {
    for (name, vector) in vectors("document") {
        let doc = codec::decode_document(&vector["input"].to_string()).unwrap();
        let mut tags = doc.tags();
        tags.sort();
        let mut mentions = doc.mentions();
        mentions.sort();
        let (done, total) = doc.checklist_progress();
        let actual = json!({
            "encoded": serde_json::from_str::<Value>(&codec::encode_document(&doc).unwrap()).unwrap(),
            "title": doc.title(),
            "plainText": doc.plain_text(),
            "preview": doc.preview_text(200),
            "tags": tags,
            "mentions": mentions,
            "checklist": {"done": done, "total": total},
            "numbering": structure::list_numbers(&doc.blocks),
            "hidden": structure::hidden_by_collapse(&doc.blocks),
            "markdown": markdown::export_markdown(&doc, |_| None),
        });
        for (key, expected) in vector["expected"].as_object().unwrap() {
            assert_eq!(&actual[key], expected, "{name}: {key}");
        }
    }
}

#[test]
fn crypto_vectors() {
    for (_, file) in vectors("crypto") {
        for case in file["cases"].as_array().unwrap() {
            if let Some(blob) = case.get("blob") {
                let (key, nonce, plain) = (
                    hex(&case["key"]),
                    hex(&case["nonce"]),
                    hex(&case["plaintext"]),
                );
                assert_eq!(
                    crypto::encrypt_with_nonce(&key, &nonce, &plain, &[]).unwrap(),
                    hex(blob)
                );
                assert_eq!(crypto::decrypt(&key, &hex(blob), &[]).unwrap(), plain);
            } else {
                let wrapped: crypto::PasswordWrappedKey =
                    serde_json::from_value(case["key"].clone()).unwrap();
                let password = case["password"].as_str().unwrap();
                let data_key = crypto::unwrap_key_with_password(&wrapped, password).unwrap();
                assert_eq!(*data_key, hex(&case["dataKey"]), "{}", case["name"]);
            }
        }
    }
}

#[test]
fn record_vectors() {
    use opennotes_core::records::{Attachment, BackupManifest, Folder, Note, SmartFolder};
    fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(input: &Value) -> Value {
        let record: T = codec::decode(&input.to_string()).unwrap();
        serde_json::from_str(&codec::encode(&record).unwrap()).unwrap()
    }
    for (name, vector) in vectors("records") {
        for (i, case) in vector["cases"].as_array().unwrap().iter().enumerate() {
            let input = &case["input"];
            let actual = match vector["type"].as_str().unwrap() {
                "folder" => round_trip::<Folder>(input),
                "note" => round_trip::<Note>(input),
                "attachment" => round_trip::<Attachment>(input),
                "smartFolder" => round_trip::<SmartFolder>(input),
                "manifest" => round_trip::<BackupManifest>(input),
                other => panic!("unknown record type {other}"),
            };
            assert_eq!(actual, case["expected"]["encoded"], "{name} case {i}");
        }
    }
}
