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
use opennotes_sync::keys::{KDF_ARGON2ID, WrappedAccountKey};
use opennotes_sync::names::{self, record_type};
use opennotes_sync::protocol::{
    AccountResponse, ChangePasswordRequest, DeviceInfo, InfoResponse, InviteRequest,
    InviteResponse, LoginRequest, MAX_ENVELOPE_BYTES, MAX_PULL_LIMIT, MAX_PUSH_BYTES,
    MAX_PUSH_ENVELOPES, PreloginRequest, PullResponse, PushRequest, PushResponse, PushResult,
    RegisterRequest, ServerMessage, SessionResponse, error_code,
};
use serde::Deserialize;

use crate::AppState;
use crate::auth::{self, now_ms};
use crate::blobs::PutOutcome;
use crate::config::Registration;
use crate::error::{ApiError, ApiResult};
use crate::storage::{
    Account, Device, IncomingEnvelope, NewAccount, Storage, StorageError, StorageResult,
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
        .route("/account/key", get(account_key))
        .route("/account/password", put(change_password))
        .route("/devices/{id}", delete(delete_device))
        .route("/invites", post(create_invite))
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

impl FromRequestParts<Arc<AppState>> for Authed {
    type Rejection = ApiError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &Arc<AppState>,
    ) -> Result<Self, Self::Rejection> {
        let header_token = parts
            .headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("Bearer "))
            .map(str::to_owned);
        let query_token = || {
            parts.uri.query().and_then(|q| {
                q.split('&')
                    .find_map(|pair| pair.strip_prefix("token="))
                    .map(str::to_owned)
            })
        };
        let token = header_token
            .or_else(query_token)
            .ok_or_else(|| ApiError::unauthorized("missing token"))?;
        let hash = auth::sha256(token.trim().as_bytes());
        let now = now_ms();
        match storage(state, move |s| s.authenticate(&hash, now)).await? {
            Some((account, device)) => Ok(Authed { account, device }),
            None => Err(ApiError::unauthorized("invalid or revoked token")),
        }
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
        server: format!("opennotes-server {}", env!("CARGO_PKG_VERSION")),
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

/// Checks an uploaded wrapped account key (CRYPTO.md: Argon2id, no hint, minimum parameters).
fn check_wrapped_key(state: &AppState, key: &WrappedAccountKey) -> ApiResult<String> {
    if key.kdf != KDF_ARGON2ID {
        return Err(ApiError::bad_request("accountKey must use argon2id"));
    }
    if key.hint.is_some() {
        return Err(ApiError::bad_request(
            "accountKey must not contain a password hint",
        ));
    }
    if !key.params().at_least(&state.config.min_kdf) || key.parallelism == 0 {
        return Err(ApiError::bad_request(format!(
            "accountKey parameters are too weak (minimum {} KiB, {} passes)",
            state.config.min_kdf.memory_kib, state.config.min_kdf.passes
        )));
    }
    let salt_ok = BASE64.decode(&key.salt).is_ok_and(|s| s.len() >= 16);
    let wrapped_ok = BASE64
        .decode(&key.wrapped_key)
        .is_ok_and(|w| w.len() == 12 + 32 + 16);
    if !salt_ok || !wrapped_ok {
        return Err(ApiError::bad_request(
            "accountKey salt or wrappedKey is malformed",
        ));
    }
    serde_json::to_string(key).map_err(ApiError::internal)
}

async fn prelogin(
    State(state): AppStateRef,
    Json(request): Json<PreloginRequest>,
) -> ApiResult<Response> {
    let name = username(&request.username)?;
    let lookup = name.clone();
    let account = storage(&state, move |s| s.account_by_username(&lookup)).await?;
    let response = match account
        .and_then(|a| serde_json::from_str::<WrappedAccountKey>(&a.wrapped_key).ok())
    {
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
    let wrapped_key = check_wrapped_key(&state, &request.account_key)?;
    let params = state.config.auth_hash;
    let auth_hash = cpu(move || auth::hash_auth_key(&auth_key, &params)).await?;
    let (token, token_hash) = auth::new_token();
    let device = device_name(&request.device_name);
    let (account, device) = storage(&state, move |s| {
        s.create_account(&NewAccount {
            username: &name,
            auth_hash: &auth_hash,
            wrapped_key: &wrapped_key,
            invite_hash: invite_hash.as_deref(),
            device_name: &device,
            token_hash: &token_hash,
            now: now_ms(),
        })
    })
    .await?;
    tracing::info!(account = %account.id, admin = account.admin, "account registered");
    Ok(Json(SessionResponse {
        account_id: account.id,
        device_id: device.id,
        token,
        admin: account.admin,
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
            Err(ApiError::unauthorized("wrong username or password"))
        }
    }
}

async fn login(
    State(state): AppStateRef,
    Json(request): Json<LoginRequest>,
) -> ApiResult<Json<SessionResponse>> {
    let account = check_credentials(&state, &request.username, &request.auth_key).await?;
    let (token, token_hash) = auth::new_token();
    let name = device_name(&request.device_name);
    let account_id = account.id.clone();
    let device = storage(&state, move |s| {
        s.create_device(&account_id, &name, &token_hash, now_ms())
    })
    .await?;
    Ok(Json(SessionResponse {
        account_id: account.id,
        device_id: device.id,
        token,
        admin: account.admin,
    }))
}

async fn logout(State(state): AppStateRef, authed: Authed) -> ApiResult<StatusCode> {
    storage(&state, move |s| {
        s.delete_device(&authed.account.id, &authed.device.id)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn account(State(state): AppStateRef, authed: Authed) -> ApiResult<Json<AccountResponse>> {
    let account_id = authed.account.id.clone();
    let devices = storage(&state, move |s| s.devices(&account_id)).await?;
    Ok(Json(AccountResponse {
        account_id: authed.account.id,
        username: authed.account.username,
        admin: authed.account.admin,
        seq: authed.account.seq,
        devices: devices
            .into_iter()
            .map(|d| DeviceInfo {
                current: d.id == authed.device.id,
                id: d.id,
                name: d.name,
                created_at: d.created_at,
                last_seen_at: d.last_seen_at,
            })
            .collect(),
    }))
}

async fn account_key(authed: Authed) -> ApiResult<Response> {
    Ok((
        [(header::CONTENT_TYPE, "application/json")],
        authed.account.wrapped_key,
    )
        .into_response())
}

async fn change_password(
    State(state): AppStateRef,
    authed: Authed,
    Json(request): Json<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    check_credentials(&state, &authed.account.username, &request.auth_key).await?;
    let new_key = auth_key_bytes(&request.new_auth_key)?;
    let wrapped_key = check_wrapped_key(&state, &request.account_key)?;
    let params = state.config.auth_hash;
    let auth_hash = cpu(move || auth::hash_auth_key(&new_key, &params)).await?;
    storage(&state, move |s| {
        s.set_credentials(&authed.account.id, &auth_hash, &wrapped_key)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_device(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
) -> ApiResult<StatusCode> {
    let found = storage(&state, move |s| s.delete_device(&authed.account.id, &id)).await?;
    if found {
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
    if !authed.account.admin {
        return Err(ApiError::forbidden(
            error_code::FORBIDDEN,
            "only admins can create invites",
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
    Ok(IncomingEnvelope {
        record_type: envelope.record_type,
        id: envelope.id,
        kind: envelope.kind,
        revision: envelope.revision,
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
    // Attachment tombstones, to delete their blobs once accepted.
    let tombstones: Vec<Option<String>> = incoming
        .iter()
        .map(|e| match e {
            Ok(e) if e.deleted && e.record_type == record_type::ATTACHMENT => Some(e.id.clone()),
            _ => None,
        })
        .collect();
    let account_id = authed.account.id.clone();
    let (results, seq) = storage(&state, move |s| s.push(&account_id, incoming, now_ms())).await?;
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

async fn put_blob(
    State(state): AppStateRef,
    authed: Authed,
    Path(id): Path<String>,
    request: Request,
) -> ApiResult<StatusCode> {
    blob_id(&id)?;
    // nonce + tag on top of the plain size.
    let max = state.config.max_blob_bytes + 28;
    let too_large = || ApiError::too_large(format!("blobs may have at most {max} bytes"));
    let declared = request
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok());
    if declared.is_some_and(|len| len > max) {
        return Err(too_large());
    }
    let stream = request.into_body().into_data_stream();
    match state
        .blobs
        .put(&authed.account.id, &id, stream, max)
        .await?
    {
        PutOutcome::Existed => Ok(StatusCode::OK),
        PutOutcome::TooLarge => Err(too_large()),
        PutOutcome::Created(size) => {
            let account_id = authed.account.id.clone();
            storage(&state, move |s| {
                s.add_blob(&account_id, &id, size as i64, now_ms())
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

async fn events(State(state): AppStateRef, authed: Authed, ws: WebSocketUpgrade) -> Response {
    ws.on_upgrade(move |socket| run_socket(socket, state, authed))
}

fn seq_message(seq: i64) -> Message {
    let json = serde_json::to_string(&ServerMessage::Seq { seq }).expect("serializable");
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
                Ok(event) if event.origin_device == authed.device.id => {}
                Ok(event) => {
                    if socket.send(seq_message(event.seq)).await.is_err() {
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
