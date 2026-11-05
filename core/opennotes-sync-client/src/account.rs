//! Accounts of protocol 2 (spec/SYNC.md, "Accounts and keys", decision 0011): registering with a
//! new recovery passphrase, logging a device in with the passphrase, devices and the admin device,
//! and regenerating passphrase and account key. The passphrase never leaves the device: only the
//! auth key derived from it and the wrapped current key are sent.

use std::collections::BTreeMap;

use opennotes_sync::group::AdminKey;
use opennotes_sync::keys::{self, DeviceKey, KdfParams, Keyring, Passphrase};
use opennotes_sync::protocol::{
    AccountResponse, DeviceInfo, KeyBoxBody, LoginRequest, RegisterRequest, ReplaceKeyBoxesRequest,
    RotateRequest,
};
use opennotes_sync::storage::{SyncAccount, SyncStorage};

use crate::http::HttpClient;
use crate::{Result, SyncError};

fn normalized(username: &str) -> String {
    opennotes_sync::names::normalize_username(username).unwrap_or_else(|| username.to_owned())
}

/// Creates an account with a new keyring and recovery passphrase and starts syncing this device
/// with it (it becomes the administrator device). Show the returned passphrase once.
pub fn register(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    invite_code: Option<&str>,
    device_name: &str,
) -> Result<(SyncAccount, Passphrase)> {
    register_with_params(
        store,
        server_url,
        username,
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
    invite_code: Option<&str>,
    device_name: &str,
    params: &KdfParams,
) -> Result<(SyncAccount, Passphrase)> {
    let keyring = Keyring::generate();
    let passphrase = Passphrase::generate();
    let device = DeviceKey::generate();
    let (wrapped, derived) = keys::wrap_keyring(&keyring, &passphrase, params)?;
    let client = HttpClient::new(server_url, None);
    let session = client.register(&RegisterRequest {
        username: username.into(),
        auth_key: derived.auth_key_base64(),
        keyring: wrapped,
        key_version: keyring.current_version(),
        invite_code: invite_code
            .map(str::trim)
            .filter(|c| !c.is_empty())
            .map(str::to_owned),
        device_name: device_name.into(),
        public_key: device.public_base64(),
        key_box: keys::seal_key_box(&keyring, &device.public_base64())?,
        admin_key: Some(admin_public(&derived)),
    })?;
    let mut account = SyncAccount {
        server_url: client.server_url().to_owned(),
        username: normalized(username),
        account_id: session.account_id,
        device_id: session.device_id,
        token: session.token,
        secrets: SyncAccount::encode_secrets(&keyring, &device),
        last_seq: 0,
    };
    remember_admin_key(&mut account, &derived, true)?;
    start_syncing(store, &account)?;
    Ok((account, passphrase))
}

/// Logs this device in with the recovery passphrase (when no other device can pair it) and starts
/// syncing. The device keeps its local data key; its notes are merged into the account on the
/// first sync. With `claim_admin` it also becomes the administrator device (the passphrase
/// proves the right to it, as with [`take_over_admin`]).
pub fn login(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    passphrase: &str,
    device_name: &str,
    claim_admin: bool,
) -> Result<SyncAccount> {
    let passphrase = Passphrase::parse(passphrase)?;
    let mut client = HttpClient::new(server_url, None);
    let derived = passphrase.keys_for_login(&client.prelogin(username)?)?;
    let device = DeviceKey::generate();
    let session = client.login(&LoginRequest {
        username: username.into(),
        auth_key: derived.auth_key_base64(),
        device_name: device_name.into(),
        public_key: device.public_base64(),
    })?;
    client.set_token(Some(&session.token));
    let wrapped = client.keyring()?;
    // The server proved nothing about the wrapped keyring; a wrong one simply fails to decrypt.
    let keyring = keys::unwrap_keyring(&wrapped.keyring, &derived).map_err(|e| match e {
        opennotes_core::Error::WrongKeyOrCorrupted => SyncError::WrongCredentials,
        other => SyncError::Core(other),
    })?;
    client.set_own_key_box(&KeyBoxBody {
        key_version: keyring.current_version(),
        key_box: keys::seal_key_box(&keyring, &device.public_base64())?,
    })?;
    if claim_admin {
        client.take_over_admin(&derived.auth_key_base64(), Some(&admin_public(&derived)))?;
    }
    let mut account = SyncAccount {
        server_url: client.server_url().to_owned(),
        username: normalized(username),
        account_id: session.account_id,
        device_id: session.device_id,
        token: session.token,
        secrets: SyncAccount::encode_secrets(&keyring, &device),
        last_seq: 0,
    };
    remember_admin_key(&mut account, &derived, claim_admin)?;
    start_syncing(store, &account)?;
    Ok(account)
}

/// The administrator's public key derived from the passphrase (decision 0021).
pub(crate) fn admin_public(derived: &keys::PassphraseKeys) -> String {
    AdminKey::from_seed(&derived.admin_seed).public_base64()
}

/// Caches the account's administrator key; the administrator device also keeps the signing
/// key (it signs the group state when the group leaves the server).
pub(crate) fn remember_admin_key(
    account: &mut SyncAccount,
    derived: &keys::PassphraseKeys,
    is_admin: bool,
) -> Result<()> {
    account.set_server_admin_key(Some(&admin_public(derived)))?;
    if is_admin {
        account.set_admin_key(Some(&AdminKey::from_seed(&derived.admin_seed)))?;
    }
    Ok(())
}

/// Stops syncing on this device and tells the server to revoke the token. Local notes stay. The
/// admin device can only leave as the last device ([`SyncError::AdminDevice`]); if the server
/// can't be reached, the device leaves locally anyway.
pub fn logout(store: &mut dyn SyncStorage) -> Result<()> {
    if let Some(account) = store.account()? {
        let client = HttpClient::new(&account.server_url, Some(&account.token));
        match client.logout() {
            Ok(()) | Err(SyncError::Unauthorized) => {}
            Err(e @ SyncError::AdminDevice(_)) => return Err(e),
            Err(e) => log::warn!("logout on the server failed (continuing locally): {e}"),
        }
    }
    forget(store)
}

/// Deletes this device's sync data (account, keys, sync state); the notes stay.
pub fn forget(store: &mut dyn SyncStorage) -> Result<()> {
    store.delete_account()?;
    store.reset_sync_state()?;
    Ok(())
}

/// Stores the account. If this device synced with a different account before, the sync state of
/// all records is reset so everything is pushed (and merged) again.
pub(crate) fn start_syncing(store: &mut dyn SyncStorage, account: &SyncAccount) -> Result<()> {
    if store.account()?.is_some_and(|previous| {
        previous.account_id != account.account_id || previous.server_url != account.server_url
    }) {
        store.reset_sync_state()?;
    }
    store.save_account(account)?;
    Ok(())
}

pub(crate) fn client(store: &dyn SyncStorage) -> Result<(SyncAccount, HttpClient)> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let client = HttpClient::new(&account.server_url, Some(&account.token));
    Ok((account, client))
}

