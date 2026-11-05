//! The HTTP and WebSocket API (spec/SYNC.md, "HTTP API").

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use axum::Json;
use axum::Router;
use axum::body::Body;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{DefaultBodyLimit, FromRequestParts, Path, Query, Request, State};
use axum::http::request::Parts;
use axum::http::{StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post, put};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use opennotes_sync::envelope::KIND_SNAPSHOT;
use opennotes_sync::keys::{self, KDF_ARGON2ID, KeyBox, WrappedKeyring};
use opennotes_sync::names::{self, record_type};
use opennotes_sync::protocol::{
    AccountResponse, ApproveRequest, CreateDeviceRequest, CreateDeviceResponse, DeviceInfo,
    InfoResponse, InviteRequest, InviteResponse, LeaveRequest,
    KeyBoxBody, KeyringResponse, LoginRequest, MAX_ENVELOPE_BYTES, MAX_PULL_LIMIT, MAX_PUSH_BYTES,
    MAX_PUSH_ENVELOPES, MAX_STALE, PAIRING_LIFETIME_MS, PAIRING_TICKET_HEADER, PairingCreated,
    PairingRequestBody, PairingSession, PairingState, PairingUsername, PakeBody, PreloginRequest,
    PullResponse, PushRequest, PushResponse, PushResult, RegisterRequest, ReplaceKeyBoxesRequest,
    RotateRequest, ServerMessage, SessionResponse, SetAdminRequest, StaleResponse, StorageResponse, TakeoverRequest,
    error_code,
};
use serde::Deserialize;

use crate::events::HubEvent;

use crate::AppState;
use crate::auth::{self, now_ms};
use crate::blobs::PutOutcome;
use crate::config::Registration;
use crate::error::{ApiError, ApiResult};
use crate::storage::{
    Account, Device, IncomingEnvelope, NewAccount, NewDevice, Pairing, PairingField, PairingSide,
    Storage, StorageError, StorageResult, StoredKeyBox,
};

type AppStateRef = State<Arc<AppState>>;

/// Invites created without an expiry are valid this long.
pub const DEFAULT_INVITE_DAYS: u32 = 7;
const DAY_MS: i64 = 24 * 60 * 60 * 1000;
const PING_INTERVAL: Duration = Duration::from_secs(30);

pub fn router(state: Arc<AppState>) -> Router {
    let api = Router::new()
        .route("/info", get(info))
        .route("/prelogin", post(prelogin))
        .route("/accounts", post(register))
        .route("/sessions", post(login))
        .route("/sessions/current", delete(logout))
        .route("/account", get(account))
        .route("/account/keyring", get(account_keyring))
        .route("/account/admin", put(set_admin))
        .route("/account/admin/takeover", post(take_over_admin))
        .route("/account/rotate", post(rotate))
        .route("/account/key-boxes", put(replace_key_boxes))
        .route("/account/stale", get(stale))
        .route("/account/storage", get(account_storage))
        .route(
            "/devices/current/key-box",
            get(own_key_box).put(set_own_key_box),
        )
        .route("/devices", post(create_device))
        .route("/devices/{id}", delete(delete_device))
        .route("/account/leave", post(leave))
        .route("/invites", post(create_invite))
        .route("/pairings", post(create_pairing))
        .route("/pairings/new", post(create_pairing_new))
        .route("/pairings/join", post(join_pairing))
        .route("/pairings/current", get(current_pairing))
        .route("/pairings/{id}", get(pairing_state).delete(cancel_pairing))
        .route("/pairings/{id}/pake", put(pairing_pake))
        .route("/pairings/{id}/request", put(pairing_request))
        .route("/pairings/{id}/approve", post(approve_pairing))
        .route(
            "/records",
            post(push)
                .get(pull)
                .layer(DefaultBodyLimit::max(MAX_PUSH_BYTES)),
        )
        .route(
            "/blobs/{id}",
            put(put_blob)
                .get(get_blob)
                .head(head_blob)
                .layer(DefaultBodyLimit::disable()),
        )
        .route("/events", get(events));
    Router::new()
        .nest("/v1", api)
        .route("/healthz", get(healthz))
        .route("/metrics", get(metrics))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            count_responses,
        ))
        .layer(tower_http::trace::TraceLayer::new_for_http())
        .with_state(state)
}

async fn count_responses(State(state): AppStateRef, request: Request, next: Next) -> Response {
    let (method, path) = (request.method().clone(), request.uri().path().to_owned());
    let response = next.run(request).await;
    let status = response.status();
    state.metrics.count_response(status.as_u16());
    // Refused requests are worth a line in the log (paths contain ids, never content or tokens).
    if status.is_client_error() && status != StatusCode::UNAUTHORIZED || status.is_server_error() {
        tracing::warn!(%method, path, status = status.as_u16(), "request refused");
    }
    response
}

/// Runs blocking storage work on the blocking pool.
async fn storage<T: Send + 'static>(
    state: &Arc<AppState>,
    f: impl FnOnce(&dyn Storage) -> StorageResult<T> + Send + 'static,
) -> ApiResult<T> {
    let state = state.clone();
    tokio::task::spawn_blocking(move || f(state.storage.as_ref()))
        .await
        .map_err(ApiError::internal)?
        .map_err(|e| match e {
            StorageError::UsernameTaken => ApiError::new(
                StatusCode::CONFLICT,
                error_code::USERNAME_TAKEN,
                "this username is taken",
            ),
            StorageError::InvalidInvite => ApiError::forbidden(
                error_code::INVALID_INVITE,
                "the invite code is invalid, used or expired",
            ),
            StorageError::Database(e) => ApiError::internal(e),
        })
}

async fn cpu<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(ApiError::internal)
}

