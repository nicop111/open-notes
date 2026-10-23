//! WebAssembly bindings of `opennotes-core` for the web client.
//!
//! Documents and records are passed as plain JavaScript objects in exactly the JSON shape of
//! spec/FORMAT.md, binary data as `Uint8Array`. Errors are thrown as `Error` objects whose
//! message starts with the error kind (`InvalidData:`, `WrongKeyOrCorrupted`, …).

use std::io::Cursor;

use js_sys::{Map, Uint8Array};
use opennotes_core::backup::{self, BackupContents};
use opennotes_core::records::{Attachment, BackupManifest, Folder, Note, SmartFolder};
use opennotes_core::smart_filter::{FilterCandidate, SmartFilter};
use opennotes_core::{Error, NoteDocument, codec, crypto, derived, markdown, structure};
use serde::{Deserialize, Serialize};
use wasm_bindgen::prelude::*;

type JsResult<T> = Result<T, JsError>;

fn js_error(e: Error) -> JsError {
    let kind = match &e {
        Error::InvalidData(_) => "InvalidData",
        Error::WrongKeyOrCorrupted => "WrongKeyOrCorrupted",
        Error::PasswordRequired => "PasswordRequired",
        Error::Unsupported(_) => "Unsupported",
        Error::Io(_) => "Io",
    };
    JsError::new(&format!("{kind}: {e}"))
}

fn from_js<T: for<'de> Deserialize<'de>>(value: JsValue) -> JsResult<T> {
    serde_wasm_bindgen::from_value(value).map_err(|e| js_error(Error::InvalidData(e.to_string())))
}

fn to_js<T: Serialize + ?Sized>(value: &T) -> JsResult<JsValue> {
    value
        .serialize(&serde_wasm_bindgen::Serializer::json_compatible())
        .map_err(|e| JsError::new(&e.to_string()))
}

fn document(value: JsValue) -> JsResult<NoteDocument> {
    from_js(value)
}

#[wasm_bindgen(js_name = newId)]
pub fn new_id() -> String {
    opennotes_core::new_id()
}

/// Parses document JSON (blank → a new empty note) into a document object.
#[wasm_bindgen(js_name = decodeDocument)]
pub fn decode_document(json: &str) -> JsResult<JsValue> {
    to_js(&codec::decode_document(json).map_err(js_error)?)
}

/// Writes a document object as canonical JSON (all fields, unknown blocks preserved).
#[wasm_bindgen(js_name = encodeDocument)]
pub fn encode_document(doc: JsValue) -> JsResult<String> {
    codec::encode_document(&document(doc)?).map_err(js_error)
}

/// Canonical form of a document object: defaults filled in, unknown spans dropped, spans
/// normalized. Use before saving.
#[wasm_bindgen(js_name = normalizeDocument)]
pub fn normalize_document(doc: JsValue) -> JsResult<JsValue> {
    to_js(&document(doc)?.normalized())
}

#[wasm_bindgen(js_name = emptyNoteDocument)]
pub fn empty_note_document() -> JsResult<JsValue> {
    to_js(&NoteDocument::empty_note())
}

