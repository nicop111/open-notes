//! One sync pass (spec/SYNC.md, "Client sync engine"): pull and merge, push dirty records with
//! compare-and-swap (blobs first), download missing blobs.

use std::collections::HashSet;

use opennotes_store::{OutgoingRecord, Store};
use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::names::record_type;
use opennotes_sync::protocol::{Envelope, MAX_PUSH_ENVELOPES, PushResult};

use crate::http::HttpClient;
use crate::{Result, SyncError};

/// What a pass did. `changed` lists records written from the server (for refreshing the UI).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SyncReport {
    pub pulled: usize,
    pub pushed: usize,
    pub conflicts: usize,
    pub blobs_uploaded: usize,
    pub blobs_downloaded: usize,
    /// `(type, id)` of records changed by remote versions.
    pub changed: Vec<(String, String)>,
    /// Records the server refused or envelopes that could not be read; sync goes on without them.
    pub problems: Vec<String>,
}

impl SyncReport {
    pub fn changed_notes(&self) -> impl Iterator<Item = &str> {
        self.changed
            .iter()
            .filter(|(t, _)| t == record_type::NOTE)
            .map(|(_, id)| id.as_str())
    }
}

/// Push rounds per pass (conflicts need a second round; more means something keeps failing).
const MAX_PUSH_ROUNDS: usize = 8;