/// An authenticated request: `Authorization: Bearer <token>` or `?token=`.
pub struct Authed {
    pub account: Account,
    pub device: Device,
}

impl Authed {
    pub fn is_admin_device(&self) -> bool {
        self.account.admin_device_id.as_deref() == Some(self.device.id.as_str())
    }

    fn require_admin_device(&self) -> ApiResult<()> {
        if self.is_admin_device() {
            Ok(())
        } else {
            Err(ApiError::forbidden(
                error_code::ADMIN_DEVICE,
                "only the administrator device can do this",
            ))
        }
    }
}

fn bearer_token(parts: &Parts) -> Option<String> {
    let header_token = parts
        .headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::to_owned);
    header_token.or_else(|| {
        parts.uri.query().and_then(|q| {
            q.split('&')
                .find_map(|pair| pair.strip_prefix("token="))
                .map(str::to_owned)
        })
    })
}

async fn authenticate(state: &Arc<AppState>, token: &str) -> ApiResult<Option<Authed>> {
    let hash = auth::sha256(token.trim().as_bytes());
    let now = now_ms();
    let authed = storage(state, move |s| s.authenticate(&hash, now))
        .await?
        .map(|(account, device)| Authed { account, device });
    if let Some(authed) = &authed
        && authed.account.left_at.is_some()
    {
        // The group stopped using this server (decision 0021): every request learns it.
        let group = authed
            .account
            .left_group
            .as_deref()
            .and_then(|g| serde_json::from_str(g).ok());
        return Err(ApiError::group_left(group));
    }
    Ok(authed)
}

/// An optional administrator key (Ed25519 public key, Base64, 32 bytes).
fn check_admin_key(admin_key: &Option<String>) -> ApiResult<Option<String>> {
    match admin_key {
        None => Ok(None),
        Some(key) => keys::decode_base64(key, "adminKey")
            .ok()
            .filter(|b| b.len() == 32)
            .map(|_| Some(key.trim().to_owned()))
            .ok_or_else(|| ApiError::bad_request("adminKey must be 32 bytes in Base64")),
    }
}

impl FromRequestParts<Arc<AppState>> for Authed {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer_token(parts).ok_or_else(|| ApiError::unauthorized("missing token"))?;
        authenticate(state, &token)
            .await?
            .ok_or_else(|| ApiError::unauthorized("invalid or revoked token"))
    }
}

/// A pairing endpoint's caller: a signed-in device (token) or a new device (pairing ticket).
pub enum PairingCaller {
    SignedIn(Box<Authed>),
    New { ticket_hash: Vec<u8> },
}

impl FromRequestParts<Arc<AppState>> for PairingCaller {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        if let Some(token) = bearer_token(parts) {
            return authenticate(state, &token)
                .await?
                .map(|authed| PairingCaller::SignedIn(Box::new(authed)))
                .ok_or_else(|| ApiError::unauthorized("invalid or revoked token"));
        }
        let ticket = parts
            .headers
            .get(PAIRING_TICKET_HEADER)
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| ApiError::unauthorized("missing token or pairing ticket"))?;
        Ok(PairingCaller::New {
            ticket_hash: auth::sha256(ticket.trim().as_bytes()),
        })
    }
}

async fn healthz(State(state): AppStateRef) -> ApiResult<&'static str> {
    storage(&state, |s| s.account_count()).await?;
    Ok("ok")
}

async fn metrics(State(state): AppStateRef) -> ApiResult<Response> {
    let stats = storage(&state, |s| s.stats()).await?;
    Ok((
        [(header::CONTENT_TYPE, "text/plain; version=0.0.4")],
        state.metrics.render(&stats),
    )
        .into_response())
}

async fn info(State(state): AppStateRef) -> Json<InfoResponse> {
    Json(InfoResponse {
        protocol: opennotes_sync::PROTOCOL_VERSION,
        server: format!("opennotes-server {}", opennotes_version::VERSION),
        registration: state.config.registration.as_str().into(),
    })
}

fn username(raw: &str) -> ApiResult<String> {
    names::normalize_username(raw).ok_or_else(|| {
        ApiError::bad_request("username must be 1–64 characters without control characters")
    })
}

fn auth_key_bytes(value: &str) -> ApiResult<Vec<u8>> {
    match BASE64.decode(value.trim()) {
        Ok(bytes) if bytes.len() == 32 => Ok(bytes),
        _ => Err(ApiError::bad_request("authKey must be 32 bytes in Base64")),
    }
}

fn device_name(raw: &str) -> String {
    let name: String = raw.chars().filter(|c| !c.is_control()).take(100).collect();
    match opennotes_core::text::trim(&name) {
        "" => "Unnamed device".into(),
        trimmed => trimmed.to_owned(),
    }
}

/// Checks an uploaded wrapped keyring (CRYPTO.md: Argon2id with minimum parameters) and returns
/// it as JSON for storing.
fn check_keyring(state: &AppState, key: &WrappedKeyring) -> ApiResult<String> {
    if key.kdf != KDF_ARGON2ID {
        return Err(ApiError::bad_request("keyring must use argon2id"));
    }
    if !key.params().at_least(&state.config.min_kdf) || key.parallelism == 0 {
        return Err(ApiError::bad_request(format!(
            "keyring parameters are too weak (minimum {} KiB, {} passes)",
            state.config.min_kdf.memory_kib, state.config.min_kdf.passes
        )));
    }
    let salt_ok = BASE64.decode(&key.salt).is_ok_and(|s| s.len() >= 16);
    let sealed_ok = BASE64
        .decode(&key.keyring)
        .is_ok_and(|w| w.len() > 28 && w.len() < 64 * 1024);
    if !salt_ok || !sealed_ok {
        return Err(ApiError::bad_request(
            "keyring salt or keyring is malformed",
        ));
    }
    serde_json::to_string(key).map_err(ApiError::internal)
}

