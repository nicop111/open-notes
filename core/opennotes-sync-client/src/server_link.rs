//! Moving a group between local and server (spec/SYNC.md, "Connecting a server", "Leaving the
//! server", decision 0021):
//!
//! - [`connect`]: the administrator device of a local group registers an account with the
//!   group's keyring, creates a server device for every member and hands each its token in a new
//!   epoch, sealed to its key.
//! - [`leave`]: the administrator device of a server group downloads every file, signs a local
//!   epoch with the administrator key and tells the server to forget the data; the other devices
//!   learn it from `410 group_left` ([`left`]) or from a peer.

use std::collections::BTreeMap;

use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::group::{
    AdminKey, GroupDevice, GroupKdf, GroupState, SERVER_TOKEN_LABEL, ServerLink, ServerToken,
};
use opennotes_sync::keys::{self, Passphrase, decode_base64};
use opennotes_sync::protocol::{
    CreateDeviceRequest, Envelope, LeaveRequest, RegisterRequest, error_code,
};
use opennotes_sync::storage::SyncStorage;

use crate::http::HttpClient;
use crate::{Result, SyncError, account, engine, group};

/// Record type of the group state envelope a group leaves behind.
pub const GROUP_TYPE: &str = "group";

/// Connects a server to this local group (administrator device). `passphrase` is the group's
/// current one (it wraps the keyring for the server and proves the role).
pub fn connect(
    store: &mut dyn SyncStorage,
    server_url: &str,
    username: &str,
    invite_code: Option<&str>,
    passphrase: &str,
    device_name: &str,
) -> Result<()> {
    let account = store.account()?.ok_or(SyncError::NotConfigured)?;
    if !account.is_local() {
        return Err(SyncError::Server {
            status: 0,
            code: error_code::BAD_REQUEST.into(),
            message: "this group already uses a server".into(),
        });
    }
    let admin = account
        .admin_key()?
        .ok_or_else(|| SyncError::AdminDevice(String::new()))?;
    let mut state = account.group()?.ok_or(SyncError::NotConfigured)?;
    let passphrase = Passphrase::parse(passphrase).map_err(|_| SyncError::WrongCredentials)?;
    let salt = decode_base64(&state.epoch.kdf.salt, "salt")?;
    let keyring = account.keyring()?;
    let (wrapped, derived) =
        keys::wrap_keyring_with_salt(&keyring, &passphrase, &state.epoch.kdf.params(), &salt)?;
    if account::admin_public(&derived) != state.epoch.admin_key {
        return Err(SyncError::WrongCredentials);
    }
    let device = account.device_key()?;
    let me = device.public_base64();
    let mut client = HttpClient::new(server_url, None);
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
        public_key: me.clone(),
        key_box: keys::seal_key_box(&keyring.only_current(), &me)?,
        admin_key: Some(state.epoch.admin_key.clone()),
    })?;
    client.set_token(Some(&session.token));
    // Every other member gets a server device; its token travels sealed to its key.
    let mut tokens = BTreeMap::new();
    for member in state.devices().into_iter().filter(|d| d.peer_key != me) {
        let created = client.create_device(&CreateDeviceRequest {
            public_key: member.peer_key.clone(),
            device_name: member.name.clone(),
            key_box: keys::seal_key_box(&keyring.only_current(), &member.peer_key)?,
            key_version: keyring.current_version(),
        })?;
        let token = serde_json::to_vec(&ServerToken {
            device_id: created.device_id,
            token: created.token,
        })
        .expect("serializable");
        tokens.insert(
            member.peer_key.clone(),
            keys::seal_to(&member.peer_key, &token, SERVER_TOKEN_LABEL)?,
        );
    }
    let link = ServerLink {
        url: client.server_url().to_owned(),
        username: account_username(username),
        account_id: session.account_id.clone(),
        devices: tokens,
    };
    state.next_epoch(&admin, |epoch| epoch.server = Some(link.clone()));
    let mut connected = account.clone();
    connected.server_url = link.url.clone();
    connected.username = link.username.clone();
    connected.account_id = session.account_id;
    connected.device_id = session.device_id;
    connected.token = session.token;
    connected.last_seq = 0;
    connected.set_group(Some(&state))?;
    connected.set_server_admin_key(Some(&state.epoch.admin_key))?;
    account::start_syncing(store, &connected)?;
    Ok(())
}

fn account_username(username: &str) -> String {
    opennotes_sync::names::normalize_username(username).unwrap_or_else(|| username.to_owned())
}

