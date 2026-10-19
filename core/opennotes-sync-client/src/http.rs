//! Blocking HTTPS client for the sync API (spec/SYNC.md, "HTTP API").

use std::time::Duration;

use opennotes_sync::keys::WrappedAccountKey;
use opennotes_sync::protocol::*;
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::{Result, SyncError};

pub struct HttpClient {
    agent: ureq::Agent,
    base: String,
    token: Option<String>,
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
            .user_agent(concat!("open-notes/", env!("CARGO_PKG_VERSION")))
            .build()
            .into();
        HttpClient {
            agent,
            base: server_url.trim_end_matches('/').to_owned(),
            token: token.map(str::to_owned),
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

    fn authorize<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(token) => request.header("Authorization", &format!("Bearer {token}")),
            None => request,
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
        let (code, message) = body.map_or((String::new(), String::new()), |b| (b.error, b.message));
        Err(match (status, code.as_str()) {
            (401, _) => SyncError::Unauthorized,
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
        let response = self
            .authorize(self.agent.delete(self.url("/sessions/current")))
            .call()
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    pub fn account(&self) -> Result<AccountResponse> {
        self.get("/account")
    }

    pub fn delete_device(&self, device_id: &str) -> Result<()> {
        let response = self
            .authorize(
                self.agent
                    .delete(self.url(&format!("/devices/{device_id}"))),
            )
            .call()
            .map_err(network)?;
        Self::check(response).map(|_| ())
    }

    pub fn account_key(&self) -> Result<WrappedAccountKey> {
        self.get("/account/key")
    }

    pub fn change_password(&self, request: &ChangePasswordRequest) -> Result<()> {
        let response = self
            .authorize(self.agent.put(self.url("/account/password")))
            .send_json(request)
            .map_err(network)?;
        Self::check(response).map(|_| ())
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
        let response = self
            .authorize(self.agent.put(self.url(&format!("/blobs/{id}"))))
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
