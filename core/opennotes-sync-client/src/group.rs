//! Local groups (spec/SYNC.md, "Local groups", "Managing a local group", decision 0021): a
//! group of devices that sync over the LAN without a server. The group state lives in the
//! account's encrypted secrets; [`receive`] merges another device's state and acts on what
//! changed (a new key, this device removed, a server connected or left).

use opennotes_sync::group::{
    AdminKey, GroupDevice, GroupKdf, GroupState, SERVER_TOKEN_LABEL, ServerToken,
};
use opennotes_sync::keys::{self, DeviceKey, KdfParams, Keyring, Passphrase};
use opennotes_sync::storage::{SyncAccount, SyncStorage};

use crate::{Result, SyncError, account};

/// What [`receive`] did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroupUpdate {
    Unchanged,
    /// The state changed (pass it on to the other peers). `new_key`: the account key changed
    /// (restart discovery: the tag and the PSK follow the key).
    Changed {
        new_key: bool,
    },
    /// This device was removed from the group: its sync data is gone, the notes stay.
    Removed,
    /// The group connected a server: this device syncs with it from now on.
    JoinedServer,
    /// The group stopped using its server: this device is in a local group now.
    LeftServer,
}

fn new_id() -> String {
    opennotes_core::new_id()
}

fn own_key(account: &SyncAccount) -> Result<String> {
    Ok(account.device_key()?.public_base64())
}

/// Creates a local group with this device as the only member and administrator. Show the
/// returned passphrase once (it is needed to take over the administrator role).
pub fn create(
    store: &mut dyn SyncStorage,
    device_name: &str,
    params: &KdfParams,
) -> Result<Passphrase> {
    let passphrase = Passphrase::generate();
    let kdf = GroupKdf::new(params);
    let admin = AdminKey::derive(&passphrase, &kdf)?;
    let device = DeviceKey::generate();
    let group_id = new_id();
    let state = GroupState::create(&group_id, &admin, kdf, &device.public_base64(), device_name);
    let mut account = local_account(&group_id, &Keyring::generate(), &device);
    account.set_group(Some(&state))?;
    account.set_admin_key(Some(&admin))?;
    account::start_syncing(store, &account)?;
    Ok(passphrase)
}

/// A local group's account record: no server, no token.
pub(crate) fn local_account(group_id: &str, keyring: &Keyring, device: &DeviceKey) -> SyncAccount {
    SyncAccount {
        server_url: String::new(),
        username: String::new(),
        account_id: group_id.to_owned(),
        device_id: new_id(),
        token: String::new(),
        secrets: SyncAccount::encode_secrets(keyring, device),
        last_seq: 0,
    }
}

/// Joins a local group with what pairing handed over.
pub fn join(
    store: &mut dyn SyncStorage,
    group: &GroupState,
    keyring: &Keyring,
    device: &DeviceKey,
) -> Result<()> {
    let mut account = local_account(&group.group_id, keyring, device);
    account.set_group(Some(group))?;
    account::start_syncing(store, &account)
}

/// The group state, if the device is in a local group (or a server group that has one).
pub fn state(store: &dyn SyncStorage) -> Result<Option<GroupState>> {
    match store.account()? {
        Some(account) => Ok(account.group()?),
        None => Ok(None),
    }
}

/// The group's devices.
pub fn devices(store: &dyn SyncStorage) -> Result<Vec<GroupDevice>> {
    Ok(state(store)?.map(|s| s.devices()).unwrap_or_default())
}

/// Whether this device holds the administrator key.
pub fn is_admin(store: &dyn SyncStorage) -> Result<bool> {
    Ok(store
        .account()?
        .map(|a| a.admin_key().map(|k| k.is_some()))
        .transpose()?
        .unwrap_or(false))
}

/// Adds a paired device (any member can).
pub fn add_member(store: &mut dyn SyncStorage, peer_key: &str, name: &str) -> Result<GroupState> {
    let mut account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let mut state = account.group()?.ok_or(SyncError::NotConfigured)?;
    state.add(peer_key, name, &own_key(&account)?);
    account.set_group(Some(&state))?;
    store.save_account(&account)?;
    Ok(state)
}