fn check_public_key(public_key: &str) -> ApiResult<String> {
    keys::public_key_bytes(public_key)
        .map(|_| public_key.trim().to_owned())
        .map_err(|_| ApiError::bad_request("publicKey must be 32 bytes in Base64"))
}

fn check_key_box(key_box: &KeyBox) -> ApiResult<String> {
    if !key_box.is_well_formed() {
        return Err(ApiError::bad_request("keyBox is malformed"));
    }
    serde_json::to_string(key_box).map_err(ApiError::internal)
}

fn check_key_version(version: u32) -> ApiResult<()> {
    if version == 0 {
        return Err(ApiError::bad_request("keyVersion starts at 1"));
    }
    Ok(())
}

async fn prelogin(
    State(state): AppStateRef,
    Json(request): Json<PreloginRequest>,
) -> ApiResult<Response> {
    let name = username(&request.username)?;
    let lookup = name.clone();
    let account = storage(&state, move |s| s.account_by_username(&lookup)).await?;
    let response =
        match account.and_then(|a| serde_json::from_str::<WrappedKeyring>(&a.keyring).ok()) {
            Some(key) => key.prelogin(),
            None => auth::fake_prelogin(&state.secret, &name),
        };
    Ok(Json(response).into_response())
}

async fn register(
    State(state): AppStateRef,
    Json(request): Json<RegisterRequest>,
) -> ApiResult<Json<SessionResponse>> {
    let invite_hash = match state.config.registration {
        Registration::Closed => {
            return Err(ApiError::forbidden(
                error_code::REGISTRATION_CLOSED,
                "registration is closed on this server",
            ));
        }
        Registration::Open => None,
        Registration::Invite => match request.invite_code.as_deref().map(str::trim) {
            Some(code) if !code.is_empty() => Some(auth::invite_hash(code)),
            _ => {
                return Err(ApiError::forbidden(
                    error_code::INVALID_INVITE,
                    "this server needs an invite code",
                ));
            }
        },
    };
    let name = username(&request.username)?;
    let auth_key = auth_key_bytes(&request.auth_key)?;
    let keyring = check_keyring(&state, &request.keyring)?;
    check_key_version(request.key_version)?;
    let public_key = check_public_key(&request.public_key)?;
    let key_box = check_key_box(&request.key_box)?;
    let admin_key = check_admin_key(&request.admin_key)?;
    let key_version = request.key_version;
    let params = state.config.auth_hash;
    let auth_hash = cpu(move || auth::hash_auth_key(&auth_key, &params)).await?;
    let (token, token_hash) = auth::new_token();
    let device = device_name(&request.device_name);
    let (account, device) = storage(&state, move |s| {
        s.create_account(&NewAccount {
            username: &name,
            auth_hash: &auth_hash,
            keyring: &keyring,
            key_version,
            invite_hash: invite_hash.as_deref(),
            device: NewDevice {
                name: &device,
                public_key: &public_key,
                key_box: Some(StoredKeyBox {
                    key_box,
                    key_version,
                }),
                token_hash: &token_hash,
            },
            now: now_ms(),
            admin_key: admin_key.as_deref(),
        })
    })
    .await?;
    tracing::info!(account = %account.id, server_admin = account.server_admin, "account registered");
    Ok(Json(SessionResponse {
        account_id: account.id,
        device_id: device.id,
        token,
        admin_device: true,
        server_admin: account.server_admin,
    }))
}

/// Verifies username + auth key with the failed-login limiter. Unknown users cost the same time
/// as wrong keys.
async fn check_credentials(
    state: &Arc<AppState>,
    raw_username: &str,
    auth_key: &str,
) -> ApiResult<Account> {
    let name = username(raw_username)?;
    if let Err(seconds) = state.limiter.check(&name) {
        return Err(ApiError::rate_limited(seconds));
    }
    let auth_key = auth_key_bytes(auth_key)?;
    let lookup = name.clone();
    let account = storage(state, move |s| s.account_by_username(&lookup)).await?;
    let hash = account
        .as_ref()
        .map(|a| a.auth_hash.clone())
        .unwrap_or_else(|| state.dummy_hash.clone());
    let valid = cpu(move || auth::verify_auth_key(&auth_key, &hash)).await?;
    match account {
        Some(account) if valid => {
            state.limiter.succeeded(&name);
            Ok(account)
        }
        _ => {
            state.limiter.failed(&name);
            Err(ApiError::unauthorized("wrong username or passphrase"))
        }
    }
}

async fn login(
    State(state): AppStateRef,
    Json(request): Json<LoginRequest>,
) -> ApiResult<Json<SessionResponse>> {
    let account = check_credentials(&state, &request.username, &request.auth_key).await?;
    let public_key = check_public_key(&request.public_key)?;
    let (token, token_hash) = auth::new_token();
    let name = device_name(&request.device_name);
    let account_id = account.id.clone();
    let (device, account) = storage(&state, move |s| {
        let device = s.create_device(
            &account_id,
            &NewDevice {
                name: &name,
                public_key: &public_key,
                key_box: None,
                token_hash: &token_hash,
            },
            now_ms(),
        )?;
        Ok((device, s.account(&account_id)?))
    })
    .await?;
    let account = account.ok_or_else(|| ApiError::not_found("no such account"))?;
    state.hub.account_changed(&account.id);
    Ok(Json(SessionResponse {
        admin_device: account.admin_device_id.as_deref() == Some(device.id.as_str()),
        account_id: account.id,
        device_id: device.id,
        token,
        server_admin: account.server_admin,
    }))
}

