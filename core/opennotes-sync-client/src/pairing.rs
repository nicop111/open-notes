//! Adding a device with a one-time code (spec/SYNC.md, "Pairing"). Either device can show the
//! code (as text and QR code); the other one scans or types it.
//!
//! - Signed-in device: [`Host::offer`] (show a code) or [`Host::accept`] (type the code a new
//!   device shows), then [`Host::wait_for_device`] → ask the user → [`Host::approve`].
//! - New device: [`Guest::offer`] (show a code) or [`Guest::join`] (type/scan the code), then
//!   [`Guest::complete`].
//!
//! The waiting calls block and poll the server about once a second; [`Cancel`] stops them from
//! another thread.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use opennotes_sync::keys::{self, DeviceKey};
use opennotes_sync::pairing::{
    self, PairingInvite, PairingRequest, PairingResponse, Pake, SessionKey, Side,
};
use opennotes_sync::protocol::{ApproveRequest, PairingCreated, PairingState};
use opennotes_sync::storage::{SyncAccount, SyncStorage};

use crate::account::{client, start_syncing};
use crate::http::HttpClient;
use crate::{Result, SyncError};

const POLL: Duration = Duration::from_millis(1000);

/// Stops a waiting pairing call from another thread.
#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);

impl Cancel {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// What a device shows while it waits: the code as text, the QR code payload, and when it
/// expires (Unix ms, for the countdown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Shown {
    /// `XXXX-XXXX`.
    pub code: String,
    pub qr_payload: String,
    pub expires_at: i64,
}

fn gone(e: SyncError) -> SyncError {
    match e {
        SyncError::Server { status: 404, .. } => SyncError::PairingGone,
        other => other,
    }
}

/// Polls the pairing until `ready` returns something.
fn wait<T>(
    client: &HttpClient,
    id: &str,
    cancel: &Cancel,
    mut ready: impl FnMut(&PairingState) -> Option<T>,
) -> Result<T> {
    loop {
        if cancel.is_cancelled() {
            let _ = client.cancel_pairing(id);
            return Err(SyncError::Cancelled);
        }
        let state = client.pairing(id).map_err(gone)?;
        if let Some(value) = ready(&state) {
            return Ok(value);
        }
        std::thread::sleep(POLL);
    }
}

/// The new device a signed-in device is asked to approve.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingDevice {
    pub name: String,
    pub public_key: String,
}

/// The signed-in side of a pairing.
pub struct Host {
    client: HttpClient,
    pairing_id: String,
    pake: Option<Pake>,
    session: Option<SessionKey>,
    pending: Option<PendingDevice>,
    shown: Option<Shown>,
}

impl Host {
    /// Opens a pairing and returns the code to show.
    pub fn offer(store: &dyn SyncStorage) -> Result<Host> {
        let (account, client) = client(store)?;
        let created = client.create_pairing()?;
        let code = pairing::generate_code();
        let invite = PairingInvite {
            server_url: account.server_url.clone(),
            username: account.username.clone(),
            code: code.clone(),
        };
        let shown = Shown {
            code: pairing::display_code(&code),
            qr_payload: invite.qr_payload(),
            expires_at: created.expires_at,
        };
        Self::start(client, created, &code, Some(shown))
    }

    /// Joins the pairing a new device opened, with the code it shows.
    pub fn accept(store: &dyn SyncStorage, code: &str) -> Result<Host> {
        let (_, client) = client(store)?;
        let created = client.current_pairing().map_err(gone)?;
        Self::start(client, created, code, None)
    }

    fn start(
        client: HttpClient,
        created: PairingCreated,
        code: &str,
        shown: Option<Shown>,
    ) -> Result<Host> {
        let pake = Pake::start(Side::SignedIn, code)?;
        client
            .post_pake(&created.pairing_id, &pake.message)
            .map_err(gone)?;
        Ok(Host {
            client,
            pairing_id: created.pairing_id,
            pake: Some(pake),
            session: None,
            pending: None,
            shown,
        })
    }

    /// The code to show (only for [`Host::offer`]).
    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// Waits until the new device sent its request. Fails with [`SyncError::WrongCode`] if the
    /// codes differ (the pairing is ended then).
    pub fn wait_for_device(&mut self, cancel: &Cancel) -> Result<PendingDevice> {
        let (message, request) = wait(&self.client, &self.pairing_id, cancel, |state| {
            Some((state.new_device.clone()?, state.request.clone()?))
        })?;
        let pake = self.pake.take().ok_or(SyncError::PairingGone)?;
        let session = pake.finish(&message, &self.pairing_id)?;
        let request: PairingRequest = match session.open_request(&request) {
            Ok(request) => request,
            Err(_) => {
                let _ = self.client.cancel_pairing(&self.pairing_id);
                return Err(SyncError::WrongCode);
            }
        };
        keys::public_key_bytes(&request.public_key)?;
        let pending = PendingDevice {
            name: request.device_name,
            public_key: request.public_key,
        };
        self.session = Some(session);
        self.pending = Some(pending.clone());
        Ok(pending)
    }