/// Merges another device's group state and acts on it.
pub fn receive(store: &mut dyn SyncStorage, other: &GroupState) -> Result<GroupUpdate> {
    let Some(mut account) = store.account()? else {
        return Ok(GroupUpdate::Unchanged);
    };
    let Some(mut state) = account.group()? else {
        return Ok(GroupUpdate::Unchanged);
    };
    let trusted = account.server_admin_key()?;
    let merged = match state.merge(other, trusted.as_deref()) {
        Ok(merged) => merged,
        // Another group's state: not ours to take.
        Err(_) => return Ok(GroupUpdate::Unchanged),
    };
    if !merged.changed {
        return Ok(GroupUpdate::Unchanged);
    }
    let me = own_key(&account)?;
    let device = account.device_key()?;
    let mut update = GroupUpdate::Changed { new_key: false };
    if merged.new_epoch {
        if state.is_removed(&me) {
            account::forget(store)?;
            return Ok(GroupUpdate::Removed);
        }
        let keyring = account.keyring()?;
        if state.epoch.key_version > keyring.current_version() {
            let Some(key_box) = state.epoch.key_boxes.get(&me) else {
                // A new key without a box for this device: it is not in the group any more.
                account::forget(store)?;
                return Ok(GroupUpdate::Removed);
            };
            let new = keys::open_key_box(key_box, &device)?;
            account.set_keyring(&new.merged(&keyring))?;
            update = GroupUpdate::Changed { new_key: true };
        }
        if state.epoch.admin_device != me {
            account.set_admin_key(None)?;
        }
        match (&state.epoch.server, account.is_local()) {
            (Some(server), true) => {
                // The administrator connected a server: this device's token is sealed to it.
                if let Some(sealed) = server.devices.get(&me) {
                    let bytes = keys::open_sealed(sealed, &device, SERVER_TOKEN_LABEL)?;
                    let token: ServerToken =
                        serde_json::from_slice(&bytes).map_err(|e| SyncError::Core(e.into()))?;
                    account.server_url = server.url.clone();
                    account.username = server.username.clone();
                    account.account_id = server.account_id.clone();
                    account.device_id = token.device_id;
                    account.token = token.token;
                    account.last_seq = 0;
                    account.set_server_admin_key(Some(&state.epoch.admin_key))?;
                    update = GroupUpdate::JoinedServer;
                }
            }
            (None, false) => {
                // The server was left (a leave epoch, checked against the server's key).
                account.server_url.clear();
                account.username.clear();
                account.token.clear();
                account.account_id = state.group_id.clone();
                account.last_seq = 0;
                store.reset_sync_state()?;
                update = GroupUpdate::LeftServer;
            }
            _ => {}
        }
    }
    account.set_group(Some(&state))?;
    store.save_account(&account)?;
    Ok(update)
}

/// New passphrase, new account key and a new epoch without `remove` (administrator only).
/// Returns the new passphrase (show it once).
pub fn regenerate(
    store: &mut dyn SyncStorage,
    remove: &[String],
    params: &KdfParams,
) -> Result<Passphrase> {
    let mut account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let admin = account
        .admin_key()?
        .ok_or_else(|| SyncError::AdminDevice(String::new()))?;
    let mut state = account.group()?.ok_or(SyncError::NotConfigured)?;
    let me = own_key(&account)?;
    if remove.iter().any(|k| *k == me) {
        return Err(SyncError::AdminDevice(
            "the administrator device can’t be removed".into(),
        ));
    }
    let passphrase = Passphrase::generate();
    let kdf = GroupKdf::new(params);
    let next_admin = AdminKey::derive(&passphrase, &kdf)?;
    let keyring = account.keyring()?.with_new_key();
    let current = keyring.only_current();
    let mut boxes = Ok(());
    state.next_epoch(&admin, |epoch| {
        epoch.key_version = keyring.current_version();
        epoch.admin_key = next_admin.public_base64();
        epoch.admin_device = me.clone();
        epoch.kdf = kdf;
        for key in remove {
            if !epoch.removed.contains(key) {
                epoch.removed.push(key.clone());
            }
        }
        epoch.devices.retain(|d| !remove.contains(&d.peer_key));
        for device in &epoch.devices {
            match keys::seal_key_box(&current, &device.peer_key) {
                Ok(key_box) => {
                    epoch.key_boxes.insert(device.peer_key.clone(), key_box);
                }
                Err(e) => boxes = Err(e),
            }
        }
    });
    boxes?;
    account.set_keyring(&keyring)?;
    account.set_admin_key(Some(&next_admin))?;
    account.set_group(Some(&state))?;
    store.save_account(&account)?;
    Ok(passphrase)
}