async fn logout(State(state): AppStateRef, authed: Authed) -> ApiResult<StatusCode> {
    if authed.is_admin_device() {
        let account_id = authed.account.id.clone();
        let devices = storage(&state, move |s| s.devices(&account_id)).await?;
        if devices.len() > 1 {
            return Err(ApiError::forbidden(
                error_code::ADMIN_DEVICE,
                "hand the administrator role to another device before logging out",
            ));
        }
    }
    let account_id = authed.account.id.clone();
    storage(&state, move |s| {
        s.delete_device(&authed.account.id, &authed.device.id)
    })
    .await?;
    state.hub.account_changed(&account_id);
    Ok(StatusCode::NO_CONTENT)
}

async fn account(State(state): AppStateRef, authed: Authed) -> ApiResult<Json<AccountResponse>> {
    let account_id = authed.account.id.clone();
    let devices = storage(&state, move |s| s.devices(&account_id)).await?;
    let admin = authed.account.admin_device_id.clone();
    Ok(Json(AccountResponse {
        account_id: authed.account.id,
        username: authed.account.username,
        server_admin: authed.account.server_admin,
        key_version: authed.account.key_version,
        admin_device_id: admin.clone(),
        seq: authed.account.seq,
        admin_key: authed.account.admin_key.clone(),
        devices: devices
            .into_iter()
            .map(|d| DeviceInfo {
                current: d.id == authed.device.id,
                admin: admin.as_deref() == Some(d.id.as_str()),
                id: d.id,
                name: d.name,
                created_at: d.created_at,
                last_seen_at: d.last_seen_at,
                public_key: d.public_key,
            })
            .collect(),
    }))
}

async fn account_keyring(authed: Authed) -> ApiResult<Json<KeyringResponse>> {
    let keyring = serde_json::from_str(&authed.account.keyring).map_err(ApiError::internal)?;
    Ok(Json(KeyringResponse {
        key_version: authed.account.key_version,
        keyring,
    }))
}

async fn own_key_box(State(state): AppStateRef, authed: Authed) -> ApiResult<Json<KeyBoxBody>> {
    let stored = storage(&state, move |s| s.key_box(&authed.device.id))
        .await?
        .ok_or_else(|| ApiError::not_found("this device has no key box yet"))?;
    Ok(Json(KeyBoxBody {
        key_version: stored.key_version,
        key_box: serde_json::from_str(&stored.key_box).map_err(ApiError::internal)?,
    }))
}

