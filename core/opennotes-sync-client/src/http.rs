//! Blocking HTTPS client for the sync API (spec/SYNC.md, "HTTP API").

use std::time::Duration;

use opennotes_sync::protocol::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Result, SyncError};

pub struct HttpClient {
    agent: ureq::Agent,
    base: String,
    token: Option<String>,
    /// A new device's pairing ticket (`X-Pairing-Ticket`), used when there is no token.
    ticket: Option<String>,
}

fn network(e: ureq::Error) -> SyncError {
    SyncError::Network(e.to_string())
}

impl HttpClient {
    /// `server_url` without trailing slash (see [`crate::normalize_server_url`]).
    pub fn new(server_url: &str, token: Option<&str>) -> HttpClient {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_global(Some(Duration::from_secs(120)))
            .user_agent(format!("open-notes/{}", opennotes_version::VERSION))
            .build()
            .into();
        HttpClient {
            agent,
            base: server_url.trim_end_matches('/').to_owned(),
            token: token.map(str::to_owned),
            ticket: None,
        }
    }

    pub fn server_url(&self) -> &str {
        &self.base
    }

    pub fn set_token(&mut self, token: Option<&str>) {
        self.token = token.map(str::to_owned);
    }

    fn url(&self, path: &str) -> String {
        format!("{}/v1{path}", self.base)
    }

    pub fn set_ticket(&mut self, ticket: Option<&str>) {
        self.ticket = ticket.map(str::to_owned);
    }