    /// Lets the device in: it gets the keyring (through the session) and its own key box.
    pub fn approve(self, store: &dyn SyncStorage) -> Result<()> {
        let (session, pending) = match (&self.session, &self.pending) {
            (Some(session), Some(pending)) => (session, pending),
            _ => return Err(SyncError::PairingGone),
        };
        let account = store.account()?.ok_or(SyncError::NotConfigured)?;
        let keyring = account.keyring()?;
        let response = session.seal_response(&PairingResponse {
            account_id: account.account_id.clone(),
            username: account.username.clone(),
            keyring: keyring.clone(),
        })?;
        self.client
            .approve_pairing(
                &self.pairing_id,
                &ApproveRequest {
                    public_key: pending.public_key.clone(),
                    device_name: pending.name.clone(),
                    key_box: keys::seal_key_box(&keyring, &pending.public_key)?,
                    response,
                },
            )
            .map_err(gone)
    }

    /// Ends the pairing (also when the user said no).
    pub fn cancel(self) {
        let _ = self.client.cancel_pairing(&self.pairing_id);
    }
}

/// The new device's side of a pairing.
pub struct Guest {
    client: HttpClient,
    pairing_id: String,
    username: String,
    pake: Pake,
    shown: Option<Shown>,
}

impl Guest {
    /// Opens a pairing for `username`'s account and returns the code to show (for a new device
    /// without a camera whose code a signed-in device types or scans).
    pub fn offer(server_url: &str, username: &str) -> Result<Guest> {
        let mut client = HttpClient::new(server_url, None);
        let created = client.create_pairing_new(username).map_err(gone)?;
        let code = pairing::generate_code();
        let invite = PairingInvite {
            server_url: client.server_url().to_owned(),
            username: username.to_owned(),
            code: code.clone(),
        };
        let shown = Shown {
            code: pairing::display_code(&code),
            qr_payload: invite.qr_payload(),
            expires_at: created.expires_at,
        };
        client.set_ticket(created.ticket.as_deref());
        Self::start(client, created, username, &code, Some(shown))
    }

    /// Joins the pairing a signed-in device opened, with the code it shows (typed or from the QR
    /// code, see [`PairingInvite::parse`]).
    pub fn join(server_url: &str, username: &str, code: &str) -> Result<Guest> {
        let mut client = HttpClient::new(server_url, None);
        let created = client.join_pairing(username).map_err(gone)?;
        client.set_ticket(created.ticket.as_deref());
        Self::start(client, created, username, code, None)
    }

    fn start(
        client: HttpClient,
        created: PairingCreated,
        username: &str,
        code: &str,
        shown: Option<Shown>,
    ) -> Result<Guest> {
        let pake = Pake::start(Side::New, code)?;
        client
            .post_pake(&created.pairing_id, &pake.message)
            .map_err(gone)?;
        Ok(Guest {
            client,
            pairing_id: created.pairing_id,
            username: username.to_owned(),
            pake,
            shown,
        })
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref()
    }

    /// Waits for the signed-in device, sends this device's key and name, waits for the approval
    /// and starts syncing.
    pub fn complete(
        self,
        store: &mut dyn SyncStorage,
        device_name: &str,
        cancel: &Cancel,
    ) -> Result<SyncAccount> {
        let Guest {
            client,
            pairing_id,
            username,
            pake,
            ..
        } = self;
        let message = wait(&client, &pairing_id, cancel, |state| state.device.clone())?;
        let session = pake.finish(&message, &pairing_id)?;
        let device = DeviceKey::generate();
        let request = session.seal_request(&PairingRequest {
            public_key: device.public_base64(),
            device_name: device_name.to_owned(),
        })?;
        client
            .post_pairing_request(&pairing_id, &request)
            .map_err(gone)?;
        // A wrong code makes the other side end the pairing: `PairingGone` here.
        let (sealed, granted) = wait(&client, &pairing_id, cancel, |state| {
            Some((state.response.clone()?, state.session.clone()?))
        })
        .map_err(|e| match e {
            SyncError::PairingGone => SyncError::WrongCode,
            other => other,
        })?;
        let response = session
            .open_response(&sealed)
            .map_err(|_| SyncError::WrongCode)?;
        if response.account_id != granted.account_id {
            return Err(SyncError::WrongCode);
        }
        let account = SyncAccount {
            server_url: client.server_url().to_owned(),
            username: opennotes_sync::names::normalize_username(&username)
                .unwrap_or(response.username),
            account_id: granted.account_id,
            device_id: granted.device_id,
            token: granted.token,
            secrets: SyncAccount::encode_secrets(&response.keyring, &device),
            last_seq: 0,
        };
        start_syncing(store, &account)?;
        let _ = client.cancel_pairing(&pairing_id);
        Ok(account)
    }

    pub fn cancel(self) {
        let _ = self.client.cancel_pairing(&self.pairing_id);
    }
}