async fn set_own_key_box(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<KeyBoxBody>,
) -> ApiResult<StatusCode> {
    if request.key_version != authed.account.key_version {
        return Err(ApiError::bad_request(
            "a device can only store a box for the current key version",
        ));
    }
    let key_box = check_key_box(&request.key_box)?;
    storage(&state, move |s| {
        s.set_key_box(
            &authed.device.id,
            &StoredKeyBox {
                key_box,
                key_version: request.key_version,
            },
        )
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_admin(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<SetAdminRequest>,
) -> ApiResult<StatusCode> {
    authed.require_admin_device()?;
    let account_id = authed.account.id.clone();
    let found = storage(&state, move |s| {
        s.set_admin_device(&authed.account.id, &request.device_id)
    })
    .await?;
    if found {
        state.hub.account_changed(&account_id);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("no such device"))
    }
}

async fn take_over_admin(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<TakeoverRequest>,
) -> ApiResult<StatusCode> {
    check_credentials(&state, &authed.account.username, &request.auth_key).await?;
    let admin_key = check_admin_key(&request.admin_key)?;
    let account_id = authed.account.id.clone();
    storage(&state, move |s| {
        if let Some(key) = &admin_key {
            s.set_admin_key(&account_id, key)?;
        }
        s.set_admin_device(&account_id, &authed.device.id)
    })
    .await?;
    tracing::info!(account = %authed.account.id, "admin device taken over with the passphrase");
    state.hub.account_changed(&authed.account.id);
    Ok(StatusCode::NO_CONTENT)
}

fn check_boxes(
    boxes: std::collections::BTreeMap<String, KeyBox>,
) -> ApiResult<Vec<(String, String)>> {
    boxes
        .into_iter()
        .map(|(device, key_box)| Ok((device, check_key_box(&key_box)?)))
        .collect()
}

async fn rotate(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<RotateRequest>,
) -> ApiResult<StatusCode> {
    authed.require_admin_device()?;
    if request.key_version != authed.account.key_version + 1 {
        return Err(ApiError::bad_request(format!(
            "the next key version is {}",
            authed.account.key_version + 1
        )));
    }
    if !request.key_boxes.contains_key(&authed.device.id) {
        return Err(ApiError::bad_request(
            "the administrator device needs a key box",
        ));
    }
    let auth_key = auth_key_bytes(&request.auth_key)?;
    let keyring = check_keyring(&state, &request.keyring)?;
    let boxes = check_boxes(request.key_boxes)?;
    let admin_key = check_admin_key(&request.admin_key)?;
    let params = state.config.auth_hash;
    let auth_hash = cpu(move || auth::hash_auth_key(&auth_key, &params)).await?;
    let account_id = authed.account.id.clone();
    let key_version = request.key_version;
    let seq = storage(&state, move |s| {
        s.rotate(&account_id, &auth_hash, &keyring, key_version, &boxes)?;
        if let Some(key) = &admin_key {
            s.set_admin_key(&account_id, key)?;
        }
        s.account_seq(&account_id)
    })
    .await?;
    tracing::info!(account = %authed.account.id, key_version, "account key rotated");
    // Other devices pull and notice the new key version.
    state
        .hub
        .publish(&authed.account.id, seq, &authed.device.id);
    // Removed devices are gone from the list.
    state.hub.account_changed(&authed.account.id);
    Ok(StatusCode::NO_CONTENT)
}

async fn replace_key_boxes(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<ReplaceKeyBoxesRequest>,
) -> ApiResult<StatusCode> {
    authed.require_admin_device()?;
    let boxes = check_boxes(request.key_boxes)?;
    let account_id = authed.account.id.clone();
    let replaced = storage(&state, move |s| {
        s.replace_key_boxes(&account_id, request.key_version, &boxes)
    })
    .await?;
    if replaced {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::bad_request(
            "every device needs a box for the current key version",
        ))
    }
}

/// The account's storage limit: its own, or the server's default (spec/SYNC.md, "Storage and
/// quotas").
async fn storage_limit(state: &Arc<AppState>, account_id: &str) -> ApiResult<Option<u64>> {
    let account_id = account_id.to_owned();
    let own = storage(state, move |s| s.quota(&account_id)).await?;
    Ok(own.unwrap_or(state.config.default_quota))
}

async fn account_storage(
    State(state): AppStateRef,
    authed: Authed,
) -> ApiResult<Json<StorageResponse>> {
    let limit = storage_limit(&state, &authed.account.id).await?;
    let account_id = authed.account.id.clone();
    let usage = storage(&state, move |s| s.usage(&account_id)).await?;
    Ok(Json(StorageResponse {
        used: usage.bytes,
        count: usage.count,
        limit,
    }))
}

async fn stale(State(state): AppStateRef, authed: Authed) -> ApiResult<Json<StaleResponse>> {
    let response = storage(&state, move |s| {
        s.stale(
            &authed.account.id,
            authed.account.key_version,
            MAX_STALE as u32,
        )
    })
    .await?;
    Ok(Json(response))
}

/// A device of a local group that connects this server (decision 0021): the administrator
/// device registers the group's other devices with their keys and key boxes.
async fn create_device(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<CreateDeviceRequest>,
) -> ApiResult<Json<CreateDeviceResponse>> {
    authed.require_admin_device()?;
    let public_key = check_public_key(&request.public_key)?;
    let key_box = check_key_box(&request.key_box)?;
    if request.key_version != authed.account.key_version {
        return Err(ApiError::bad_request(format!(
            "the key box must hold key version {}",
            authed.account.key_version
        )));
    }
    let name = device_name(&request.device_name);
    let (token, token_hash) = auth::new_token();
    let account_id = authed.account.id.clone();
    let key_version = request.key_version;
    let device = storage(&state, move |s| {
        s.create_device(
            &account_id,
            &NewDevice {
                name: &name,
                public_key: &public_key,
                key_box: Some(StoredKeyBox {
                    key_box,
                    key_version,
                }),
                token_hash: &token_hash,
            },
            now_ms(),
        )
    })
    .await?;
    tracing::info!(account = %authed.account.id, "device of a local group added");
    state.hub.account_changed(&authed.account.id);
    Ok(Json(CreateDeviceResponse {
        device_id: device.id,
        token,
    }))
}

/// The group stops using this server (decision 0021): all data is deleted at once; the
/// account answers `410` with the group state for the other devices.
async fn leave(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<LeaveRequest>,
) -> ApiResult<StatusCode> {
    authed.require_admin_device()?;
    if request.group.record_type != "group"
        || request.group.ciphertext.len() > 1024 * 1024
        || request.group.ciphertext.is_empty()
    {
        return Err(ApiError::bad_request("group must be a group envelope up to 1 MB"));
    }
    let group = serde_json::to_string(&request.group).map_err(ApiError::internal)?;
    let account_id = authed.account.id.clone();
    let blobs = storage(&state, move |s| s.leave(&account_id, &group, now_ms())).await?;
    for id in &blobs {
        if let Err(e) = state.blobs.delete(&authed.account.id, id).await {
            tracing::warn!("deleting a blob of a group that left: {e}");
        }
    }
    tracing::info!(account = %authed.account.id, blobs = blobs.len(), "group left the server");
    state.hub.account_changed(&authed.account.id);
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_device(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    // Any device may remove another one, but nobody removes the administrator device: a stolen
    // device must not be able to lock the owner out (decision 0011).
    if authed.account.admin_device_id.as_deref() == Some(id.as_str()) {
        return Err(ApiError::forbidden(
            error_code::ADMIN_DEVICE,
            "the administrator device can't be removed",
        ));
    }
    let account_id = authed.account.id.clone();
    let found = storage(&state, move |s| s.delete_device(&authed.account.id, &id)).await?;
    if found {
        // The other devices update their lists; the removed one learns it on its next request.
        state.hub.account_changed(&account_id);
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError::not_found("no such device"))
    }
}

/// Creates an invite and returns its code (used by the API and the command line).
pub fn create_invite_code(
    storage: &dyn Storage,
    created_by: Option<&str>,
    days: u32,
) -> StorageResult<InviteResponse> {
    let code = auth::new_invite_code();
    let now = now_ms();
    let expires_at = now + i64::from(days.clamp(1, 365)) * DAY_MS;
    storage.create_invite(&auth::invite_hash(&code), created_by, now, expires_at)?;
    Ok(InviteResponse { code, expires_at })
}

async fn create_invite(
    State(state): AppStateRef,
    authed: Authed,
    request: Option<Json<InviteRequest>>,
) -> ApiResult<Json<InviteResponse>> {
    if !authed.account.server_admin {
        return Err(ApiError::forbidden(
            error_code::FORBIDDEN,
            "only server admins can create invites",
        ));
    }
    let days = request
        .and_then(|Json(r)| r.expires_in_days)
        .unwrap_or(DEFAULT_INVITE_DAYS);
    let invite = storage(&state, move |s| {
        create_invite_code(s, Some(&authed.account.id), days)
    })
    .await?;
    Ok(Json(invite))
}

fn rejected(message: impl Into<String>) -> PushResult {
    PushResult::Rejected {
        error: error_code::BAD_REQUEST.into(),
        message: message.into(),
    }
}

/// `Err` is the rejection to report for this envelope (rare, so its size does not matter).
#[allow(clippy::result_large_err)]
fn validate(envelope: opennotes_sync::protocol::Envelope) -> Result<IncomingEnvelope, PushResult> {
    if !names::is_valid_record_type(&envelope.record_type) {
        return Err(rejected("invalid record type"));
    }
    if !names::is_valid_record_id(&envelope.id) {
        return Err(rejected("invalid record id"));
    }
    if envelope.kind != KIND_SNAPSHOT {
        return Err(PushResult::Rejected {
            error: error_code::UNSUPPORTED.into(),
            message: format!("envelope kind '{}' is not supported", envelope.kind),
        });
    }
    let base_revision = envelope
        .base_revision
        .ok_or_else(|| rejected("baseRevision is missing"))?;
    if base_revision < 0 || envelope.revision != base_revision + 1 {
        return Err(rejected("revision must be baseRevision + 1"));
    }
    let ciphertext = BASE64
        .decode(&envelope.ciphertext)
        .map_err(|_| rejected("ciphertext is not Base64"))?;
    if ciphertext.len() < 12 + 16 {
        return Err(rejected("ciphertext is too short"));
    }
    if ciphertext.len() > MAX_ENVELOPE_BYTES {
        return Err(PushResult::Rejected {
            error: error_code::TOO_LARGE.into(),
            message: format!("envelopes may have at most {MAX_ENVELOPE_BYTES} bytes"),
        });
    }
    if envelope.key_version == 0 {
        return Err(rejected("keyVersion starts at 1"));
    }
    Ok(IncomingEnvelope {
        record_type: envelope.record_type,
        id: envelope.id,
        kind: envelope.kind,
        revision: envelope.revision,
        key_version: envelope.key_version,
        base_revision,
        deleted: envelope.deleted,
        expires_at: envelope.expires_at,
        ciphertext,
    })
}

async fn push(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<PushRequest>,
) -> ApiResult<Json<PushResponse>> {
    if request.envelopes.len() > MAX_PUSH_ENVELOPES {
        return Err(ApiError::too_large(format!(
            "at most {MAX_PUSH_ENVELOPES} envelopes per request"
        )));
    }
    let incoming: Vec<_> = request.envelopes.into_iter().map(validate).collect();
    // Attachment and clip tombstones, to delete their blobs once accepted (a clip's blob is its
    // file, decision 0018).
    let tombstones: Vec<Option<String>> = incoming
        .iter()
        .map(|e| match e {
            Ok(e)
                if e.deleted
                    && (e.record_type == record_type::ATTACHMENT
                        || e.record_type == record_type::CLIP) =>
            {
                Some(e.id.clone())
            }
            _ => None,
        })
        .collect();
    let limit = storage_limit(&state, &authed.account.id).await?;
    let account_id = authed.account.id.clone();
    let (results, seq) =
        storage(&state, move |s| s.push(&account_id, incoming, now_ms(), limit)).await?;
    let mut accepted = false;
    for (result, tombstone) in results.iter().zip(tombstones) {
        if let PushResult::Ok { .. } = result {
            accepted = true;
            if let Some(id) = tombstone {
                state.blobs.delete(&authed.account.id, &id).await?;
                let account_id = authed.account.id.clone();
                storage(&state, move |s| s.remove_blob(&account_id, &id)).await?;
            }
        }
    }
    if accepted {
        state
            .hub
            .publish(&authed.account.id, seq, &authed.device.id);
    }
    Ok(Json(PushResponse { results, seq }))
}

#[derive(Deserialize)]
struct PullQuery {
    #[serde(default)]
    after: i64,
    limit: Option<u32>,
}

async fn pull(
    State(state): AppStateRef,
    authed: Authed,
    Query(query): Query<PullQuery>,
) -> ApiResult<Json<PullResponse>> {
    let limit = query
        .limit
        .unwrap_or(MAX_PULL_LIMIT)
        .clamp(1, MAX_PULL_LIMIT);
    let after = query.after.max(0);
    let response = storage(&state, move |s| {
        s.pull(&authed.account.id, after, limit, now_ms())
    })
    .await?;
    Ok(Json(response))
}

fn blob_id(id: &str) -> ApiResult<()> {
    if names::is_valid_record_id(id) {
        Ok(())
    } else {
        Err(ApiError::bad_request("invalid blob id"))
    }
}

#[derive(Deserialize)]
struct PutBlobQuery {
    #[serde(default)]
    replace: bool,
}

async fn put_blob(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
    Query(query): Query<PutBlobQuery>,
    request: Request,
) -> ApiResult<StatusCode> {
    blob_id(&id)?;
    // key version + nonce + tag on top of the plain size.
    let max = state.config.max_blob_bytes + 32;
    let too_large = || ApiError::too_large(format!("blobs may have at most {max} bytes"));
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > max) {
        return Err(too_large());
    }
    // New blobs count against the account's limit; replacing one (key rotation) does not grow it.
    let limit = match query.replace {
        true => None,
        false => storage_limit(&state, &authed.account.id).await?,
    };
    let used = match limit {
        Some(_) => {
            let account_id = authed.account.id.clone();
            storage(&state, move |s| s.usage(&account_id))
                .await?
                .bytes
                .total()
        }
        None => 0,
    };
    let over = |size: u64| limit.is_some_and(|limit| used + size > limit);
    let quota_exceeded = || {
        ApiError::new(
            StatusCode::INSUFFICIENT_STORAGE,
            error_code::QUOTA_EXCEEDED,
            format!("the account may store {} bytes", limit.unwrap_or_default()),
        )
    };
    if declared.is_some_and(over) {
        return Err(quota_exceeded());
    }
    let stream = request.into_body().into_data_stream();
    match state
        .blobs
        .put(&authed.account.id, &id, stream, max, query.replace)
        .await?
    {
        PutOutcome::Existed => Ok(StatusCode::OK),
        PutOutcome::TooLarge => Err(too_large()),
        PutOutcome::Malformed => Err(ApiError::bad_request("a blob starts with its key version")),
        PutOutcome::Created { size, .. } if over(size) => {
            // Sent without a length: checked after receiving it.
            state.blobs.delete(&authed.account.id, &id).await?;
            Err(quota_exceeded())
        }
        PutOutcome::Created { size, key_version } => {
            let account_id = authed.account.id.clone();
            storage(&state, move |s| {
                s.add_blob(&account_id, &id, size as i64, key_version, now_ms())
            })
            .await?;
            Ok(StatusCode::CREATED)
        }
    }
}