#[wasm_bindgen(js_name = documentFromPlainText)]
pub fn document_from_plain_text(text: &str) -> JsResult<JsValue> {
    to_js(&NoteDocument::from_plain_text(text))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DocumentInfo {
    title: String,
    preview: String,
    plain_text: String,
    tags: Vec<String>,
    mentions: Vec<String>,
    linked_note_ids: Vec<String>,
    attachment_ids: Vec<String>,
    checklist_done: u32,
    checklist_total: u32,
    is_empty: bool,
}

/// Title, preview, search text, tags, mentions, links, checklist progress.
#[wasm_bindgen(js_name = documentInfo)]
pub fn document_info(doc: JsValue, preview_length: Option<u32>) -> JsResult<JsValue> {
    let d = document(doc)?;
    let (checklist_done, checklist_total) = d.checklist_progress();
    to_js(&DocumentInfo {
        title: d.title(),
        preview: d.preview_text(preview_length.map_or(derived::PREVIEW_LENGTH, |l| l as usize)),
        plain_text: d.plain_text(),
        tags: d.tags(),
        mentions: d.mentions(),
        linked_note_ids: d.linked_note_ids(),
        attachment_ids: d.attachment_ids(),
        checklist_done,
        checklist_total,
        is_empty: d.is_empty(),
    })
}

#[wasm_bindgen(js_name = extractTags)]
pub fn extract_tags(text: &str) -> Vec<String> {
    derived::extract_tags(text)
}

/// Web addresses in `text`: `[{ start, end, url }]` with UTF-16 offsets.
#[wasm_bindgen(js_name = detectLinks)]
pub fn detect_links(text: &str) -> JsResult<JsValue> {
    #[derive(serde::Serialize)]
    struct Link {
        start: usize,
        end: usize,
        url: String,
    }
    let links: Vec<Link> = opennotes_core::links::detect_links(text)
        .into_iter()
        .map(|l| Link {
            start: l.start,
            end: l.end,
            url: l.url,
        })
        .collect();
    to_js(&links)
}

/// The address without tracking parameters ("Cleanup links").
#[wasm_bindgen(js_name = cleanUrl)]
pub fn clean_url(url: &str) -> String {
    opennotes_core::links::clean_url(url)
}

/// `text` with every address in it cleaned (for pasting).
#[wasm_bindgen(js_name = cleanLinksInText)]
pub fn clean_links_in_text(text: &str) -> String {
    opennotes_core::links::clean_links_in_text(text)
}

/// Number per block for `numbered` paragraphs, `null` otherwise.
#[wasm_bindgen(js_name = listNumbers)]
pub fn list_numbers(doc: JsValue) -> JsResult<JsValue> {
    to_js(&structure::list_numbers(&document(doc)?.blocks))
}

#[wasm_bindgen(js_name = hiddenByCollapse)]
pub fn hidden_by_collapse(doc: JsValue) -> JsResult<JsValue> {
    to_js(&structure::hidden_by_collapse(&document(doc)?.blocks))
}

#[wasm_bindgen(js_name = numberLabel)]
pub fn number_label(number: u32, indent: i32) -> String {
    structure::number_label(number, indent)
}

/// `{ prefixLength, style }` if the text starts with a Markdown-like shortcut, else `undefined`.
#[wasm_bindgen(js_name = matchMarkdownShortcut)]
pub fn match_markdown_shortcut(text: &str) -> JsResult<JsValue> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Match {
        prefix_length: usize,
        style: opennotes_core::BlockStyle,
    }
    match structure::match_markdown_shortcut(text) {
        Some((prefix_length, style)) => to_js(&Match {
            prefix_length,
            style,
        }),
        None => Ok(JsValue::UNDEFINED),
    }
}