/// Runs one pass for the account stored in `store`.
pub fn sync_once(store: &mut Store) -> Result<SyncReport> {
    let account = store.sync_account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    let key = account.account_key.clone();
    let mut report = SyncReport::default();

    retry_unreadable(store, &key, &mut report)?;
    let mut last_seq = pull_all(store, &client, &key, account.last_seq, &mut report)?;

    let mut refused: HashSet<(String, String)> = HashSet::new();
    for _ in 0..MAX_PUSH_ROUNDS {
        let outgoing: Vec<OutgoingRecord> = store
            .outgoing(MAX_PUSH_ENVELOPES + refused.len())?
            .into_iter()
            .filter(|r| !refused.contains(&(r.record_type.to_owned(), r.id.clone())))
            .take(MAX_PUSH_ENVELOPES)
            .collect();
        if outgoing.is_empty() {
            break;
        }
        for record in outgoing.iter().filter(|r| r.needs_blob) {
            if let Some(bytes) = store.attachment_bytes(&record.id)? {
                let blob = envelope::seal_blob(&key, &record.id, &bytes)?;
                client.put_blob(&record.id, &blob)?;
                store.mark_blob_uploaded(&record.id)?;
                report.blobs_uploaded += 1;
            }
        }
        let envelopes = outgoing
            .iter()
            .map(|r| {
                envelope::seal_snapshot(
                    &key,
                    &SnapshotInput {
                        record_type: r.record_type,
                        id: &r.id,
                        base_revision: r.server_revision,
                        deleted: r.deleted,
                        record_json: &r.json,
                    },
                )
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        let response = client.push(envelopes)?;
        let mut accepted = 0i64;
        for (record, result) in outgoing.iter().zip(response.results) {
            match result {
                PushResult::Ok { revision, .. } => {
                    store.mark_pushed(record, revision)?;
                    report.pushed += 1;
                    accepted += 1;
                }
                PushResult::Conflict {
                    current: Some(current),
                } => {
                    report.conflicts += 1;
                    if current.revision <= record.server_revision {
                        // The server lost newer versions of this record: our base is not on
                        // the server any more, merge without it.
                        store.forget_server_revision(record.record_type, &record.id)?;
                    }
                    apply_envelope(store, &key, &current, &mut report)?;
                }
                PushResult::Conflict { current: None } => {
                    store.forget_server_revision(record.record_type, &record.id)?;
                }
                PushResult::Rejected { error, message } => {
                    refused.insert((record.record_type.to_owned(), record.id.clone()));
                    report.problems.push(format!(
                        "{} {} refused by the server: {error} {message}",
                        record.record_type, record.id
                    ));
                }
                PushResult::Unknown => {
                    refused.insert((record.record_type.to_owned(), record.id.clone()));
                }
            }
        }
        // Without writes of other devices in between, the accepted envelopes got exactly the
        // seqs after ours, so there is nothing new to pull.
        if accepted > 0 && response.seq == last_seq + accepted {
            last_seq = response.seq;
            store.set_last_seq(last_seq)?;
        }
    }
    if store.sync_account()?.is_some_and(|a| a.last_seq < last_seq) {
        store.set_last_seq(last_seq)?;
    }
    // Writes of other devices interleaved with ours: pull them (our own come back and are skipped).
    pull_all(store, &client, &key, last_seq, &mut report)?;

    download_blobs(store, &client, &key, &mut report)?;
    Ok(report)
}

/// Pulls everything after `after` and returns the new seq.
fn pull_all(
    store: &mut Store,
    client: &HttpClient,
    key: &[u8],
    mut after: i64,
    report: &mut SyncReport,
) -> Result<i64> {
    loop {
        let page = client.pull(after)?;
        if page.seq < after {
            // The server knows less than we do: it was restored from an older backup.
            report.problems.push(
                "the server went back in time (restored backup?): merging everything again".into(),
            );
            store.restart_sync()?;
            after = 0;
            continue;
        }
        for envelope in &page.envelopes {
            report.pulled += 1;
            apply_envelope(store, key, envelope, report)?;
        }
        if page.seq != after {
            after = page.seq;
            store.set_last_seq(after)?;
        }
        if !page.more {
            return Ok(after);
        }
    }
}

fn is_known_type(name: &str) -> bool {
    record_type::ALL.contains(&name)
}

/// Decrypts and applies one envelope; unreadable ones are kept for a later version.
fn apply_envelope(
    store: &mut Store,
    key: &[u8],
    envelope: &Envelope,
    report: &mut SyncReport,
) -> Result<()> {
    let keep = |store: &mut Store| -> Result<()> {
        let json =
            serde_json::to_string(envelope).map_err(|e| SyncError::Network(e.to_string()))?;
        store.keep_unreadable(&envelope.record_type, &envelope.id, &json)?;
        Ok(())
    };
    if !is_known_type(&envelope.record_type) {
        return keep(store);
    }
    match envelope::open_envelope(key, envelope) {
        Ok(json) => match store.apply_remote(
            &envelope.record_type,
            &envelope.id,
            envelope.revision,
            &json,
        ) {
            Ok(true) => {
                report
                    .changed
                    .push((envelope.record_type.clone(), envelope.id.clone()));
                Ok(())
            }
            Ok(false) => Ok(()),
            Err(opennotes_store::StoreError::Core(e)) => {
                report.problems.push(format!(
                    "{} {} could not be applied: {e}",
                    envelope.record_type, envelope.id
                ));
                Ok(())
            }
            Err(e) => Err(e.into()),
        },
        Err(opennotes_core::Error::Unsupported(_)) => keep(store),
        Err(e) => {
            // Wrong key or tampered: never apply, never stop the whole sync for it.
            report.problems.push(format!(
                "{} {} could not be decrypted: {e}",
                envelope.record_type, envelope.id
            ));
            Ok(())
        }
    }
}

/// Envelopes kept by an older version are applied once this version can read them.
fn retry_unreadable(store: &mut Store, key: &[u8], report: &mut SyncReport) -> Result<()> {
    for json in store.unreadable_envelopes()? {
        let Ok(envelope) = serde_json::from_str::<Envelope>(&json) else {
            continue;
        };
        if !is_known_type(&envelope.record_type) {
            continue;
        }
        if let Ok(record) = envelope::open_envelope(key, &envelope) {
            store.remove_unreadable(&envelope.record_type, &envelope.id)?;
            if store.apply_remote(
                &envelope.record_type,
                &envelope.id,
                envelope.revision,
                &record,
            )? {
                report
                    .changed
                    .push((envelope.record_type.clone(), envelope.id.clone()));
            }
        }
    }
    Ok(())
}

fn download_blobs(
    store: &mut Store,
    client: &HttpClient,
    key: &[u8],
    report: &mut SyncReport,
) -> Result<()> {
    for id in store.missing_blobs()? {
        let Some(blob) = client.get_blob(&id)? else {
            continue;
        };
        match envelope::open_blob(key, &id, &blob) {
            Ok(bytes) => match store.store_downloaded_blob(&id, &bytes) {
                Ok(()) => {
                    report.blobs_downloaded += 1;
                    report.changed.push((record_type::ATTACHMENT.into(), id));
                }
                Err(e) => report.problems.push(format!("attachment {id}: {e}")),
            },
            Err(e) => report
                .problems
                .push(format!("attachment {id} could not be decrypted: {e}")),
        }
    }
    Ok(())
}