    fn authorize<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match (&self.token, &self.ticket) {
            (Some(token), _) => request.header("Authorization", &format!("Bearer {token}")),
            (None, Some(ticket)) => request.header(PAIRING_TICKET_HEADER, ticket),
            (None, None) => request,
        }
    }

    fn check(
        mut response: ureq::http::Response<ureq::Body>,
    ) -> Result<ureq::http::Response<ureq::Body>> {
        let status = response.status().as_u16();
        if (200..300).contains(&status) {
            return Ok(response);
        }
        let body: Option<ErrorResponse> = response.body_mut().read_json().ok();
        if status == 410
            && body
                .as_ref()
                .is_some_and(|b| b.error == error_code::GROUP_LEFT)
        {
            return Err(SyncError::GroupLeft(body.and_then(|b| b.group)));
        }
        let (code, message) = body.map_or((String::new(), String::new()), |b| (b.error, b.message));
        Err(match (status, code.as_str()) {
            (401, _) => SyncError::Unauthorized,
            (403, error_code::ADMIN_DEVICE) => SyncError::AdminDevice(message),
            _ => SyncError::Server {
                status,
                code,
                message,
            },
        })
    }

    fn read<T: DeserializeOwned>(response: ureq::http::Response<ureq::Body>) -> Result<T> {
        let mut response = Self::check(response)?;
        response
            .body_mut()
            .with_config()
            .limit(64 * 1024 * 1024)
            .read_json()
            .map_err(|e| SyncError::Network(format!("unexpected answer: {e}")))
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        let response = self
            .authorize(self.agent.get(self.url(path)))
            .call()
            .map_err(network)?;
        Self::read(response)
    }

    fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T> {
        let response = self
            .authorize(self.agent.post(self.url(path)))
            .send_json(body)
            .map_err(network)?;
        Self::read(response)
    }

    /// POST without an answer body.
    fn post_empty<B: Serialize>(&self, path: &str, body: &B) -> Result<()> {
        let response = self
            .authorize(self.agent.post(self.url(path)))
            .send_json(body)
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    fn put<B: Serialize>(&self, path: &str, body: &B) -> Result<()> {
        let response = self
            .authorize(self.agent.put(self.url(path)))
            .send_json(body)
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    /// `POST /v1/devices` (decision 0021).
    pub fn create_device(&self, request: &CreateDeviceRequest) -> Result<CreateDeviceResponse> {
        self.post("/devices", request)
    }

    /// `POST /v1/account/leave` (decision 0021).
    pub fn leave(&self, request: &LeaveRequest) -> Result<()> {
        self.post_empty("/account/leave", request)
    }

    fn delete(&self, path: &str) -> Result<()> {
        let response = self
            .authorize(self.agent.delete(self.url(path)))
            .call()
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    pub fn info(&self) -> Result<InfoResponse> {
        self.get("/info")
    }

    pub fn prelogin(&self, username: &str) -> Result<PreloginResponse> {
        self.post(
            "/prelogin",
            &PreloginRequest {
                username: username.into(),
            },
        )
    }

    pub fn register(&self, request: &RegisterRequest) -> Result<SessionResponse> {
        self.post("/accounts", request)
    }

    pub fn login(&self, request: &LoginRequest) -> Result<SessionResponse> {
        self.post("/sessions", request).map_err(|e| match e {
            SyncError::Unauthorized => SyncError::WrongCredentials,
            other => other,
        })
    }

    pub fn logout(&self) -> Result<()> {
        self.delete("/sessions/current")
    }

    pub fn account(&self) -> Result<AccountResponse> {
        self.get("/account")
    }

    pub fn delete_device(&self, device_id: &str) -> Result<()> {
        self.delete(&format!("/devices/{device_id}"))
    }

    pub fn keyring(&self) -> Result<KeyringResponse> {
        self.get("/account/keyring")
    }

    /// `None` if this device has no box yet.
    pub fn own_key_box(&self) -> Result<Option<KeyBoxBody>> {
        match self.get("/devices/current/key-box") {
            Ok(body) => Ok(Some(body)),
            Err(SyncError::Server { status: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_own_key_box(&self, body: &KeyBoxBody) -> Result<()> {
        self.put("/devices/current/key-box", body)
    }

    pub fn set_admin(&self, device_id: &str) -> Result<()> {
        self.put(
            "/account/admin",
            &SetAdminRequest {
                device_id: device_id.into(),
            },
        )
    }

    pub fn take_over_admin(&self, auth_key: &str, admin_key: Option<&str>) -> Result<()> {
        self.post_empty(
            "/account/admin/takeover",
            &TakeoverRequest {
                auth_key: auth_key.into(),
                admin_key: admin_key.map(str::to_owned),
            },
        )
        .map_err(|e| match e {
            SyncError::Unauthorized => SyncError::WrongCredentials,
            other => other,
        })
    }

    pub fn rotate(&self, request: &RotateRequest) -> Result<()> {
        self.post_empty("/account/rotate", request)
    }

    pub fn replace_key_boxes(&self, request: &ReplaceKeyBoxesRequest) -> Result<()> {
        self.put("/account/key-boxes", request)
    }

    pub fn stale(&self) -> Result<StaleResponse> {
        self.get("/account/stale")
    }

    /// What the account stores on the server and its limit (spec/SYNC.md, "Storage and quotas").
    pub fn storage(&self) -> Result<StorageResponse> {
        self.get("/account/storage")
    }

    pub fn create_pairing(&self) -> Result<PairingCreated> {
        self.post("/pairings", &serde_json::json!({}))
    }

    pub fn create_pairing_new(&self, username: &str) -> Result<PairingCreated> {
        self.post(
            "/pairings/new",
            &PairingUsername {
                username: username.into(),
            },
        )
    }

    pub fn join_pairing(&self, username: &str) -> Result<PairingCreated> {
        self.post(
            "/pairings/join",
            &PairingUsername {
                username: username.into(),
            },
        )
    }

    pub fn current_pairing(&self) -> Result<PairingCreated> {
        self.get("/pairings/current")
    }

    pub fn pairing(&self, id: &str) -> Result<PairingState> {
        self.get(&format!("/pairings/{id}"))
    }

    pub fn post_pake(&self, id: &str, message: &str) -> Result<()> {
        self.put(
            &format!("/pairings/{id}/pake"),
            &PakeBody {
                message: message.into(),
            },
        )
    }

    pub fn post_pairing_request(&self, id: &str, request: &str) -> Result<()> {
        self.put(
            &format!("/pairings/{id}/request"),
            &PairingRequestBody {
                request: request.into(),
            },
        )
    }

    pub fn approve_pairing(&self, id: &str, request: &ApproveRequest) -> Result<()> {
        self.post_empty(&format!("/pairings/{id}/approve"), request)
    }

    pub fn cancel_pairing(&self, id: &str) -> Result<()> {
        self.delete(&format!("/pairings/{id}"))
    }

    pub fn create_invite(&self, expires_in_days: Option<u32>) -> Result<InviteResponse> {
        self.post("/invites", &InviteRequest { expires_in_days })
    }

    pub fn push(&self, envelopes: Vec<Envelope>) -> Result<PushResponse> {
        self.post("/records", &PushRequest { envelopes })
    }

    pub fn pull(&self, after: i64) -> Result<PullResponse> {
        self.get(&format!("/records?after={after}"))
    }

    pub fn put_blob(&self, id: &str, blob: &[u8]) -> Result<()> {
        self.put_blob_with(id, blob, false)
    }

    /// Overwrites an existing blob (key rotation).
    pub fn replace_blob(&self, id: &str, blob: &[u8]) -> Result<()> {
        self.put_blob_with(id, blob, true)
    }

    fn put_blob_with(&self, id: &str, blob: &[u8], replace: bool) -> Result<()> {
        let query = if replace { "?replace=true" } else { "" };
        let response = self
            .authorize(self.agent.put(self.url(&format!("/blobs/{id}{query}"))))
            .header("Content-Type", "application/octet-stream")
            .send(blob)
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    /// `None` if the server does not have the blob (yet).
    pub fn get_blob(&self, id: &str) -> Result<Option<Vec<u8>>> {
        let response = self
            .authorize(self.agent.get(self.url(&format!("/blobs/{id}"))))
            .call()
            .map_err(network)?;
        if response.status().as_u16() == 404 {
            return Ok(None);
        }
        let mut response = Self::check(response)?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(1024 * 1024 * 1024)
            .read_to_vec()
            .map_err(network)?;
        Ok(Some(bytes))
    }
}
