//! JSON encoding of documents and records (spec/FORMAT.md).
//!
//! Readers ignore unknown fields, keep unknown blocks verbatim and drop unknown span types.
//! Writers emit every field including defaults and omit `null` values.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::error::Result;
use crate::model::NoteDocument;

/// Reads a note document. Blank input yields a new empty note (a single title line).
pub fn decode_document(json: &str) -> Result<NoteDocument> {
    if crate::text::is_blank(json) {
        return Ok(NoteDocument::empty_note());
    }
    Ok(serde_json::from_str(json)?)
}

/// Writes a note document as compact JSON.
pub fn encode_document(document: &NoteDocument) -> Result<String> {
    encode(document)
}

/// Reads any record type (folder, note, attachment, smart folder, manifest …) or a list of them.
pub fn decode<T: DeserializeOwned>(json: &str) -> Result<T> {
    Ok(serde_json::from_str(json)?)
}

/// Writes any record type as compact JSON.
pub fn encode<T: Serialize + ?Sized>(value: &T) -> Result<String> {
    Ok(serde_json::to_string(value)?)
}