/// The account as the server sees it: devices, admin device, key version.
pub fn account_info(store: &dyn SyncStorage) -> Result<AccountResponse> {
    client(store)?.1.account()
}

/// The devices of the account (`current` marks this one, `admin` the admin device).
pub fn devices(store: &dyn SyncStorage) -> Result<Vec<DeviceInfo>> {
    Ok(account_info(store)?.devices)
}

/// What the account stores on the server and its limit (spec/SYNC.md, "Storage and quotas").
pub fn storage_usage(store: &dyn SyncStorage) -> Result<opennotes_sync::protocol::StorageResponse> {
    client(store)?.1.storage()
}

/// Removes another device (any device may, but not the administrator device). It can't sync any
/// more; offer
/// [`regenerate`] afterwards so it can't read what is stored on the server from then on.
pub fn remove_device(store: &dyn SyncStorage, device_id: &str) -> Result<()> {
    client(store)?.1.delete_device(device_id)
}

/// Hands the admin role to another device (administrator device only).
pub fn set_admin_device(store: &dyn SyncStorage, device_id: &str) -> Result<()> {
    client(store)?.1.set_admin(device_id)
}

/// Makes this device the admin device with the passphrase.
pub fn take_over_admin(store: &dyn SyncStorage, passphrase: &str) -> Result<()> {
    let passphrase = Passphrase::parse(passphrase)?;
    let (account, client) = client(store)?;
    let derived = passphrase.keys_for_login(&client.prelogin(&account.username)?)?;
    client.take_over_admin(&derived.auth_key_base64(), Some(&admin_public(&derived)))
}