async fn get_blob(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
) -> ApiResult<Response> {
    blob_id(&id)?;
    let Some((file, size)) = state.blobs.open(&authed.account.id, &id).await? else {
        return Err(ApiError::not_found("no such blob"));
    };
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file));
    Ok((
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_owned()),
            (header::CONTENT_LENGTH, size.to_string()),
        ],
        body,
    )
        .into_response())
}

async fn head_blob(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    blob_id(&id)?;
    if state.blobs.exists(&authed.account.id, &id).await {
        Ok(StatusCode::OK)
    } else {
        Err(ApiError::not_found("no such blob"))
    }
}

fn pairing_gone() -> ApiError {
    ApiError::not_found("the pairing was cancelled or has expired")
}

fn created(pairing: &Pairing, ticket: Option<String>) -> Json<PairingCreated> {
    Json(PairingCreated {
        pairing_id: pairing.id.clone(),
        expires_at: pairing.expires_at,
        ticket,
    })
}

/// The account of a username for the unauthenticated pairing endpoints.
async fn pairing_account(state: &Arc<AppState>, raw: &str) -> ApiResult<Account> {
    let name = username(raw)?;
    storage(state, move |s| s.account_by_username(&name))
        .await?
        .ok_or_else(|| ApiError::not_found("no such account"))
}

