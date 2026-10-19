//! Registering an account, joining it with another device and leaving it (spec/SYNC.md,
//! "Accounts and keys"). The password never leaves the device: only the auth key derived from it
//! and the Argon2id-wrapped account key are sent.

use opennotes_sync::keys::{self, KdfParams};
use opennotes_sync::protocol::{ChangePasswordRequest, DeviceInfo, LoginRequest, RegisterRequest};
use opennotes_sync::storage::{SyncAccount, SyncStorage};

use crate::http::HttpClient;
use crate::{Result, SyncError};

/// Creates an account with a new random account key and starts syncing this device with it.
pub fn register(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    password: &str,
    invite_code: Option<&str>,
    device_name: &str,
) -> Result<SyncAccount> {
    register_with_params(
        store,
        server_url,
        username,
        password,
        invite_code,
        device_name,
        &KdfParams::DEFAULT,
    )
}

/// [`register`] with explicit Argon2id parameters (tests use cheap ones).
pub fn register_with_params(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    password: &str,
    invite_code: Option<&str>,
    device_name: &str,
    params: &KdfParams,
) -> Result<SyncAccount> {
    let account_key = keys::generate_account_key();
    let (wrapped, derived) = keys::wrap_account_key(&account_key, password, params)?;
    let client = HttpClient::new(server_url, None);
    let session = client.register(&RegisterRequest {
        username: username.into(),
        auth_key: derived.auth_key_base64(),
        account_key: wrapped,
        invite_code: invite_code
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
        device_name: device_name.into(),
    })?;
    let account = SyncAccount {
        server_url: client.server_url().to_owned(),
        username: opennotes_sync::names::normalize_username(username)
            .unwrap_or_else(|| username.to_owned()),
        account_id: session.account_id,
        device_id: session.device_id,
        token: session.token,
        account_key,
        last_seq: 0,
    };
    start_syncing(store, &account)?;
    Ok(account)
}

/// Logs this device in to an existing account (joining it) and starts syncing. The device keeps
/// its local data key; its existing notes are merged into the account on the first sync.
pub fn login(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    password: &str,
    device_name: &str,
) -> Result<SyncAccount> {
    let mut client = HttpClient::new(server_url, None);
    let prelogin = client.prelogin(username)?;
    let derived = keys::derive_keys_for_login(password, &prelogin)?;
    let session = client.login(&LoginRequest {
        username: username.into(),
        auth_key: derived.auth_key_base64(),
        device_name: device_name.into(),
    })?;
    client.set_token(Some(&session.token));
    let wrapped = client.account_key()?;
    // The server proved nothing about the wrapped key; a wrong one simply fails to decrypt.
    let account_key = keys::unwrap_account_key_with(&wrapped, &derived).map_err(|e| match e {
        opennotes_core::Error::WrongKeyOrCorrupted => SyncError::WrongCredentials,
        other => SyncError::Core(other),
    })?;
    let account = SyncAccount {
        server_url: client.server_url().to_owned(),
        username: opennotes_sync::names::normalize_username(username)
            .unwrap_or_else(|| username.to_owned()),
        account_id: session.account_id,
        device_id: session.device_id,
        token: session.token,
        account_key,
        last_seq: 0,
    };
    start_syncing(store, &account)?;
    Ok(account)
}

/// Stops syncing on this device. Tells the server to revoke the token if it is reachable; local
/// notes stay.
pub fn logout(store: &mut dyn SyncStorage) -> Result<()> {
    if let Some(account) = store.account()? {
        let client = HttpClient::new(&account.server_url, Some(&account.token));
        if let Err(e) = client.logout() {
            log::warn!("logout on the server failed (continuing locally): {e}");
        }
    }
    store.delete_account()?;
    store.reset_sync_state()?;
    Ok(())
}

/// Stores the account. If this device synced with a different account before, the sync state of
/// all records is reset so everything is pushed (and merged) again.
fn start_syncing(store: &mut dyn SyncStorage, account: &SyncAccount) -> Result<()> {
    if store.account()?.is_some_and(|previous| {
        previous.account_id != account.account_id || previous.server_url != account.server_url
    }) {
        store.reset_sync_state()?;
    }
    store.save_account(account)?;
    Ok(())
}

fn client(store: &dyn SyncStorage) -> Result<HttpClient> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    Ok(HttpClient::new(&account.server_url, Some(&account.token)))
}

/// The devices logged in to the account (`current` marks this one).
pub fn devices(store: &dyn SyncStorage) -> Result<Vec<DeviceInfo>> {
    Ok(client(store)?.account()?.devices)
}

/// Logs another device out of the account; it can no longer sync until it logs in again.
pub fn remove_device(store: &dyn SyncStorage, device_id: &str) -> Result<()> {
    client(store)?.delete_device(device_id)
}

/// Changes the encryption password of the account: re-wraps the account key, new auth key.
pub fn change_password(
    store: &dyn SyncStorage,
    old_password: &str,
    new_password: &str,
) -> Result<()> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    let old = keys::derive_keys_for_login(old_password, &client.prelogin(&account.username)?)?;
    let (wrapped, new) =
        keys::wrap_account_key(&account.account_key, new_password, &KdfParams::DEFAULT)?;
    client
        .change_password(&ChangePasswordRequest {
            auth_key: old.auth_key_base64(),
            new_auth_key: new.auth_key_base64(),
            account_key: wrapped,
        })
        .map_err(|e| match e {
            SyncError::Unauthorized => SyncError::WrongCredentials,
            other => other,
        })
}
