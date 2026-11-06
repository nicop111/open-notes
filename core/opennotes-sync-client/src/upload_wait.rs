//! Changes that arrived from a nearby device wait a moment before this device uploads them to
//! the server (spec/SYNC.md, "Uploads of changes from nearby devices"): the device that made
//! them uploads them itself, usually within that time, and the waiting device then only learns
//! from its next pull that they are there – no second upload, which matters for files.
//!
//! Kept in memory: after a restart a waiting change goes out at once (only costs traffic).

use std::collections::HashMap;
use std::sync::Mutex;

use opennotes_sync::storage::SyncStorage;
use serde_json::Value;

use crate::Result;
use crate::engine::has_blob;

/// The wait for a change without a file.
pub const BASE_WAIT_MS: i64 = 2_000;
/// Plus one second per this many bytes of the file.
pub const BYTES_PER_SECOND: i64 = 2 * 1024 * 1024;
/// The longest wait.
pub const MAX_WAIT_MS: i64 = 20_000;

/// (device id, record type, id) → (local revision written from the LAN, upload not before).
type Waiting = HashMap<(String, String, String), (i64, i64)>;

static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

/// How long a change from a nearby device waits: 2 s, plus 1 s per 2 MB of its file, at most
/// 20 s.
pub fn wait_ms(record_type_name: &str, value: &Value) -> i64 {
    let file = match value.get("file") {
        Some(file) if record_type_name == "clip" => file,
        _ => value,
    };
    let bytes = if has_blob(record_type_name, value) {
        file.get("byteSize")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .max(0)
    } else {
        0
    };
    (BASE_WAIT_MS + bytes * 1000 / BYTES_PER_SECOND).min(MAX_WAIT_MS)
}

fn device(store: &dyn SyncStorage) -> Result<Option<String>> {
    Ok(store.account()?.map(|a| a.device_id))
}

/// A nearby device's version was written here as `revision`, unchanged (not merged with edits
/// of this device).
pub(crate) fn received(
    store: &dyn SyncStorage,
    record_type_name: &str,
    id: &str,
    revision: i64,
    value: &Value,
    now: i64,
) -> Result<()> {
    let Some(device) = device(store)? else {
        return Ok(());
    };
    let mut waiting = WAITING.lock().unwrap_or_else(|p| p.into_inner());
    let waiting = waiting.get_or_insert_with(HashMap::new);
    waiting.retain(|_, (_, until)| *until > now);
    waiting.insert(
        (device, record_type_name.to_owned(), id.to_owned()),
        (revision, now + wait_ms(record_type_name, value)),
    );
    Ok(())
}

/// Until when the upload of `revision` waits, if it is a nearby device's version still within
/// its wait. A newer revision (edited here since) goes out at once.
pub(crate) fn until(
    store: &dyn SyncStorage,
    record_type_name: &str,
    id: &str,
    revision: i64,
    now: i64,
) -> Result<Option<i64>> {
    let Some(device) = device(store)? else {
        return Ok(None);
    };
    let waiting = WAITING.lock().unwrap_or_else(|p| p.into_inner());
    Ok(waiting
        .as_ref()
        .and_then(|w| w.get(&(device, record_type_name.to_owned(), id.to_owned())))
        .filter(|(r, until)| *r == revision && *until > now)
        .map(|(_, until)| *until))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn waits_grow_with_the_file_up_to_20_seconds() {
        assert_eq!(wait_ms("note", &json!({ "title": "x" })), 2_000);
        let mb = 1024 * 1024;
        assert_eq!(wait_ms("attachment", &json!({ "byteSize": 7 * mb })), 5_500);
        assert_eq!(
            wait_ms("attachment", &json!({ "byteSize": 100 * mb })),
            20_000
        );
        assert_eq!(
            wait_ms("clip", &json!({ "file": { "byteSize": 4 * mb } })),
            4_000
        );
        assert_eq!(wait_ms("clip", &json!({ "text": "hi" })), 2_000);
    }
}