/// Removes a device (administrator only): a new key and passphrase without it. Returns the
/// new passphrase.
pub fn remove_device(
    store: &mut dyn SyncStorage,
    peer_key: &str,
    params: &KdfParams,
) -> Result<Passphrase> {
    regenerate(store, &[peer_key.to_owned()], params)
}

/// Makes this device the administrator with the passphrase.
pub fn take_over(store: &mut dyn SyncStorage, passphrase: &str) -> Result<()> {
    let passphrase = Passphrase::parse(passphrase).map_err(|_| SyncError::WrongCredentials)?;
    let mut account = store.account()?.ok_or(SyncError::NotConfigured)?;
    let mut state = account.group()?.ok_or(SyncError::NotConfigured)?;
    let admin = AdminKey::derive(&passphrase, &state.epoch.kdf)?;
    if admin.public_base64() != state.epoch.admin_key {
        return Err(SyncError::WrongCredentials);
    }
    let me = own_key(&account)?;
    if state.epoch.admin_device != me {
        state.next_epoch(&admin, |epoch| epoch.admin_device = me.clone());
    }
    account.set_admin_key(Some(&admin))?;
    account.set_group(Some(&state))?;
    store.save_account(&account)?;
    Ok(())
}

/// How long a device the server refused waits for a peer of its group (spec/SYNC.md, "Removed
/// or left?").
pub const ORPHAN_DAYS: i64 = 30;

/// The server refused this device (`401`). With a group state it keeps the keyring and waits
/// as a local group for a peer to accept it; returns `false` if it has none (forget it then).
pub fn orphan(store: &mut dyn SyncStorage, now_ms: i64) -> Result<bool> {
    let Some(mut account) = store.account()? else {
        return Ok(false);
    };
    let Some(state) = account.group()? else {
        return Ok(false);
    };
    account.server_url.clear();
    account.username.clear();
    account.token.clear();
    account.account_id = state.group_id.clone();
    account.last_seq = 0;
    account.set_orphaned_at(Some(now_ms))?;
    store.reset_sync_state()?;
    store.save_account(&account)?;
    Ok(true)
}

/// A peer of the group accepted this device: it is a member again.
pub fn accepted(store: &mut dyn SyncStorage) -> Result<()> {
    if let Some(mut account) = store.account()?
        && account.orphaned_at()?.is_some()
    {
        account.set_orphaned_at(None)?;
        store.save_account(&account)?;
    }
    Ok(())
}

/// Forgets the group if no peer accepted this device within [`ORPHAN_DAYS`] after the server
/// refused it. Returns whether it did (the notes stay).
pub fn expire_orphaned(store: &mut dyn SyncStorage, now_ms: i64) -> Result<bool> {
    let Some(account) = store.account()? else {
        return Ok(false);
    };
    match account.orphaned_at()? {
        Some(at) if now_ms - at > ORPHAN_DAYS * 24 * 60 * 60 * 1000 => {
            account::forget(store)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Leaves the group on this device (the notes stay). The administrator device can't leave
/// while other devices are in the group.
pub fn leave(store: &mut dyn SyncStorage) -> Result<()> {
    if let Some(account) = store.account()?
        && let Some(state) = account.group()?
        && account.admin_key()?.is_some()
        && state.devices().len() > 1
    {
        return Err(SyncError::AdminDevice(
            "the administrator device can leave only as the last device – give the passphrase to another device first".into(),
        ));
    }
    account::forget(store)
}