async fn create_pairing(
    State(state): AppStateRef,
    authed: Authed,
) -> ApiResult<Json<PairingCreated>> {
    let now = now_ms();
    let pairing = storage(&state, move |s| {
        s.create_pairing(
            &authed.account.id,
            PairingSide::SignedIn,
            None,
            now,
            now + PAIRING_LIFETIME_MS,
        )
    })
    .await?;
    Ok(created(&pairing, None))
}

async fn create_pairing_new(
    State(state): AppStateRef,
    Json(request): Json<PairingUsername>,
) -> ApiResult<Json<PairingCreated>> {
    let account = pairing_account(&state, &request.username).await?;
    let (ticket, ticket_hash) = auth::new_token();
    let now = now_ms();
    let pairing = storage(&state, move |s| {
        s.create_pairing(
            &account.id,
            PairingSide::New,
            Some(&ticket_hash),
            now,
            now + PAIRING_LIFETIME_MS,
        )
    })
    .await?;
    Ok(created(&pairing, Some(ticket)))
}

async fn join_pairing(
    State(state): AppStateRef,
    Json(request): Json<PairingUsername>,
) -> ApiResult<Json<PairingCreated>> {
    let account = pairing_account(&state, &request.username).await?;
    let pairing = storage(&state, move |s| {
        s.open_pairing(&account.id, PairingSide::SignedIn, now_ms())
    })
    .await?
    .ok_or_else(|| ApiError::not_found("there is no open pairing for this account"))?;
    let (ticket, ticket_hash) = auth::new_token();
    let id = pairing.id.clone();
    if !storage(&state, move |s| s.join_pairing(&id, &ticket_hash)).await? {
        return Err(ApiError::new(
            StatusCode::CONFLICT,
            error_code::FORBIDDEN,
            "another device already joined this pairing",
        ));
    }
    Ok(created(&pairing, Some(ticket)))
}

async fn current_pairing(
    State(state): AppStateRef,
    authed: Authed,
) -> ApiResult<Json<PairingCreated>> {
    let pairing = storage(&state, move |s| {
        s.open_pairing(&authed.account.id, PairingSide::New, now_ms())
    })
    .await?
    .ok_or_else(|| ApiError::not_found("no new device is waiting"))?;
    Ok(created(&pairing, None))
}

/// The pairing if `caller` may use it, and which side the caller is.
async fn caller_pairing(
    state: &Arc<AppState>,
    caller: &PairingCaller,
    id: String,
) -> ApiResult<(Pairing, PairingSide)> {
    let pairing = storage(state, move |s| s.pairing(&id, now_ms()))
        .await?
        .ok_or_else(pairing_gone)?;
    let side = match caller {
        PairingCaller::SignedIn(authed) if authed.account.id == pairing.account_id => {
            PairingSide::SignedIn
        }
        PairingCaller::New { ticket_hash } if pairing.ticket_hash.as_ref() == Some(ticket_hash) => {
            PairingSide::New
        }
        _ => return Err(pairing_gone()),
    };
    Ok((pairing, side))
}

