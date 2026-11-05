//! The state of a local group (spec/SYNC.md, "Local groups"; spec/CRYPTO.md, "Administrator
//! signing key", "Epoch signature"; decision 0021): the signed **epoch** – key version,
//! administrator key, devices, key boxes, an optional server – and the **additions** paired since.
//! Devices exchange it in `hello` and merge it: the newer epoch wins if its signature chain
//! checks out, additions are joined.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use zeroize::Zeroizing;

use crate::keys::{self, KdfParams, KeyBox, Passphrase, decode_base64};
use crate::{Error, Result};

const ADMIN_KEY_INFO: &[u8] = b"open-notes/lan/admin-key/v1";
const EPOCH_PREFIX: &str = "open-notes/lan/epoch/v1\n";
/// Label of the server tokens sealed to each device (spec/CRYPTO.md, "Sealed server tokens").
pub const SERVER_TOKEN_LABEL: &[u8] = b"open-notes/server-token/v1";
/// Epochs kept for devices that missed some (each signs the next).
const KEEP_PREVIOUS: usize = 16;

/// Canonical JSON (spec/CRYPTO.md): keys sorted by code point, no whitespace, serde_json's
/// number and string encoding.
pub fn canonical_json(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Object(map) => {
                let mut keys: Vec<&String> = map.keys().collect();
                keys.sort();
                let mut out = Map::new();
                for key in keys {
                    out.insert(key.clone(), sorted(&map[key]));
                }
                Value::Object(out)
            }
            Value::Array(items) => Value::Array(items.iter().map(sorted).collect()),
            other => other.clone(),
        }
    }
    sorted(value).to_string()
}

/// Salt and Argon2id parameters of the passphrase (public).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupKdf {
    pub salt: String,
    #[serde(rename = "memoryKiB")]
    pub memory_kib: u32,
    pub passes: u32,
    pub parallelism: u32,
}

impl GroupKdf {
    pub fn new(params: &KdfParams) -> GroupKdf {
        GroupKdf {
            salt: BASE64.encode(opennotes_core::crypto::random_bytes(16)),
            memory_kib: params.memory_kib,
            passes: params.passes,
            parallelism: params.parallelism,
        }
    }