/// The group stops using its server (administrator device). Without the administrator key on
/// this device, `passphrase` provides it. Everything the server has is downloaded first.
pub fn leave(
    store: &mut dyn SyncStorage,
    passphrase: Option<&str>,
    device_name: &str,
) -> Result<()> {
    if store.account()?.is_some_and(|a| a.is_local()) {
        return Err(SyncError::NotConfigured);
    }
    // Everything the server has first: records with a pass, then every file.
    engine::sync_once(store)?;
    let (mut account, client) = account::client(store)?;
    let info = client.account()?;
    let wrapped = client.keyring()?.keyring;
    let kdf = GroupKdf {
        salt: wrapped.salt.clone(),
        memory_kib: wrapped.memory_kib,
        passes: wrapped.passes,
        parallelism: wrapped.parallelism,
    };
    let admin = match (passphrase, account.admin_key()?) {
        (Some(text), _) => {
            let passphrase = Passphrase::parse(text).map_err(|_| SyncError::WrongCredentials)?;
            let derived = passphrase.keys_for_login(&client.prelogin(&account.username)?)?;
            let admin = AdminKey::from_seed(&derived.admin_seed);
            if info.admin_key.as_deref() != Some(admin.public_base64().as_str()) {
                // Older accounts have no key yet; taking over (as the administrator device)
                // stores it and proves the passphrase.
                client.take_over_admin(&derived.auth_key_base64(), Some(&admin.public_base64()))?;
            }
            admin
        }
        (None, Some(admin))
            if info.admin_key.as_deref() == Some(admin.public_base64().as_str()) =>
        {
            admin
        }
        _ => return Err(SyncError::WrongCredentials),
    };
    // No file may exist only on the server.
    engine::download_all_blobs(store)?;
    let keyring = account.keyring()?;
    let me = account.device_key()?.public_base64();
    let devices: Vec<GroupDevice> = info
        .devices
        .iter()
        .filter(|d| !d.public_key.is_empty())
        .map(|d| GroupDevice {
            peer_key: d.public_key.clone(),
            name: if d.public_key == me {
                device_name.to_owned()
            } else {
                d.name.clone()
            },
        })
        .collect();
    let mut state = match account.group()? {
        Some(state) => state,
        None => GroupState::create(&account.account_id, &admin, kdf.clone(), &me, device_name),
    };
    state.restart(&admin, |epoch| {
        epoch.key_version = keyring.current_version();
        epoch.admin_key = admin.public_base64();
        epoch.admin_device = me.clone();
        epoch.kdf = kdf;
        epoch.devices = devices;
        epoch.removed.clear();
        epoch.key_boxes.clear();
        epoch.server = None;
    });
    state.additions.clear();
    let sealed = envelope::seal_snapshot(
        &keyring,
        &SnapshotInput {
            record_type: GROUP_TYPE,
            id: &state.group_id,
            base_revision: 0,
            deleted: false,
            expires_at: None,
            record_json: &serde_json::to_string(&state).expect("serializable"),
        },
    )?;
    client.leave(&LeaveRequest { group: sealed })?;
    become_local(store, &mut account, &state)?;
    Ok(())
}

fn become_local(
    store: &mut dyn SyncStorage,
    account: &mut opennotes_sync::storage::SyncAccount,
    state: &GroupState,
) -> Result<()> {
    account.server_url.clear();
    account.username.clear();
    account.token.clear();
    account.account_id = state.group_id.clone();
    account.last_seq = 0;
    account.set_group(Some(state))?;
    store.reset_sync_state()?;
    store.save_account(account)?;
    Ok(())
}

/// Another device of this group left the server (`410 group_left`): checks the group state it
/// left behind against the administrator key and continues as a local group. Returns `false`
/// if the state could not be used (the device then keeps its notes and stops syncing).
pub fn left(store: &mut dyn SyncStorage, group: Option<&Envelope>) -> Result<bool> {
    let Some(mut account) = store.account()? else {
        return Ok(false);
    };
    let Some(envelope) = group else {
        return Ok(false);
    };
    let keyring = account.keyring()?;
    let Ok(json) = envelope::open_envelope(&keyring, envelope) else {
        return Ok(false);
    };
    let Ok(state) = serde_json::from_str::<GroupState>(&json) else {
        return Ok(false);
    };
    let Some(trusted) = account.server_admin_key()? else {
        return Ok(false);
    };
    if account.group()?.is_some() {
        return Ok(matches!(
            group::receive(store, &state)?,
            group::GroupUpdate::LeftServer | group::GroupUpdate::Changed { .. }
        ));
    }
    if state.epoch.server.is_some() || !state.epoch.verify(&state.group_id, &trusted) {
        return Ok(false);
    }
    let me = account.device_key()?.public_base64();
    if !state.is_member(&me) {
        account::forget(store)?;
        return Ok(false);
    }
    if state.epoch.admin_device != me {
        account.set_admin_key(None)?;
    }
    become_local(store, &mut account, &state)?;
    Ok(true)
}