async fn pairing_state(
    State(state): AppStateRef,
    caller: PairingCaller,
    Path(id): Path<String>,
) -> ApiResult<Json<PairingState>> {
    let (pairing, side) = caller_pairing(&state, &caller, id).await?;
    let session = match (side, &pairing.session_device_id, &pairing.session_token) {
        (PairingSide::New, Some(device_id), Some(token)) => Some(PairingSession {
            account_id: pairing.account_id.clone(),
            device_id: device_id.clone(),
            token: token.clone(),
        }),
        _ => None,
    };
    Ok(Json(PairingState {
        pairing_id: pairing.id,
        expires_at: pairing.expires_at,
        device: pairing.pake_device,
        new_device: pairing.pake_new,
        request: pairing.request,
        response: pairing.response,
        session,
    }))
}

fn small(value: &str, what: &str) -> ApiResult<()> {
    if value.is_empty() || value.len() > 16 * 1024 {
        return Err(ApiError::bad_request(format!(
            "{what} is empty or too large"
        )));
    }
    Ok(())
}

async fn pairing_pake(
    State(state): AppStateRef,
    caller: PairingCaller,
    Path(id): Path<String>,
    Json(body): Json<PakeBody>,
) -> ApiResult<StatusCode> {
    small(&body.message, "message")?;
    let (pairing, side) = caller_pairing(&state, &caller, id).await?;
    let field = match side {
        PairingSide::SignedIn => PairingField::PakeDevice,
        PairingSide::New => PairingField::PakeNew,
    };
    if !storage(&state, move |s| {
        s.set_pairing_field(&pairing.id, field, &body.message)
    })
    .await?
    {
        return Err(ApiError::bad_request("the message was already sent"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn pairing_request(
    State(state): AppStateRef,
    caller: PairingCaller,
    Path(id): Path<String>,
    Json(body): Json<PairingRequestBody>,
) -> ApiResult<StatusCode> {
    small(&body.request, "request")?;
    let (pairing, side) = caller_pairing(&state, &caller, id).await?;
    if side != PairingSide::New {
        return Err(ApiError::bad_request(
            "only the new device sends the request",
        ));
    }
    if !storage(&state, move |s| {
        s.set_pairing_field(&pairing.id, PairingField::Request, &body.request)
    })
    .await?
    {
        return Err(ApiError::bad_request("the request was already sent"));
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn approve_pairing(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
    Json(body): Json<ApproveRequest>,
) -> ApiResult<StatusCode> {
    small(&body.response, "response")?;
    let caller = PairingCaller::SignedIn(Box::new(authed));
    let (pairing, _) = caller_pairing(&state, &caller, id).await?;
    if pairing.request.is_none() || pairing.session_device_id.is_some() {
        return Err(ApiError::bad_request("nothing to approve"));
    }
    let public_key = check_public_key(&body.public_key)?;
    let key_box = check_key_box(&body.key_box)?;
    let PairingCaller::SignedIn(authed) = caller else {
        unreachable!()
    };
    let name = device_name(&body.device_name);
    let (token, token_hash) = auth::new_token();
    let key_version = authed.account.key_version;
    let device = storage(&state, move |s| {
        s.approve_pairing(
            &pairing,
            &NewDevice {
                name: &name,
                public_key: &public_key,
                key_box: Some(StoredKeyBox {
                    key_box,
                    key_version,
                }),
                token_hash: &token_hash,
            },
            &token,
            &body.response,
            now_ms(),
        )
    })
    .await?;
    tracing::info!(account = %authed.account.id, device = %device.id, "device added by pairing");
    state.hub.account_changed(&authed.account.id);
    Ok(StatusCode::NO_CONTENT)
}

async fn cancel_pairing(
    State(state): AppStateRef,
    caller: PairingCaller,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let (pairing, _) = caller_pairing(&state, &caller, id).await?;
    storage(&state, move |s| s.delete_pairing(&pairing.id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn events(State(state): AppStateRef, authed: Authed, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| run_socket(socket, state, authed))
}

fn seq_message(seq: i64) -> Message {
    server_message(&ServerMessage::Seq { seq })
}

fn server_message(message: &ServerMessage) -> Message {
    let json = serde_json::to_string(message).expect("serializable");
    Message::Text(json.into())
}

async fn run_socket(mut socket: WebSocket, state: Arc<AppState>, authed: Authed) {
    state.metrics.websockets.fetch_add(1, Ordering::Relaxed);
    let account_id = authed.account.id.clone();
    let mut events = state.hub.subscribe(&account_id);
    let mut shutdown = state.shutdown.clone();
    let current = |state: Arc<AppState>, account_id: String| async move {
        storage(&state, move |s| s.account_seq(&account_id)).await
    };
    if let Ok(seq) = current(state.clone(), account_id.clone()).await {
        let _ = socket.send(seq_message(seq)).await;
    }
    let mut ping = tokio::time::interval(PING_INTERVAL);
    ping.tick().await;
    loop {
        tokio::select! {
            event = events.recv() => match event {
                Ok(HubEvent::Seq { origin_device, .. }) if origin_device == authed.device.id => {}
                Ok(HubEvent::Seq { seq, .. }) => {
                    if socket.send(seq_message(seq)).await.is_err() {
                        break;
                    }
                }
                Ok(HubEvent::Account) => {
                    if socket.send(server_message(&ServerMessage::Account)).await.is_err() {
                        break;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                    match current(state.clone(), account_id.clone()).await {
                        Ok(seq) if socket.send(seq_message(seq)).await.is_ok() => {}
                        _ => break,
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            },
            _ = ping.tick() => {
                if socket.send(Message::Ping(Default::default())).await.is_err() {
                    break;
                }
            }
            message = socket.recv() => match message {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                // v1 clients send nothing; unknown messages are ignored.
                Some(Ok(_)) => {}
            },
            _ = shutdown.changed() => {
                let _ = socket.send(Message::Close(None)).await;
                break;
            }
        }
    }
    state.metrics.websockets.fetch_sub(1, Ordering::Relaxed);
}
