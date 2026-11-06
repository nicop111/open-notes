//! The host side of LAN sync (spec/SYNC.md, "The host side"): answers a client's pull, push and
//! blob requests from local storage, like the server does from its database. The host's
//! revision of a record is its local `revision`, its seq the local change counter.

use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::keys::Keyring;
use opennotes_sync::names::{is_valid_record_id, record_type};
use opennotes_sync::protocol::{
    Envelope, MAX_PULL_LIMIT, PullResponse, PushResponse, PushResult, error_code,
};
use opennotes_sync::records::{expires_at, is_deleted, normalize, without_revision};
use opennotes_sync::storage::{LocalRecord, SyncStorage};
use serde_json::Value;

use crate::engine::check_blob;
use crate::{Result, SyncError};

/// About the size at which a pull page ends (as on the server).
const PAGE_BYTES: usize = 8 * 1024 * 1024;

fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn parse(json: &str) -> Result<Value> {
    serde_json::from_str(json).map_err(|e| SyncError::Core(e.into()))
}

/// The local record sealed as the host's current version (`revision` = local revision).
/// `None` for records that expired.
fn seal_local(
    key: &Keyring,
    record_type_name: &str,
    id: &str,
    local: &LocalRecord,
) -> Result<Option<Envelope>> {
    let value = normalize(record_type_name, id, &parse(&local.json)?)?;
    let expires = expires_at(&value);
    if expires.is_some_and(|t| t <= now()) {
        return Ok(None);
    }
    let mut sealed = envelope::seal_snapshot(
        key,
        &SnapshotInput {
            record_type: record_type_name,
            id,
            base_revision: local.revision - 1,
            deleted: is_deleted(&value),
            expires_at: expires,
            record_json: &value.to_string(),
        },
    )?;
    sealed.base_revision = None;
    Ok(Some(sealed))
}

/// `pull`: the current version of every record written after `after` (local change counter).
pub fn pull(
    store: &dyn SyncStorage,
    key: &Keyring,
    after: i64,
    limit: Option<u32>,
) -> Result<PullResponse> {
    let limit = limit.unwrap_or(MAX_PULL_LIMIT).clamp(1, MAX_PULL_LIMIT);
    let changed = store.changed_since(after, limit + 1)?;
    let mut envelopes = Vec::new();
    let mut bytes = 0;
    let mut seq = after;
    let mut more = changed.len() > limit as usize;
    for record in changed.iter().take(limit as usize) {
        if bytes >= PAGE_BYTES {
            more = true;
            break;
        }
        seq = record.local_seq;
        let Some(local) = store.record(&record.record_type, &record.id)? else {
            continue;
        };
        if let Some(mut sealed) = seal_local(key, &record.record_type, &record.id, &local)? {
            sealed.server_seq = Some(record.local_seq);
            bytes += sealed.ciphertext.len();
            envelopes.push(sealed);
        }
    }
    Ok(PullResponse {
        envelopes,
        seq,
        more,
        key_version: key.current_version(),
    })
}

/// `push`: compare-and-swap against the local revision; accepted records are written as
/// ordinary local changes (still dirty towards the server and this device's own hosts).
pub fn push(
    store: &mut dyn SyncStorage,
    key: &Keyring,
    envelopes: Vec<Envelope>,
) -> Result<PushResponse> {
    let mut results = Vec::with_capacity(envelopes.len());
    for envelope in envelopes {
        results.push(push_one(store, key, &envelope)?);
    }
    Ok(PushResponse {
        results,
        seq: store.local_seq()?,
    })
}

fn rejected(error: &str, message: impl Into<String>) -> PushResult {
    PushResult::Rejected {
        error: error.into(),
        message: message.into(),
    }
}

fn conflict(
    store: &dyn SyncStorage,
    key: &Keyring,
    record_type_name: &str,
    id: &str,
) -> Result<PushResult> {
    let current = match store.record(record_type_name, id)? {
        Some(local) => seal_local(key, record_type_name, id, &local)?,
        None => None,
    };
    Ok(PushResult::Conflict { current })
}

fn push_one(store: &mut dyn SyncStorage, key: &Keyring, envelope: &Envelope) -> Result<PushResult> {
    let t = envelope.record_type.as_str();
    let id = envelope.id.as_str();
    if !record_type::ALL.contains(&t) || envelope.kind != "snapshot" {
        return Ok(rejected(
            error_code::UNSUPPORTED,
            format!("{t} {} can't be stored on this device", envelope.kind),
        ));
    }
    if !is_valid_record_id(id) {
        return Ok(rejected(error_code::BAD_REQUEST, "invalid id"));
    }
    let base = envelope.base_revision.unwrap_or(0);
    if envelope.revision != base + 1 {
        return Ok(rejected(
            error_code::BAD_REQUEST,
            "revision must be baseRevision + 1",
        ));
    }
    if envelope.key_version < key.current_version() {
        return Ok(rejected(error_code::STALE_KEY, "sealed with an older key"));
    }
    let current = store.record(t, id)?.map(|r| r.revision);
    if current.unwrap_or(0) != base {
        return conflict(store, key, t, id);
    }
    let json = match envelope::open_envelope(key, envelope) {
        Ok(json) => json,
        Err(e) => return Ok(rejected(error_code::BAD_REQUEST, e.to_string())),
    };
    let value = match parse(&json).and_then(|v| Ok(normalize(t, id, &v)?)) {
        Ok(value) => value,
        Err(e) => return Ok(rejected(error_code::BAD_REQUEST, e.to_string())),
    };
    if let Some(local) = store.record(t, id)?
        && local.revision == base
        && normalize(t, id, &parse(&local.json)?)
            .is_ok_and(|v| without_revision(&v) == without_revision(&value))
    {
        // Already here (e.g. it came over the server too): no write, so the record doesn't
        // become dirty again; the client learns that its version is this revision.
        return Ok(PushResult::Ok {
            revision: base,
            server_seq: store.local_seq()?,
        });
    }
    if !store.write_record(t, &value.to_string(), current, false)? {
        // Changed locally in between.
        return conflict(store, key, t, id);
    }
    // The client uploads its change to the server itself; this device waits a moment.
    crate::upload_wait::received(store, t, id, envelope.revision, &value, now())?;
    Ok(PushResult::Ok {
        revision: envelope.revision,
        server_seq: store.local_seq()?,
    })
}

/// `blobGet`: the blob sealed with the current key, `None` if the bytes are not on this device.
pub fn get_blob(store: &dyn SyncStorage, key: &Keyring, id: &str) -> Result<Option<Vec<u8>>> {
    match store.attachment_bytes(id)? {
        Some(bytes) => Ok(Some(envelope::seal_blob(key, id, &bytes)?)),
        None => Ok(None),
    }
}

/// `blobPut`: decrypts, checks against the record if it is already here, stores the bytes.
pub fn put_blob(store: &mut dyn SyncStorage, key: &Keyring, id: &str, blob: &[u8]) -> Result<()> {
    if !is_valid_record_id(id) {
        return Err(SyncError::Core(opennotes_core::Error::InvalidData(
            "invalid blob id".into(),
        )));
    }
    let bytes = envelope::open_blob(key, id, blob)?;
    for t in [record_type::ATTACHMENT, record_type::CLIP] {
        check_blob(store, t, id, &bytes)?;
    }
    store.put_attachment_bytes(id, &bytes)?;
    Ok(())
}
