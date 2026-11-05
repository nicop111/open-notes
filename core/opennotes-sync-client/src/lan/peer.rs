//! The two roles on an established [`Connection`] (spec/SYNC.md, "Hosts and clients"):
//!
//! - [`PeerClient`]: this device is the client. Requests go out from the sync worker; a reader
//!   thread hands responses back and reports the host's `seq` notifications.
//! - [`serve`]: this device is the host and answers requests from its storage until the
//!   connection ends.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use opennotes_sync::lan::{LanMessage, lan_error};
use opennotes_sync::protocol::{Envelope, PullResponse, PushResponse, error_code};
use opennotes_sync::storage::SyncStorage;
use serde_json::Value;

use super::host;
use super::transport::{Connection, Incoming};
use crate::engine::Remote;
use crate::{Result, SyncError};

/// How long a request waits for its answer before the connection counts as broken.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);

struct Response {
    message: LanMessage,
    bytes: Option<Vec<u8>>,
}

/// This device as the client of a LAN host.
pub struct PeerClient {
    conn: Arc<Connection>,
    responses: Mutex<Receiver<Response>>,
    next_id: AtomicU64,
}

impl PeerClient {
    /// Starts the reader thread. `on_seq` runs (on that thread) for every `seq` notification,
    /// `on_group` for a group state the host passes on, `on_close` once when the connection
    /// ends.
    pub fn start(
        conn: Arc<Connection>,
        on_seq: impl Fn(i64) + Send + 'static,
        on_group: impl Fn(Value) + Send + 'static,
        on_close: impl FnOnce() + Send + 'static,
    ) -> PeerClient {
        let (tx, rx) = mpsc::channel();
        let reader = conn.clone();
        std::thread::Builder::new()
            .name("lan-client-reader".into())
            .spawn(move || {
                read_loop(&reader, &tx, &on_seq, &on_group);
                reader.close();
                on_close();
            })
            .expect("thread starts");
        PeerClient {
            conn,
            responses: Mutex::new(rx),
            next_id: AtomicU64::new(1),
        }
    }

    pub fn connection(&self) -> &Arc<Connection> {
        &self.conn
    }

    fn request(
        &self,
        make: impl FnOnce(u64) -> LanMessage,
        binary: Option<&[u8]>,
    ) -> Result<Response> {
        // One request at a time: responses come in order.
        let responses = self.responses.lock().expect("not poisoned");
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        self.conn.send(&make(id), binary)?;
        loop {
            match responses.recv_timeout(REQUEST_TIMEOUT) {
                Ok(response) if response.message.response_id() == Some(id) => {
                    return match response.message {
                        LanMessage::Error { error, message, .. } => Err(SyncError::Server {
                            status: 0,
                            code: error,
                            message,
                        }),
                        _ => Ok(response),
                    };
                }
                // An answer to a request that timed out earlier.
                Ok(_) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    self.conn.close();
                    return Err(SyncError::Network(
                        "the other device does not answer".into(),
                    ));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(SyncError::Network("the other device went away".into()));
                }
            }
        }
    }

    pub fn close(&self) {
        self.conn.close();
    }
}

fn unexpected(message: &LanMessage) -> SyncError {
    SyncError::Network(format!(
        "unexpected answer from the other device: {message:?}"
    ))
}

fn read_loop(
    conn: &Connection,
    tx: &Sender<Response>,
    on_seq: &dyn Fn(i64),
    on_group: &dyn Fn(Value),
) {
    loop {
        let message = match conn.recv() {
            Ok(Incoming::Message(message)) => message,
            Ok(Incoming::Binary(_)) => continue,
            Err(_) => return,
        };
        match message {
            LanMessage::Seq { seq } => on_seq(seq),
            LanMessage::Group { group } => on_group(group),
            LanMessage::Blob { size, .. } => {
                let Ok(bytes) = conn.recv_binary(size) else {
                    return;
                };
                if tx
                    .send(Response {
                        message,
                        bytes: Some(bytes),
                    })
                    .is_err()
                {
                    return;
                }
            }
            message if message.response_id().is_some() => {
                if tx
                    .send(Response {
                        message,
                        bytes: None,
                    })
                    .is_err()
                {
                    return;
                }
            }
            _ => {}
        }
    }
}

impl Remote for &PeerClient {
    fn pull(&mut self, after: i64) -> Result<PullResponse> {
        let response = self.request(
            |id| LanMessage::Pull {
                id,
                after,
                limit: None,
            },
            None,
        )?;
        match response.message {
            LanMessage::Records {
                envelopes,
                seq,
                more,
                key_version,
                ..
            } => Ok(PullResponse {
                envelopes,
                seq,
                more,
                key_version,
            }),
            other => Err(unexpected(&other)),
        }
    }