/// Markdown export; `attachmentNames` optionally maps attachment ids to file names.
#[wasm_bindgen(js_name = exportMarkdown)]
pub fn export_markdown(doc: JsValue, attachment_names: JsValue) -> JsResult<String> {
    let names: std::collections::HashMap<String, String> =
        if attachment_names.is_undefined() || attachment_names.is_null() {
            Default::default()
        } else {
            from_js(attachment_names)?
        };
    Ok(markdown::export_markdown(&document(doc)?, |id| {
        names.get(id).cloned()
    }))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Candidate {
    #[serde(default)]
    folder_id: Option<String>,
    #[serde(default)]
    tags: Vec<String>,
    created_at: i64,
    updated_at: i64,
    #[serde(default)]
    has_checklist: bool,
    #[serde(default)]
    has_attachments: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    has_mentions: bool,
}

/// Evaluates a smart folder filter (`filter` in FORMAT.md shape) against a note's facts.
#[wasm_bindgen(js_name = smartFilterMatches)]
pub fn smart_filter_matches(filter: JsValue, candidate: JsValue, now: f64) -> JsResult<bool> {
    let filter: SmartFilter = from_js(filter)?;
    let c: Candidate = from_js(candidate)?;
    let candidate = FilterCandidate {
        folder_id: c.folder_id,
        tags: c.tags,
        created_at: c.created_at,
        updated_at: c.updated_at,
        has_checklist: c.has_checklist,
        has_attachments: c.has_attachments,
        pinned: c.pinned,
        has_mentions: c.has_mentions,
    };
    Ok(filter.matches(&candidate, now as i64))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FolderParent {
    id: String,
    #[serde(default)]
    parent_id: Option<String>,
}

fn parents(value: JsValue) -> JsResult<Vec<(String, Option<String>)>> {
    Ok(from_js::<Vec<FolderParent>>(value)?
        .into_iter()
        .map(|p| (p.id, p.parent_id))
        .collect())
}

/// `parents` is a list of `{ id, parentId }`.
#[wasm_bindgen(js_name = folderSubtree)]
pub fn folder_subtree(root_id: &str, parents_list: JsValue) -> JsResult<Vec<String>> {
    Ok(opennotes_core::folders::folder_subtree(
        root_id,
        &parents(parents_list)?,
    ))
}

#[wasm_bindgen(js_name = folderPath)]
pub fn folder_path(
    folder_id: &str,
    parents_list: JsValue,
    below: Option<String>,
) -> JsResult<Vec<String>> {
    Ok(opennotes_core::folders::folder_path(
        folder_id,
        &parents(parents_list)?,
        below.as_deref(),
    ))
}

#[wasm_bindgen(js_name = generateDataKey)]
pub fn generate_data_key() -> Vec<u8> {
    crypto::generate_data_key().to_vec()
}

/// AES-256-GCM: returns `nonce || ciphertext || tag`.
#[wasm_bindgen]
pub fn encrypt(key: &[u8], plaintext: &[u8], aad: Option<Vec<u8>>) -> JsResult<Vec<u8>> {
    crypto::encrypt(key, plaintext, aad.as_deref().unwrap_or_default()).map_err(js_error)
}

#[wasm_bindgen]
pub fn decrypt(key: &[u8], blob: &[u8], aad: Option<Vec<u8>>) -> JsResult<Vec<u8>> {
    crypto::decrypt(key, blob, aad.as_deref().unwrap_or_default()).map_err(js_error)
}

/// Returns the password-wrapped key object (`{ kdf, iterations, salt, wrappedKey, hint? }`).
#[wasm_bindgen(js_name = wrapKeyWithPassword)]
pub fn wrap_key_with_password(
    data_key: &[u8],
    password: &str,
    iterations: Option<u32>,
    hint: Option<String>,
) -> JsResult<JsValue> {
    let wrapped = crypto::wrap_key_with_password(
        data_key,
        password,
        iterations.unwrap_or(crypto::DEFAULT_ITERATIONS),
        hint.as_deref(),
    )
    .map_err(js_error)?;
    to_js(&wrapped)
}

#[wasm_bindgen(js_name = unwrapKeyWithPassword)]
pub fn unwrap_key_with_password(wrapped: JsValue, password: &str) -> JsResult<Vec<u8>> {
    let wrapped: crypto::PasswordWrappedKey = from_js(wrapped)?;
    Ok(crypto::unwrap_key_with_password(&wrapped, password)
        .map_err(js_error)?
        .to_vec())
}

#[wasm_bindgen(js_name = isEncryptedBackup)]
pub fn is_encrypted_backup(bytes: &[u8]) -> bool {
    crypto::is_encrypted_backup(bytes)
}

/// Encrypts a plain backup zip into an `.onbackup` file.
#[wasm_bindgen(js_name = sealBackup)]
pub fn seal_backup(plain_zip: &[u8], data_key: &[u8], wrapped: JsValue) -> JsResult<Vec<u8>> {
    let wrapped: crypto::PasswordWrappedKey = from_js(wrapped)?;
    crypto::seal_backup(plain_zip, data_key, &wrapped).map_err(js_error)
}

/// Decrypts an `.onbackup` file into the plain backup zip.
#[wasm_bindgen(js_name = openBackup)]
pub fn open_backup(bytes: &[u8], password: &str) -> JsResult<Vec<u8>> {
    crypto::open_backup(bytes, password).map_err(js_error)
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ContentsJs {
    manifest: BackupManifest,
    #[serde(default)]
    folders: Vec<Folder>,
    #[serde(default)]
    notes: Vec<Note>,
    #[serde(default)]
    attachments: Vec<Attachment>,
    #[serde(default)]
    smart_folders: Vec<SmartFolder>,
}

/// Builds a backup zip (or `.opennote`, depending on `manifest.format`). `blobs` is a `Map` from
/// attachment id to `Uint8Array`.
#[wasm_bindgen(js_name = writeBackupArchive)]
pub fn write_backup_archive(contents: JsValue, blobs: &Map) -> JsResult<Vec<u8>> {
    let c: ContentsJs = from_js(contents)?;
    let contents = BackupContents {
        manifest: c.manifest,
        folders: c.folders,
        notes: c.notes,
        attachments: c.attachments,
        smart_folders: c.smart_folders,
    };
    let bytes = backup::write_archive(Cursor::new(Vec::new()), &contents, |a| {
        let value = blobs.get(&JsValue::from_str(&a.id));
        Ok(if value.is_undefined() {
            None
        } else {
            Some(Uint8Array::new(&value).to_vec())
        })
    })
    .map_err(js_error)?;
    Ok(bytes.into_inner())
}

/// Reads a backup zip. Returns `{ contents, blobs }` with `blobs` a `Map` of id → `Uint8Array`.
#[wasm_bindgen(js_name = readBackupArchive)]
pub fn read_backup_archive(bytes: &[u8], expected_format: &str) -> JsResult<JsValue> {
    let blobs = Map::new();
    let contents = backup::read_archive(Cursor::new(bytes), expected_format, |id, reader| {
        let mut data = Vec::new();
        reader.read_to_end(&mut data)?;
        blobs.set(&JsValue::from_str(id), &Uint8Array::from(data.as_slice()));
        Ok(())
    })
    .map_err(js_error)?;
    let c = ContentsJs {
        manifest: contents.manifest,
        folders: contents.folders,
        notes: contents.notes,
        attachments: contents.attachments,
        smart_folders: contents.smart_folders,
    };
    let result = js_sys::Object::new();
    js_sys::Reflect::set(&result, &"contents".into(), &to_js(&c)?)
        .map_err(|_| JsError::new("reflect"))?;
    js_sys::Reflect::set(&result, &"blobs".into(), &blobs).map_err(|_| JsError::new("reflect"))?;
    Ok(result.into())
}
