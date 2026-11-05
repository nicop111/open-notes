//! Runs spec/test-vectors/sync. Accounts and envelopes come from the independent Python
//! generator; `UPDATE_VECTORS=1 cargo test -p opennotes-sync --test vectors` rewrites only the
//! expected values of merge.json (review the diff – a changed expectation is a protocol change).

use opennotes_core::NoteDocument;
use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::keys::{self, DeviceKey, KeyBox, Keyring, Passphrase, WrappedKeyring};
use opennotes_sync::merge;
use opennotes_sync::pairing::{self, PairingInvite, PairingRequest, PairingResponse, SessionKey};
use opennotes_sync::protocol::Envelope;
use opennotes_sync::protocol::PreloginResponse;
use serde_json::Value;
use std::path::PathBuf;

fn path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../spec/test-vectors/sync")
        .join(name)
}

fn load(name: &str) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path(name)).unwrap()).unwrap()
}

fn hex(v: &Value) -> Vec<u8> {
    hex::decode(v.as_str().unwrap()).unwrap()
}

fn array32(v: &Value) -> [u8; 32] {
    hex(v).try_into().unwrap()
}

#[test]
fn accounts() {
    let vector = load("accounts.json");
    for case in vector["passphrases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let entropy: [u8; 16] = hex(&case["entropy"]).try_into().unwrap();
        let passphrase = Passphrase::from_entropy(entropy);
        let words: Vec<&str> = case["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|w| w.as_str().unwrap())
            .collect();
        assert_eq!(passphrase.words(), words, "{name}: words");
        let typed = Passphrase::parse(case["typed"].as_str().unwrap()).unwrap();
        assert_eq!(typed.entropy(), &entropy, "{name}: typed");
        let kdf: PreloginResponse = serde_json::from_value(case["kdf"].clone()).unwrap();
        let params = keys::KdfParams {
            memory_kib: kdf.memory_kib,
            passes: kdf.passes,
            parallelism: kdf.parallelism,
        };
        let salt = keys::decode_base64(&kdf.salt, "salt").unwrap();
        let master = keys::master_key(&entropy, &salt, &params).unwrap();
        assert_eq!(master.to_vec(), hex(&case["masterKey"]), "{name}: master");
        let derived = passphrase.keys_for_login(&kdf).unwrap();
        assert_eq!(
            derived.wrapping_key.to_vec(),
            hex(&case["wrappingKey"]),
            "{name}"
        );
        assert_eq!(derived.auth_key.to_vec(), hex(&case["authKey"]), "{name}");
    }
    for invalid in vector["invalidPassphrases"].as_array().unwrap() {
        assert!(
            Passphrase::parse(invalid.as_str().unwrap()).is_err(),
            "{invalid}"
        );
    }

    let ring = &vector["keyring"];
    let keyring: Keyring = serde_json::from_value(ring["keyring"].clone()).unwrap();
    assert_eq!(*keyring.to_json(), ring["keyringJson"].as_str().unwrap());
    let passphrase = Passphrase::from_entropy(hex(&ring["entropy"]).try_into().unwrap());
    let wrapped: WrappedKeyring = serde_json::from_value(ring["wrappedKeyring"].clone()).unwrap();
    let derived = passphrase.keys_for_login(&wrapped.prelogin()).unwrap();
    assert_eq!(
        keys::unwrap_keyring(&wrapped, &derived).unwrap(),
        keyring.only_current()
    );
    let rewrapped = keys::wrap_keyring_with(
        &keyring,
        &passphrase,
        &wrapped.params(),
        &keys::decode_base64(&wrapped.salt, "salt").unwrap(),
        &hex(&ring["nonce"]),
    )
    .unwrap();
    assert_eq!(rewrapped, wrapped);
    assert_eq!(
        serde_json::to_value(&rewrapped).unwrap(),
        ring["wrappedKeyring"]
    );

    let boxed = &vector["keyBox"];
    let device = DeviceKey::from_bytes(array32(&boxed["devicePrivateKey"]));
    assert_eq!(
        device.public_base64(),
        boxed["devicePublicKey"].as_str().unwrap()
    );
    let key_box: KeyBox = serde_json::from_value(boxed["keyBox"].clone()).unwrap();
    assert_eq!(keys::open_key_box(&key_box, &device).unwrap(), keyring);
    let sealed = keys::seal_key_box_with(
        &keyring,
        &device.public_base64(),
        &DeviceKey::from_bytes(array32(&boxed["ephemeralPrivateKey"])),
        Some(&hex(&boxed["nonce"])),
    )
    .unwrap();
    assert_eq!(sealed, key_box);

    let p = &vector["pairing"];
    for case in p["codes"].as_array().unwrap() {
        assert_eq!(
            pairing::normalize_code(case[0].as_str().unwrap()).as_deref(),
            case[1].as_str(),
            "{case}"
        );
    }
    let session =
        SessionKey::from_spake_key(&hex(&p["spakeKey"]), p["pairingId"].as_str().unwrap());
    assert_eq!(session.bytes().to_vec(), hex(&p["sessionKey"]));
    let request: PairingRequest = serde_json::from_value(p["request"].clone()).unwrap();
    let sealed_request = p["sealedRequest"].as_str().unwrap();
    assert_eq!(session.open_request(sealed_request).unwrap(), request);
    assert_eq!(
        session
            .seal_request_with_nonce(&request, &hex(&p["requestNonce"]))
            .unwrap(),
        sealed_request
    );
    let response: PairingResponse = serde_json::from_value(p["response"].clone()).unwrap();
    let sealed_response = p["sealedResponse"].as_str().unwrap();
    assert_eq!(session.open_response(sealed_response).unwrap(), response);
    assert_eq!(
        session
            .seal_response_with_nonce(&response, &hex(&p["responseNonce"]))
            .unwrap(),
        sealed_response
    );
    let qr = &p["qr"];
    let invite = PairingInvite {
        server_url: qr["server"].as_str().unwrap().into(),
        username: qr["username"].as_str().unwrap().into(),
        code: qr["code"].as_str().unwrap().into(),
    };
    assert_eq!(invite.qr_payload(), qr["payload"].as_str().unwrap());
    assert_eq!(
        PairingInvite::parse(qr["payload"].as_str().unwrap()),
        Some(invite)
    );
}

#[test]
fn envelopes() {
    let vector = load("envelopes.json");
    let key = hex(&vector["accountKey"]);
    for case in vector["cases"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let (record_type, id, kind) = (
            case["type"].as_str().unwrap(),
            case["id"].as_str().unwrap(),
            case["kind"].as_str().unwrap(),
        );
        let revision = case["revision"].as_i64().unwrap();
        let key_version = case["keyVersion"].as_u64().unwrap() as u32;
        let keyring = Keyring::single(key_version, key.clone().into());
        assert_eq!(
            envelope::associated_data(record_type, id, kind, revision, key_version),
            hex(&case["associatedData"]),
            "{name}: aad"
        );
        let received = Envelope {
            record_type: record_type.into(),
            id: id.into(),
            kind: kind.into(),
            revision,
            key_version,
            base_revision: None,
            server_seq: Some(1),
            deleted: false,
            expires_at: None,
            ciphertext: case["ciphertext"].as_str().unwrap().into(),
        };
        let json = envelope::open_envelope(&keyring, &received).unwrap();
        let payload = hex(&case["payload"]);
        assert_eq!(
            envelope::read_payload(&payload).unwrap(),
            json,
            "{name}: payload"
        );
        assert_eq!(
            serde_json::from_str::<Value>(&json).unwrap(),
            case["record"]
        );
        let wrong_revision = Envelope {
            revision: revision + 1,
            ..received.clone()
        };
        assert!(
            envelope::open_envelope(&keyring, &wrong_revision).is_err(),
            "{name}"
        );
        let wrong_key_version = Envelope {
            key_version: key_version + 1,
            ..received.clone()
        };
        assert!(envelope::open_envelope_with(&key, &wrong_key_version).is_err());
        // Sealing with the same nonce reproduces the vector (compressors may differ, so only for
        // plain JSON); our own payload uses the same encoding.
        assert_eq!(envelope::payload(&json)[0], payload[0], "{name}: encoding");
        if payload[0] != envelope::ENCODING_JSON {
            continue;
        }
        let sealed = envelope::seal_snapshot_with_nonce(
            &key,
            key_version,
            &hex(&case["nonce"]),
            &SnapshotInput {
                record_type,
                id,
                base_revision: revision - 1,
                deleted: false,
                expires_at: None,
                record_json: &json,
            },
        )
        .unwrap();
        assert_eq!(sealed.ciphertext, received.ciphertext, "{name}: seal");
    }
    for case in vector["blobs"].as_array().unwrap() {
        let id = case["id"].as_str().unwrap();
        let key_version = case["keyVersion"].as_u64().unwrap() as u32;
        assert_eq!(
            envelope::blob_associated_data(id, key_version),
            hex(&case["associatedData"])
        );
        let blob = hex(&case["blob"]);
        assert_eq!(envelope::blob_key_version(&blob), Some(key_version));
        let keyring = Keyring::single(key_version, key.clone().into());
        assert_eq!(
            envelope::open_blob(&keyring, id, &blob).unwrap(),
            hex(&case["bytes"])
        );
    }
}

#[test]
fn merges() {
    let mut vector = load("merge.json");
    let update = std::env::var("UPDATE_VECTORS").is_ok_and(|v| v == "1");
    let doc = |v: &Value| -> NoteDocument { serde_json::from_value(v.clone()).unwrap() };
    for case in vector["documents"].as_array_mut().unwrap() {
        let base = (!case["base"].is_null()).then(|| doc(&case["base"]));
        let merged =
            merge::merge_documents(base.as_ref(), &doc(&case["local"]), &doc(&case["remote"]));
        let actual = serde_json::to_value(merged).unwrap();
        if update {
            case["expected"] = actual;
        } else {
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
    for case in vector["records"].as_array_mut().unwrap() {
        let base = (!case["base"].is_null()).then(|| case["base"].clone());
        let actual = merge::merge_records(
            case["type"].as_str().unwrap(),
            base.as_ref(),
            &case["local"],
            &case["remote"],
        );
        if update {
            case["expected"] = actual;
        } else {
            assert_eq!(actual, case["expected"], "{}", case["name"]);
        }
    }
    if update {
        std::fs::write(
            path("merge.json"),
            serde_json::to_string_pretty(&vector).unwrap() + "\n",
        )
        .unwrap();
    }
}

#[test]
fn lan() {
    use opennotes_sync::lan;
    let vector = load("lan.json");
    for case in vector["psk"].as_array().unwrap() {
        let psk = lan::psk_from_key(&hex(&case["accountKey"]));
        assert_eq!(psk.to_vec(), hex(&case["psk"]), "psk");
    }
    for case in vector["discoveryTags"].as_array().unwrap() {
        let date = lan::utc_date(case["days"].as_i64().unwrap());
        assert_eq!(date, case["date"].as_str().unwrap(), "date");
        assert_eq!(
            lan::discovery_tag(&hex(&case["accountKey"]), &date),
            case["tag"].as_str().unwrap(),
            "tag {date}"
        );
    }
    for case in vector["preambles"].as_array().unwrap() {
        let version = case["keyVersion"].as_u64().unwrap() as u32;
        let preamble = lan::preamble(version);
        assert_eq!(preamble.to_vec(), hex(&case["preamble"]), "preamble");
        assert_eq!(lan::read_preamble(&preamble), Some(version));
    }
    for case in vector["roles"].as_array().unwrap() {
        assert_eq!(
            lan::is_host(&array32(&case["own"]), &array32(&case["other"])),
            case["host"].as_bool().unwrap(),
            "role"
        );
    }
}

#[test]
fn lan_groups() {
    use opennotes_sync::group::{AdminKey, Epoch};
    let vector = load("lan.json");
    for case in vector["adminKeys"].as_array().unwrap() {
        let admin = AdminKey::from_master(&array32(&case["master"]));
        assert_eq!(admin.seed().to_vec(), hex(&case["seed"]), "admin seed");
        assert_eq!(admin.public_base64(), case["publicKey"].as_str().unwrap());
    }
    for case in vector["epochs"].as_array().unwrap() {
        let group_id = case["groupId"].as_str().unwrap();
        let mut epoch: Epoch = serde_json::from_value(case["epoch"].clone()).unwrap();
        assert_eq!(
            String::from_utf8(epoch.signed_bytes(group_id)).unwrap(),
            case["signedBytes"].as_str().unwrap()
        );
        epoch.signature = case["signature"].as_str().unwrap().to_owned();
        assert!(epoch.verify(group_id, case["signerPublicKey"].as_str().unwrap()));
        epoch.serial += 1;
        assert!(!epoch.verify(group_id, case["signerPublicKey"].as_str().unwrap()));
    }
}