    pub fn params(&self) -> KdfParams {
        KdfParams {
            memory_kib: self.memory_kib,
            passes: self.passes,
            parallelism: self.parallelism,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupDevice {
    pub peer_key: String,
    pub name: String,
}

/// The server a group uses (spec/SYNC.md, "Connecting a server").
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerLink {
    pub url: String,
    pub username: String,
    pub account_id: String,
    /// `{ deviceId, token }` sealed to each device's key.
    #[serde(default)]
    pub devices: BTreeMap<String, KeyBox>,
}

/// What a sealed server token holds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerToken {
    pub device_id: String,
    pub token: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Epoch {
    pub serial: u64,
    pub key_version: u32,
    /// Ed25519 public key of the administrator, Base64.
    pub admin_key: String,
    /// The device that holds the administrator key (public key, Base64).
    pub admin_device: String,
    pub kdf: GroupKdf,
    pub devices: Vec<GroupDevice>,
    /// Devices removed from the group (they get `error: "removed"`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub removed: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub key_boxes: BTreeMap<String, KeyBox>,
    #[serde(default)]
    pub server: Option<ServerLink>,
    #[serde(default)]
    pub signature: String,
    /// Fields of newer versions: kept and signed.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

impl Epoch {
    /// The bytes the signature covers.
    pub fn signed_bytes(&self, group_id: &str) -> Vec<u8> {
        let mut value = serde_json::to_value(self).expect("serializable");
        if let Value::Object(map) = &mut value {
            map.remove("signature");
        }
        format!("{EPOCH_PREFIX}{group_id}\n{}", canonical_json(&value)).into_bytes()
    }

    /// Whether `signer` (an Ed25519 public key, Base64) signed this epoch.
    pub fn verify(&self, group_id: &str, signer: &str) -> bool {
        let Ok(key) = decode_base64(signer, "adminKey").and_then(|k| {
            k.try_into()
                .map_err(|_| Error::InvalidData("adminKey".into()))
        }) else {
            return false;
        };
        let Ok(key) = VerifyingKey::from_bytes(&key) else {
            return false;
        };
        let Ok(signature) = decode_base64(&self.signature, "signature") else {
            return false;
        };
        let Ok(signature) = Signature::from_slice(&signature) else {
            return false;
        };
        key.verify(&self.signed_bytes(group_id), &signature).is_ok()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Addition {
    pub peer_key: String,
    pub name: String,
    pub key_version: u32,
    pub added_by: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupState {
    pub group_id: String,
    pub epoch: Epoch,
    #[serde(default)]
    pub additions: Vec<Addition>,
    /// Earlier epochs (oldest first), so a device that missed some can check the chain.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub previous: Vec<Epoch>,
}

/// The administrator's Ed25519 key, derived from the recovery passphrase.
pub struct AdminKey {
    signing: SigningKey,
}

impl AdminKey {
    /// `adminSeed = HKDF-SHA256(master, info = "open-notes/lan/admin-key/v1")`, `master` being
    /// the passphrase's Argon2id output.
    pub fn from_master(master: &[u8; 32]) -> AdminKey {
        let mut seed = Zeroizing::new([0u8; 32]);
        hkdf::Hkdf::<sha2::Sha256>::new(None, master)
            .expand(ADMIN_KEY_INFO, seed.as_mut())
            .expect("32 bytes is a valid HKDF length");
        AdminKey::from_seed(&seed)
    }

    pub fn derive(passphrase: &Passphrase, kdf: &GroupKdf) -> Result<AdminKey> {
        let salt = decode_base64(&kdf.salt, "salt")?;
        let master = keys::master_key(passphrase.entropy(), &salt, &kdf.params())?;
        Ok(AdminKey::from_master(&master))
    }

    pub fn from_seed(seed: &[u8; 32]) -> AdminKey {
        AdminKey {
            signing: SigningKey::from_bytes(seed),
        }
    }

    pub fn seed(&self) -> Zeroizing<[u8; 32]> {
        Zeroizing::new(self.signing.to_bytes())
    }

    pub fn public_base64(&self) -> String {
        BASE64.encode(self.signing.verifying_key().to_bytes())
    }

    pub fn sign(&self, epoch: &mut Epoch, group_id: &str) {
        let signature = self.signing.sign(&epoch.signed_bytes(group_id));
        epoch.signature = BASE64.encode(signature.to_bytes());
    }
}

/// What merging another device's state changed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Merged {
    /// Something changed: store it and pass it on.
    pub changed: bool,
    /// A newer epoch was taken over (check the key boxes, the device list, the server).
    pub new_epoch: bool,
}

impl GroupState {
    /// Epoch 1 of a new group: this device alone, administrator.
    pub fn create(
        group_id: &str,
        admin: &AdminKey,
        kdf: GroupKdf,
        device_key: &str,
        device_name: &str,
    ) -> GroupState {
        let mut epoch = Epoch {
            serial: 1,
            key_version: 1,
            admin_key: admin.public_base64(),
            admin_device: device_key.to_owned(),
            kdf,
            devices: vec![GroupDevice {
                peer_key: device_key.to_owned(),
                name: device_name.to_owned(),
            }],
            removed: Vec::new(),
            key_boxes: BTreeMap::new(),
            server: None,
            signature: String::new(),
            extra: Map::new(),
        };
        admin.sign(&mut epoch, group_id);
        GroupState {
            group_id: group_id.to_owned(),
            epoch,
            additions: Vec::new(),
            previous: Vec::new(),
        }
    }

    /// The group's devices: the epoch's plus the additions for its key version.
    pub fn devices(&self) -> Vec<GroupDevice> {
        let mut out = self.epoch.devices.clone();
        for addition in &self.additions {
            if addition.key_version >= self.epoch.key_version
                && !out.iter().any(|d| d.peer_key == addition.peer_key)
                && !self.epoch.removed.contains(&addition.peer_key)
            {
                out.push(GroupDevice {
                    peer_key: addition.peer_key.clone(),
                    name: addition.name.clone(),
                });
            }
        }
        out
    }

    pub fn is_member(&self, peer_key: &str) -> bool {
        self.devices().iter().any(|d| d.peer_key == peer_key)
    }

    pub fn is_removed(&self, peer_key: &str) -> bool {
        self.epoch.removed.iter().any(|k| k == peer_key)
    }

    /// Adds a paired device (any member can).
    pub fn add(&mut self, peer_key: &str, name: &str, added_by: &str) {
        if self.is_member(peer_key) {
            return;
        }
        self.additions.retain(|a| a.peer_key != peer_key);
        self.additions.push(Addition {
            peer_key: peer_key.to_owned(),
            name: name.to_owned(),
            key_version: self.epoch.key_version,
            added_by: added_by.to_owned(),
        });
    }

    /// The next epoch, signed by `signer` (the current administrator key): `change` edits it,
    /// `serial` grows, the current one moves to `previous`, additions it covers are dropped.
    pub fn next_epoch(&mut self, signer: &AdminKey, change: impl FnOnce(&mut Epoch)) {
        let mut epoch = self.epoch.clone();
        epoch.serial += 1;
        epoch.devices = self.devices();
        epoch.key_boxes.clear();
        change(&mut epoch);
        epoch
            .devices
            .retain(|d| !epoch.removed.contains(&d.peer_key));
        signer.sign(&mut epoch, &self.group_id);
        let old = std::mem::replace(&mut self.epoch, epoch);
        self.previous.push(old);
        if self.previous.len() > KEEP_PREVIOUS {
            self.previous.remove(0);
        }
        let version = self.epoch.key_version;
        let devices = self.epoch.devices.clone();
        self.additions.retain(|a| {
            a.key_version >= version && !devices.iter().any(|d| d.peer_key == a.peer_key)
        });
    }

    /// A first epoch of a new chain (leaving a server, spec/SYNC.md "Leaving the server"),
    /// signed by the account's administrator key.
    pub fn restart(&mut self, signer: &AdminKey, change: impl FnOnce(&mut Epoch)) {
        self.next_epoch(signer, change);
        self.previous.clear();
    }

    /// Merges another device's state (spec/SYNC.md, "Merging two states"). A newer epoch is
    /// taken over only if each step from ours is signed by the previous administrator key (or,
    /// with `trusted_admin`, by that key: a leave epoch checked against the server's).
    pub fn merge(&mut self, other: &GroupState, trusted_admin: Option<&str>) -> Result<Merged> {
        if other.group_id != self.group_id {
            return Err(Error::InvalidData("another group".into()));
        }
        let mut merged = Merged::default();
        if other.epoch.serial > self.epoch.serial
            || (other.epoch.serial == self.epoch.serial
                && other.epoch.signature != self.epoch.signature
                && decode_base64(&other.epoch.signature, "signature").ok()
                    < decode_base64(&self.epoch.signature, "signature").ok())
        {
            if self.chain_reaches(other, trusted_admin) {
                let mut previous = self.previous.clone();
                if other.epoch.serial > self.epoch.serial {
                    previous.push(self.epoch.clone());
                }
                for epoch in &other.previous {
                    if epoch.serial < other.epoch.serial
                        && !previous.iter().any(|p| p.serial == epoch.serial)
                    {
                        previous.push(epoch.clone());
                    }
                }
                previous.retain(|p| p.serial < other.epoch.serial);
                previous.sort_by_key(|p| p.serial);
                while previous.len() > KEEP_PREVIOUS {
                    previous.remove(0);
                }
                self.epoch = other.epoch.clone();
                self.previous = previous;
                merged.changed = true;
                merged.new_epoch = true;
            }
        }
        for addition in &other.additions {
            if !self
                .additions
                .iter()
                .any(|a| a.peer_key == addition.peer_key)
                && !self
                    .epoch
                    .devices
                    .iter()
                    .any(|d| d.peer_key == addition.peer_key)
            {
                self.additions.push(addition.clone());
                merged.changed = true;
            }
        }
        let version = self.epoch.key_version;
        let before = self.additions.len();
        let devices = self.epoch.devices.clone();
        let removed = self.epoch.removed.clone();
        self.additions.retain(|a| {
            a.key_version >= version
                && !devices.iter().any(|d| d.peer_key == a.peer_key)
                && !removed.contains(&a.peer_key)
        });
        merged.changed |= self.additions.len() != before && !merged.new_epoch;
        Ok(merged)
    }

    /// Whether `other.epoch` follows from ours through correctly signed epochs.
    fn chain_reaches(&self, other: &GroupState, trusted_admin: Option<&str>) -> bool {
        if trusted_admin.is_some_and(|key| other.epoch.verify(&self.group_id, key)) {
            return true;
        }
        if other.epoch.serial == self.epoch.serial {
            // A competing epoch: signed by the administrator before ours.
            return self
                .previous
                .last()
                .is_some_and(|p| other.epoch.verify(&self.group_id, &p.admin_key));
        }
        let mut signer = self.epoch.admin_key.clone();
        let mut serial = self.epoch.serial;
        let steps = other
            .previous
            .iter()
            .filter(|e| e.serial > self.epoch.serial)
            .chain(std::iter::once(&other.epoch));
        for epoch in steps {
            if epoch.serial != serial + 1 || !epoch.verify(&self.group_id, &signer) {
                return false;
            }
            signer = epoch.admin_key.clone();
            serial = epoch.serial;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::DeviceKey;

    fn admin() -> AdminKey {
        AdminKey::from_seed(&[7u8; 32])
    }

    fn group() -> (GroupState, AdminKey, String) {
        let admin = admin();
        let me = DeviceKey::generate().public_base64();
        let kdf = GroupKdf::new(&KdfParams::DEFAULT);
        (
            GroupState::create("g", &admin, kdf, &me, "laptop"),
            admin,
            me,
        )
    }

    #[test]
    fn canonical() {
        let v: Value =
            serde_json::from_str(r#"{"b":1,"a":{"d":[1,{"z":2,"y":"é"}],"c":true}}"#).unwrap();
        assert_eq!(
            canonical_json(&v),
            r#"{"a":{"c":true,"d":[1,{"y":"é","z":2}]},"b":1}"#
        );
    }

    #[test]
    fn epochs_verify_and_chain() {
        let (mut state, admin, me) = group();
        assert!(state.epoch.verify("g", &admin.public_base64()));
        assert!(!state.epoch.verify("other", &admin.public_base64()));
        let phone = DeviceKey::generate().public_base64();
        state.add(&phone, "phone", &me);
        assert!(state.is_member(&phone));

        // The phone's copy is older; two new epochs later (one with a new administrator key) it
        // catches up through the chain.
        let mut phone_copy = state.clone();
        let next_admin = AdminKey::from_seed(&[9u8; 32]);
        state.next_epoch(&admin, |e| {
            e.key_version = 2;
            e.admin_key = next_admin.public_base64();
        });
        let tablet = DeviceKey::generate().public_base64();
        state.add(&tablet, "tablet", &me);
        state.next_epoch(&next_admin, |e| e.removed.push(tablet.clone()));
        let merged = phone_copy.merge(&state, None).unwrap();
        assert!(merged.new_epoch);
        assert_eq!(phone_copy.epoch.serial, 3);
        assert!(phone_copy.is_member(&phone));
        assert!(phone_copy.is_removed(&tablet));
        assert!(!phone_copy.is_member(&tablet));

        // A forged epoch (not signed by the administrator) is ignored.
        let mut forged = state.clone();
        let mallory = AdminKey::from_seed(&[1u8; 32]);
        forged.next_epoch(&mallory, |e| e.devices.clear());
        let mut copy = state.clone();
        assert!(!copy.merge(&forged, None).unwrap().new_epoch);
        assert_eq!(copy.epoch.serial, 3);
    }

    #[test]
    fn concurrent_epochs_pick_one_everywhere() {
        let (state, admin, _) = group();
        let (mut a, mut b) = (state.clone(), state.clone());
        a.next_epoch(&admin, |e| e.key_version = 2);
        b.next_epoch(&admin, |e| e.key_version = 2);
        let (a0, b0) = (a.clone(), b.clone());
        a.merge(&b0, None).unwrap();
        b.merge(&a0, None).unwrap();
        assert_eq!(a.epoch.signature, b.epoch.signature);
    }

    #[test]
    fn unknown_fields_are_signed_and_kept() {
        let (state, admin, _) = group();
        let mut value = serde_json::to_value(&state.epoch).unwrap();
        value["future"] = Value::from(1);
        let mut epoch: Epoch = serde_json::from_value(value).unwrap();
        admin.sign(&mut epoch, "g");
        let round: Epoch = serde_json::from_str(&serde_json::to_string(&epoch).unwrap()).unwrap();
        assert!(round.verify("g", &admin.public_base64()));
        assert_eq!(round.extra["future"], 1);
    }
}
