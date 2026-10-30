//! Runs the shared fixtures in spec/test-vectors. The Rust core is the reference implementation:
//! `UPDATE_VECTORS=1 cargo test --test vectors` rewrites the expected values of the document and
//! record vectors (review the diff – a changed expectation is a format change).

use opennotes_core::{codec, crypto, files, links, markdown, structure};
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

fn update_mode() -> bool {
    std::env::var("UPDATE_VECTORS").is_ok_and(|v| v == "1")
}

fn write_vector(dir: &str, name: &str, vector: &Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/test-vectors")
        .join(dir)
        .join(name);
    std::fs::write(path, serde_json::to_string_pretty(vector).unwrap() + "\n").unwrap();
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
            "attachmentIds": doc.attachment_ids(),
        });
        if update_mode() {
            let mut updated = vector.clone();
            updated["expected"] = actual;
            write_vector("document", &name, &updated);
            continue;
        }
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
    use opennotes_core::records::{
        Attachment, BackupManifest, Clip, Folder, Note, Settings, SmartFolder,
    };
    fn round_trip<T: serde::de::DeserializeOwned + serde::Serialize>(input: &Value) -> Value {
        let record: T = codec::decode(&input.to_string()).unwrap();
        serde_json::from_str(&codec::encode(&record).unwrap()).unwrap()
    }
    for (name, mut vector) in vectors("records") {
        let kind = vector["type"].as_str().unwrap().to_owned();
        for (i, case) in vector["cases"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .enumerate()
        {
            let input = &case["input"];
            let actual = match kind.as_str() {
                "folder" => round_trip::<Folder>(input),
                "note" => round_trip::<Note>(input),
                "attachment" => round_trip::<Attachment>(input),
                "smartFolder" => round_trip::<SmartFolder>(input),
                "clip" => round_trip::<Clip>(input),
                "settings" => round_trip::<Settings>(input),
                "manifest" => round_trip::<BackupManifest>(input),
                other => panic!("unknown record type {other}"),
            };
            let mut expected = json!({ "encoded": actual });
            if kind == "settings" {
                // The effective clip lifetime: default applied, clamped.
                let settings: Settings = codec::decode(&input.to_string()).unwrap();
                expected["clipLifetimeMinutes"] = json!(settings.clip_lifetime_minutes());
            }
            if update_mode() {
                case["expected"] = expected;
            } else {
                assert_eq!(expected, case["expected"], "{name} case {i}");
            }
        }
        if update_mode() {
            write_vector("records", &name, &vector);
        }
    }
}

#[test]
fn file_vectors() {
    let mut vector = vectors("files").remove(0).1;
    assert_eq!(vector["maxFileBytes"], json!(files::MAX_FILE_BYTES));
    assert_eq!(vector["textPreviewBytes"], json!(files::TEXT_PREVIEW_BYTES));
    assert_eq!(
        vector["previewDownloadBytes"],
        json!(files::PREVIEW_DOWNLOAD_BYTES)
    );
    for case in vector["types"].as_array_mut().unwrap() {
        let is_text = files::is_text_file(
            case["mimeType"].as_str().unwrap(),
            case["fileName"].as_str().unwrap(),
        );
        if update_mode() {
            case["isText"] = json!(is_text);
        } else {
            assert_eq!(json!(is_text), case["isText"], "{case}");
        }
    }
    for case in vector["contents"].as_array_mut().unwrap() {
        let text = files::text_preview(&hex(&case["hex"])).map(|p| p.text);
        if update_mode() {
            case["text"] = json!(text);
        } else {
            assert_eq!(json!(text), case["text"], "{case}");
        }
    }
    for case in vector["previewDownloads"].as_array_mut().unwrap() {
        let downloads = files::downloads_for_preview(
            case["mimeType"].as_str().unwrap(),
            case["fileName"].as_str().unwrap(),
            case["byteSize"].as_u64().unwrap(),
        );
        if update_mode() {
            case["downloads"] = json!(downloads);
        } else {
            assert_eq!(json!(downloads), case["downloads"], "{case}");
        }
    }
    if update_mode() {
        write_vector("files", "text.json", &vector);
    }
}