/// "Regenerate secret" (administrator device only): a new passphrase and a new account key; every device
/// except those in `remove` gets the new key, the removed ones are logged out. Sync passes then
/// re-encrypt what is on the server. Show the returned passphrase once.
pub fn regenerate(store: &mut dyn SyncStorage, remove: &[String]) -> Result<Passphrase> {
    regenerate_with_params(store, remove, &KdfParams::DEFAULT)
}

/// [`regenerate`] with explicit Argon2id parameters (tests use cheap ones).
pub fn regenerate_with_params(
    store: &mut dyn SyncStorage,
    remove: &[String],
    params: &KdfParams,
) -> Result<Passphrase> {
    let (mut account, client) = client(store)?;
    let info = client.account()?;
    let keyring = account.keyring()?;
    if info.key_version > keyring.current_version() {
        return Err(SyncError::Core(opennotes_core::Error::Unsupported(
            "sync first: this device does not have the newest key yet".into(),
        )));
    }
    let rotated = keyring.with_new_key();
    let passphrase = Passphrase::generate();
    let (wrapped, derived) = keys::wrap_keyring(&rotated, &passphrase, params)?;
    let mut key_boxes = BTreeMap::new();
    for device in info.devices.iter().filter(|d| !remove.contains(&d.id)) {
        key_boxes.insert(
            device.id.clone(),
            keys::seal_key_box(&rotated, &device.public_key)?,
        );
    }
    client.rotate(&RotateRequest {
        auth_key: derived.auth_key_base64(),
        keyring: wrapped,
        key_version: rotated.current_version(),
        key_boxes,
        admin_key: Some(admin_public(&derived)),
    })?;
    account.set_keyring(&rotated)?;
    remember_admin_key(&mut account, &derived, true)?;
    store.save_account(&account)?;
    Ok(passphrase)
}

/// Reads this device's key box and stores its keyring if it is at least as new as the local one.
/// Returns whether the keyring changed.
pub(crate) fn refresh_keyring(store: &mut dyn SyncStorage, client: &HttpClient) -> Result<bool> {
    let Some(mut account) = store.account()? else {
        return Err(SyncError::NotConfigured);
    };
    let Some(body) = client.own_key_box()? else {
        return Ok(false);
    };
    let local = account.keyring()?;
    if body.key_version < local.current_version() {
        return Ok(false);
    }
    let boxed = keys::open_key_box(&body.key_box, &account.device_key()?)?;
    if boxed == local {
        return Ok(false);
    }
    account.set_keyring(&boxed)?;
    store.save_account(&account)?;
    Ok(true)
}

/// After re-encryption: gives every device a box with only the current key (admin device only;
/// others get [`SyncError::AdminDevice`]).
pub(crate) fn drop_old_keys(store: &dyn SyncStorage, client: &HttpClient) -> Result<()> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let current = account.keyring()?.only_current();
    let info = client.account()?;
    let mut key_boxes = BTreeMap::new();
    for device in &info.devices {
        key_boxes.insert(
            device.id.clone(),
            keys::seal_key_box(&current, &device.public_key)?,
        );
    }
    client.replace_key_boxes(&ReplaceKeyBoxesRequest {
        key_version: current.current_version(),
        key_boxes,
    })
}