    fn push(&mut self, envelopes: Vec<Envelope>) -> Result<PushResponse> {
        let response = self.request(|id| LanMessage::Push { id, envelopes }, None)?;
        match response.message {
            LanMessage::Pushed { results, seq, .. } => Ok(PushResponse { results, seq }),
            other => Err(unexpected(&other)),
        }
    }

    fn put_blob(&mut self, blob_id: &str, blob: &[u8]) -> Result<()> {
        let response = self.request(
            |id| LanMessage::BlobPut {
                id,
                blob_id: blob_id.to_owned(),
                size: blob.len() as u64,
            },
            Some(blob),
        )?;
        match response.message {
            LanMessage::Ok { .. } => Ok(()),
            other => Err(unexpected(&other)),
        }
    }

    fn get_blob(&mut self, blob_id: &str) -> Result<Option<Vec<u8>>> {
        let response = self.request(
            |id| LanMessage::BlobGet {
                id,
                blob_id: blob_id.to_owned(),
            },
            None,
        );
        match response {
            Ok(Response {
                bytes: Some(bytes), ..
            }) => Ok(Some(bytes)),
            Ok(Response { message, .. }) => Err(unexpected(&message)),
            Err(SyncError::Server { code, .. }) if code == lan_error::NOT_FOUND => Ok(None),
            Err(e) => Err(e),
        }
    }
}

fn error_message(id: u64, e: &SyncError) -> LanMessage {
    let error = match e {
        SyncError::Core(opennotes_core::Error::InvalidData(_)) => error_code::BAD_REQUEST,
        _ => "internal",
    };
    LanMessage::Error {
        id: Some(id),
        error: error.into(),
        message: e.to_string(),
    }
}

/// Answers the client's requests until the connection ends. `on_write` runs after a push that
/// wrote something (to notify this device's other clients and refresh the UI).
pub fn serve(
    conn: &Connection,
    store: &mut dyn SyncStorage,
    on_write: &dyn Fn(&[(String, String)]),
    on_group: &dyn Fn(Value),
) -> Result<()> {
    loop {
        let message = match conn.recv()? {
            Incoming::Message(message) => message,
            Incoming::Binary(_) => continue,
        };
        // Read the keyring per request: it may change (rotation, new epoch).
        let key = store
            .account()?
            .ok_or(SyncError::NotConfigured)?
            .keyring()?;
        match message {
            LanMessage::Pull { id, after, limit } => {
                let reply = match host::pull(store, &key, after, limit) {
                    Ok(page) => LanMessage::Records {
                        id,
                        envelopes: page.envelopes,
                        seq: page.seq,
                        more: page.more,
                        key_version: page.key_version,
                    },
                    Err(e) => error_message(id, &e),
                };
                conn.send(&reply, None)?;
            }
            LanMessage::Push { id, envelopes } => {
                let ids: Vec<_> = envelopes
                    .iter()
                    .map(|e| {
                        (
                            e.record_type.clone(),
                            e.id.clone(),
                            e.base_revision.unwrap_or(0),
                        )
                    })
                    .collect();
                let reply = match host::push(store, &key, envelopes) {
                    Ok(response) => {
                        let written: Vec<(String, String)> = ids
                            .iter()
                            .zip(&response.results)
                            .filter(|((_, _, base), result)| {
                                matches!(result, opennotes_sync::protocol::PushResult::Ok { revision, .. } if revision > base)
                            })
                            .map(|((t, id, _), _)| (t.clone(), id.clone()))
                            .collect();
                        if !written.is_empty() {
                            on_write(&written);
                        }
                        LanMessage::Pushed {
                            id,
                            results: response.results,
                            seq: response.seq,
                        }
                    }
                    Err(e) => error_message(id, &e),
                };
                conn.send(&reply, None)?;
            }
            LanMessage::BlobGet { id, blob_id } => match host::get_blob(store, &key, &blob_id) {
                Ok(Some(blob)) => conn.send(
                    &LanMessage::Blob {
                        id,
                        size: blob.len() as u64,
                    },
                    Some(&blob),
                )?,
                Ok(None) => conn.send(
                    &LanMessage::Error {
                        id: Some(id),
                        error: lan_error::NOT_FOUND.into(),
                        message: String::new(),
                    },
                    None,
                )?,
                Err(e) => conn.send(&error_message(id, &e), None)?,
            },
            LanMessage::BlobPut { id, blob_id, size } => {
                let blob = conn.recv_binary(size)?;
                let reply = match host::put_blob(store, &key, &blob_id, &blob) {
                    Ok(()) => LanMessage::Ok { id },
                    Err(e) => error_message(id, &e),
                };
                conn.send(&reply, None)?;
            }
            LanMessage::Group { group } => on_group(group),
            _ => {}
        }
    }
}