#[test]
fn link_vectors() {
    let mut detect = vectors("links")
        .into_iter()
        .find(|(n, _)| n == "detect.json")
        .unwrap()
        .1;
    for case in detect["cases"].as_array_mut().unwrap() {
        let found: Vec<Value> = links::detect_links(case["text"].as_str().unwrap())
            .into_iter()
            .map(|l| json!({ "start": l.start, "end": l.end, "url": l.url }))
            .collect();
        if update_mode() {
            case["links"] = json!(found);
        } else {
            assert_eq!(json!(found), case["links"], "{}", case["text"]);
        }
    }
    let mut clean = vectors("links")
        .into_iter()
        .find(|(n, _)| n == "clean.json")
        .unwrap()
        .1;
    for case in clean["urls"].as_array_mut().unwrap() {
        let cleaned = links::clean_url(case["url"].as_str().unwrap());
        if update_mode() {
            case["cleaned"] = json!(cleaned);
        } else {
            assert_eq!(json!(cleaned), case["cleaned"], "{}", case["url"]);
        }
    }
    for case in clean["texts"].as_array_mut().unwrap() {
        let cleaned = links::clean_links_in_text(case["text"].as_str().unwrap());
        if update_mode() {
            case["cleanedText"] = json!(cleaned);
        } else {
            assert_eq!(json!(cleaned), case["cleanedText"], "{}", case["text"]);
        }
    }
    if update_mode() {
        write_vector("links", "detect.json", &detect);
        write_vector("links", "clean.json", &clean);
    }
}

#[test]
fn list_move_vectors() {
    use opennotes_core::{Block, BlockStyle, RichText, TextBlock};
    for (name, mut vector) in vectors("editing") {
        for case in vector["cases"].as_array_mut().unwrap() {
            let blocks: Vec<Block> = case["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| {
                    let style: BlockStyle = serde_json::from_value(b[0].clone()).unwrap();
                    let mut text = TextBlock::new(style, RichText::default());
                    text.indent = b[1].as_i64().unwrap() as i32;
                    Block::Text(text)
                })
                .collect();
            for query in case["queries"].as_array_mut().unwrap() {
                let index = query["index"].as_u64().unwrap() as usize;
                let up = query["up"].as_bool().unwrap();
                let actual = match structure::list_item_move(&blocks, index, up) {
                    Some(m) => json!({ "start": m.start, "end": m.end, "to": m.to }),
                    None => Value::Null,
                };
                if update_mode() {
                    query["expected"] = actual;
                } else {
                    assert_eq!(actual, query["expected"], "{name}: {query}");
                }
            }
        }
        if update_mode() {
            write_vector("editing", &name, &vector);
        }
    }
}

#[test]
fn imaging_vectors() {
    use opennotes_core::imaging::{self, Corners};
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let corners = |v: &Value| -> Corners { serde_json::from_value(v.clone()).unwrap() };
    for (name, mut vector) in vectors("imaging") {
        for case in vector["cases"].as_array_mut().unwrap() {
            let c = corners(&case["corners"]);
            let (w, h) = imaging::crop_output_size(&c);
            let map = imaging::QuadMap::new(&c);
            let points: Vec<Value> = case["points"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| {
                    let (x, y) = map
                        .unwrap()
                        .map(p[0].as_f64().unwrap(), p[1].as_f64().unwrap());
                    json!([round(x), round(y)])
                })
                .collect();
            let actual = json!({
                "size": [w, h],
                "valid": imaging::valid_corners(&c),
                "rectangle": imaging::is_rectangle(&c),
                "points": points,
            });
            if update_mode() {
                case["expected"] = actual;
            } else {
                assert_eq!(actual, case["expected"], "{name}: {}", case["corners"]);
            }
        }
        for case in vector["pixels"].as_array_mut().unwrap() {
            let source = &case["source"];
            let (w, h) = (
                source["width"].as_u64().unwrap() as u32,
                source["height"].as_u64().unwrap() as u32,
            );
            let rgba: Vec<u8> = serde_json::from_value(source["rgba"].clone()).unwrap();
            let (out, ow, oh) =
                imaging::warp_rgba(&rgba, w, h, w as usize * 4, &corners(&case["corners"]))
                    .unwrap();
            let actual = json!({ "width": ow, "height": oh, "rgba": out });
            if update_mode() {
                case["expected"] = actual;
            } else {
                assert_eq!(actual, case["expected"], "{name}: {}", case["corners"]);
            }
        }
        if update_mode() {
            write_vector("imaging", &name, &vector);
        }
    }
}

#[test]
fn line_display_vectors() {
    use opennotes_core::Block;
    use structure::LineDisplay;
    for (name, mut vector) in vectors("display") {
        for case in vector["cases"].as_array_mut().unwrap() {
            let block: Block = codec::decode(&case["block"].to_string()).unwrap();
            let text = block.as_text().unwrap();
            let actual = match structure::line_display(text.style, &text.content) {
                LineDisplay::Normal => "normal",
                LineDisplay::Code => "code",
                LineDisplay::Formula => "formula",
            };
            if update_mode() {
                case["expected"] = json!(actual);
            } else {
                assert_eq!(json!(actual), case["expected"], "{name}: {}", case["name"]);
            }
        }
        if update_mode() {
            write_vector("display", &name, &vector);
        }
    }
}
