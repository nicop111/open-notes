//! Record JSON as exchanged by sync (FORMAT.md, "Records").

use opennotes_core::records::{Attachment, Clip, Folder, Note, Settings, SmartFolder};
use serde_json::Value;

use crate::names::record_type;
use crate::{Error, Result};

/// Decodes a record into this version's typed model and encodes it again, so JSON from other
/// devices is compared and stored in one canonical shape. Checks that the record's id is `id`.
pub fn normalize(record_type_name: &str, id: &str, value: &Value) -> Result<Value> {
    fn roundtrip<T: serde::de::DeserializeOwned + serde::Serialize>(
        value: &Value,
    ) -> Result<Value> {
        let record: T = serde_json::from_value(value.clone())?;
        Ok(serde_json::to_value(record)?)
    }
    let normalized = match record_type_name {
        record_type::FOLDER => roundtrip::<Folder>(value)?,
        record_type::NOTE => roundtrip::<Note>(value)?,
        record_type::ATTACHMENT => roundtrip::<Attachment>(value)?,
        record_type::SMART_FOLDER => roundtrip::<SmartFolder>(value)?,
        record_type::CLIP => roundtrip::<Clip>(value)?,
        record_type::SETTINGS => roundtrip::<Settings>(value)?,
        other => return Err(Error::Unsupported(format!("record type '{other}'"))),
    };
    if normalized.get("id").and_then(Value::as_str) != Some(id) {
        return Err(Error::InvalidData(
            "record id does not match its envelope".into(),
        ));
    }
    Ok(normalized)
}

/// The record without its local `revision` (which means nothing to other devices).
pub fn without_revision(value: &Value) -> Value {
    let mut value = value.clone();
    if let Value::Object(map) = &mut value {
        map.remove("revision");
    }
    value
}

/// The record's `expiresAt` (clips), copied to the envelope for the server.
pub fn expires_at(value: &Value) -> Option<i64> {
    value.get("expiresAt").and_then(Value::as_i64)
}

/// Whether the record JSON is a tombstone (`deletedAt` set).
pub fn is_deleted(value: &Value) -> bool {
    value.get("deletedAt").is_some_and(|v| !v.is_null())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn normalizes_and_checks_ids() {
        let folder =
            json!({"id": "f", "name": "Work", "createdAt": 1, "updatedAt": 2, "future": 1});
        let n = normalize("folder", "f", &folder).unwrap();
        assert_eq!(n["sortOrder"], 0);
        assert!(n.get("future").is_none());
        assert!(normalize("folder", "g", &folder).is_err());
        assert!(normalize("poll", "f", &folder).is_err());
        assert!(!is_deleted(&n));
    }
}
