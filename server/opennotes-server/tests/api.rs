//! Protocol tests against a real server on a local port (HTTP via ureq, WebSocket via
//! tungstenite), following spec/SYNC.md.

use std::time::Duration;

use opennotes_server::config::Registration;
use opennotes_server::testing::{self, FAST_KDF, TestServer};
use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::protocol::*;
use opennotes_sync::{keys, pairing};
use serde_json::{Value, json};

struct Client {
    agent: ureq::Agent,
    base: String,
    token: Option<String>,
}

impl Client {
    fn new(server: &TestServer) -> Client {
        Client {
            agent: ureq::Agent::config_builder()
                .http_status_as_error(false)
                .build()
                .into(),
            base: server.url.clone(),
            token: None,
        }
    }

    fn with_token(&self, token: &str) -> Client {
        Client {
            agent: self.agent.clone(),
            base: self.base.clone(),
            token: Some(token.into()),
        }
    }

    fn auth<B>(&self, request: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(t) => request.header("Authorization", &format!("Bearer {t}")),
            None => request,
        }
    }

    fn get(&self, path: &str) -> (u16, Value) {
        let mut r = self
            .auth(self.agent.get(format!("{}{path}", self.base)))
            .call()
            .unwrap();
        (
            r.status().as_u16(),
            r.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    fn post(&self, path: &str, body: Value) -> (u16, Value) {
        let mut r = self
            .auth(self.agent.post(format!("{}{path}", self.base)))
            .send_json(body)
            .unwrap();
        (
            r.status().as_u16(),
            r.body_mut().read_json().unwrap_or(Value::Null),
        )
    }

    fn put_json(&self, path: &str, body: Value) -> u16 {
        self.auth(self.agent.put(format!("{}{path}", self.base)))
            .send_json(body)
            .unwrap()
            .status()
            .as_u16()
    }

    fn put_bytes(&self, path: &str, body: &[u8]) -> u16 {
        self.auth(self.agent.put(format!("{}{path}", self.base)))
            .send(body)
            .unwrap()
            .status()
            .as_u16()
    }

    fn get_bytes(&self, path: &str) -> (u16, Vec<u8>) {
        let mut r = self
            .auth(self.agent.get(format!("{}{path}", self.base)))
            .call()
            .unwrap();
        let status = r.status().as_u16();
        (status, r.body_mut().read_to_vec().unwrap())
    }

    fn delete(&self, path: &str) -> u16 {
        self.auth(self.agent.delete(format!("{}{path}", self.base)))
            .call()
            .unwrap()
            .status()
            .as_u16()
    }
}

struct Credentials {
    keyring: keys::Keyring,
    passphrase: keys::Passphrase,
    wrapped: keys::WrappedKeyring,
    auth_key: String,
    device: keys::DeviceKey,
}

fn credentials() -> Credentials {
    let keyring = keys::Keyring::generate();
    let passphrase = keys::Passphrase::generate();
    let (wrapped, derived) = keys::wrap_keyring(&keyring, &passphrase, &FAST_KDF).unwrap();
    Credentials {
        keyring,
        passphrase,
        wrapped,
        auth_key: derived.auth_key_base64(),
        device: keys::DeviceKey::generate(),
    }
}

fn key_box(keyring: &keys::Keyring, device: &keys::DeviceKey) -> Value {
    serde_json::to_value(keys::seal_key_box(keyring, &device.public_base64()).unwrap()).unwrap()
}

fn register(
    client: &Client,
    username: &str,
    creds: &Credentials,
    invite: Option<&str>,
) -> (u16, Value) {
    client.post(
        "/v1/accounts",
        json!({
            "username": username,
            "authKey": creds.auth_key,
            "keyring": creds.wrapped,
            "keyVersion": 1,
            "inviteCode": invite,
            "deviceName": "laptop",
            "publicKey": creds.device.public_base64(),
            "keyBox": key_box(&creds.keyring, &creds.device),
        }),
    )
}

fn auth_key(client: &Client, username: &str, passphrase: &keys::Passphrase) -> String {
    let (_, prelogin) = client.post("/v1/prelogin", json!({ "username": username }));
    let prelogin: PreloginResponse = serde_json::from_value(prelogin).unwrap();
    passphrase
        .keys_for_login(&prelogin)
        .unwrap()
        .auth_key_base64()
}

/// Passphrase login of a new device.
fn login(
    client: &Client,
    username: &str,
    passphrase: &keys::Passphrase,
    device: &keys::DeviceKey,
) -> (u16, Value) {
    client.post(
        "/v1/sessions",
        json!({
            "username": username,
            "authKey": auth_key(client, username, passphrase),
            "deviceName": "phone",
            "publicKey": device.public_base64(),
        }),
    )
}

fn snapshot(keyring: &keys::Keyring, record_type: &str, id: &str, base: i64, json: &str) -> Value {
    serde_json::to_value(
        envelope::seal_snapshot(
            keyring,
            &SnapshotInput {
                record_type,
                id,
                base_revision: base,
                deleted: false,
                expires_at: None,
                record_json: json,
            },
        )
        .unwrap(),
    )
    .unwrap()
}

fn token(session: &Value) -> String {
    session["token"].as_str().unwrap().to_owned()
}

type Socket = tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<std::net::TcpStream>>;

fn connect_events(server: &TestServer, token: &str) -> Socket {
    let url = format!(
        "{}/v1/events?token={token}",
        server.url.replace("http://", "ws://")
    );
    let (socket, _) = tungstenite::connect(url).unwrap();
    if let tungstenite::stream::MaybeTlsStream::Plain(s) = socket.get_ref() {
        s.set_read_timeout(Some(Duration::from_millis(1500)))
            .unwrap();
    }
    socket
}

/// The next `seq` message, or `None` after the read timeout.
fn next_seq(socket: &mut Socket) -> Option<i64> {
    loop {
        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                if let ServerMessage::Seq { seq } = serde_json::from_str(&text).unwrap() {
                    return Some(seq);
                }
            }
            Ok(_) => continue,
            Err(_) => return None,
        }
    }
}

/// Whether an `account` message arrives before the read timeout (other messages are skipped).
fn next_account(socket: &mut Socket) -> bool {
    loop {
        match socket.read() {
            Ok(tungstenite::Message::Text(text)) => {
                if serde_json::from_str::<ServerMessage>(&text).unwrap() == ServerMessage::Account {
                    return true;
                }
            }
            Ok(_) => continue,
            Err(_) => return false,
        }
    }
}

#[test]
fn accounts_records_and_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let anon = Client::new(&server);

    let (status, info) = anon.get("/v1/info");
    assert_eq!((status, info["protocol"].as_i64()), (200, Some(2)));
    assert_eq!(info["registration"], "open");

    // Register; the first account is server admin, its device the admin device.
    let creds = credentials();
    let (status, session) = register(&anon, "  Ann ", &creds, None);
    assert_eq!(status, 200, "{session}");
    assert_eq!(
        (&session["serverAdmin"], &session["adminDevice"]),
        (&json!(true), &json!(true))
    );
    let laptop = anon.with_token(&token(&session));
    assert_eq!(
        register(&anon, "ann", &credentials(), None).1["error"],
        "username_taken"
    );

    // Prelogin: real parameters for ann, stable fake ones for unknown users.
    let (_, pre) = anon.post("/v1/prelogin", json!({ "username": "ANN" }));
    assert_eq!(pre["salt"], json!(creds.wrapped.salt));
    let (_, ghost1) = anon.post("/v1/prelogin", json!({ "username": "ghost" }));
    let (_, ghost2) = anon.post("/v1/prelogin", json!({ "username": "ghost" }));
    assert_eq!(ghost1, ghost2);
    assert_eq!(ghost1["memoryKiB"], 65536);

    // Passphrase login of a second device; the wrapped keyring opens there and it stores its box.
    let phone_key = keys::DeviceKey::generate();
    assert_eq!(
        login(&anon, "ann", &keys::Passphrase::generate(), &phone_key).0,
        401
    );
    let (status, session) = login(&anon, "ann", &creds.passphrase, &phone_key);
    assert_eq!(status, 200);
    assert_eq!(session["adminDevice"], false);
    let phone = anon.with_token(&token(&session));
    assert_eq!(phone.get("/v1/devices/current/key-box").0, 404);
    let (_, ring) = phone.get("/v1/account/keyring");
    let ring: KeyringResponse = serde_json::from_value(ring).unwrap();
    let derived = creds
        .passphrase
        .keys_for_login(&ring.keyring.prelogin())
        .unwrap();
    let keyring = keys::unwrap_keyring(&ring.keyring, &derived).unwrap();
    assert_eq!(keyring, creds.keyring);
    assert_eq!(
        phone.put_json(
            "/v1/devices/current/key-box",
            json!({ "keyVersion": 1, "keyBox": key_box(&keyring, &phone_key) })
        ),
        204
    );
    let (_, own) = phone.get("/v1/devices/current/key-box");
    let own: KeyBoxBody = serde_json::from_value(own).unwrap();
    assert_eq!(
        keys::open_key_box(&own.key_box, &phone_key).unwrap(),
        keyring
    );
    let (_, account) = phone.get("/v1/account");
    assert_eq!(account["devices"].as_array().unwrap().len(), 2);
    assert_eq!(account["username"], "ann");
    assert_eq!(account["keyVersion"], 1);
    assert_eq!(account["devices"][0]["admin"], true);

    // The phone listens; the laptop's own socket is not notified of its own writes.
    let mut phone_events = connect_events(&server, &token(&session));
    assert_eq!(next_seq(&mut phone_events), Some(0));
    let mut laptop_events = connect_events(&server, laptop.token.as_ref().unwrap());
    assert_eq!(next_seq(&mut laptop_events), Some(0));

    // A device joining (and leaving) tells every connected device to reload its device list.
    let (_, watch) = login(
        &anon,
        "ann",
        &creds.passphrase,
        &keys::DeviceKey::generate(),
    );
    assert!(next_account(&mut phone_events));
    assert!(next_account(&mut laptop_events));
    let watch_id = watch["deviceId"].as_str().unwrap().to_owned();
    assert_eq!(phone.delete(&format!("/v1/devices/{watch_id}")), 204);
    assert!(next_account(&mut phone_events));
    assert!(next_account(&mut laptop_events));

    let key = &creds.keyring;
    let (status, pushed) = laptop.post(
        "/v1/records",
        json!({ "envelopes": [
            snapshot(key, "folder", "f1", 0, r#"{"id":"f1","name":"Work"}"#),
            snapshot(key, "note", "n1", 0, r#"{"id":"n1"}"#),
            { "type": "note", "id": "bad/id", "kind": "snapshot", "revision": 1, "keyVersion": 1, "baseRevision": 0, "ciphertext": "AAAA" },
            { "type": "note", "id": "n9", "kind": "delta", "revision": 1, "keyVersion": 1, "baseRevision": 0, "ciphertext": "AAAA" },
        ]}),
    );
    assert_eq!(status, 200, "{pushed}");
    let pushed: PushResponse = serde_json::from_value(pushed).unwrap();
    assert_eq!(pushed.seq, 2);
    assert!(matches!(
        pushed.results[0],
        PushResult::Ok {
            revision: 1,
            server_seq: 1
        }
    ));
    assert!(
        matches!(&pushed.results[2], PushResult::Rejected { error, .. } if error == "bad_request")
    );
    assert!(
        matches!(&pushed.results[3], PushResult::Rejected { error, .. } if error == "unsupported")
    );
    assert_eq!(next_seq(&mut phone_events), Some(2));
    assert_eq!(next_seq(&mut laptop_events), None);

    // A stale write conflicts and carries the current envelope, which decrypts.
    let (_, conflict) = phone.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(key, "folder", "f1", 0, r#"{"id":"f1","name":"Job"}"#)] }),
    );
    let conflict: PushResponse = serde_json::from_value(conflict).unwrap();
    let PushResult::Conflict {
        current: Some(current),
    } = &conflict.results[0]
    else {
        panic!("{conflict:?}")
    };
    assert_eq!(
        envelope::open_envelope(key, current).unwrap(),
        r#"{"id":"f1","name":"Work"}"#
    );
    let (_, ok) = phone.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(key, "folder", "f1", 1, r#"{"id":"f1","name":"Job"}"#)] }),
    );
    assert_eq!(ok["seq"], 3);
    assert_eq!(next_seq(&mut laptop_events), Some(3));

    // Pull: latest version per record, ordered by seq, paged, with the key version.
    let (_, pulled) = laptop.get("/v1/records?after=0");
    let pulled: PullResponse = serde_json::from_value(pulled).unwrap();
    let order: Vec<_> = pulled
        .envelopes
        .iter()
        .map(|e| (e.id.as_str(), e.revision))
        .collect();
    assert_eq!(order, [("n1", 1), ("f1", 2)]);
    assert_eq!((pulled.seq, pulled.more, pulled.key_version), (3, false, 1));
    let (_, page) = laptop.get("/v1/records?after=0&limit=1");
    assert_eq!(
        (page["seq"].as_i64(), page["more"].as_bool()),
        (Some(2), Some(true))
    );

    // Blobs don't change unless replaced; an attachment tombstone deletes the blob.
    let blob = envelope::seal_blob(key, "a1", b"png bytes").unwrap();
    assert_eq!(laptop.put_bytes("/v1/blobs/a1", &blob), 201);
    assert_eq!(laptop.put_bytes("/v1/blobs/a1", b"other"), 200);
    assert_eq!(laptop.put_bytes("/v1/blobs/a2", b"ab"), 400);
    let (status, bytes) = phone.get_bytes("/v1/blobs/a1");
    assert_eq!(status, 200);
    assert_eq!(
        envelope::open_blob(key, "a1", &bytes).unwrap(),
        b"png bytes"
    );
    assert_eq!(phone.get_bytes("/v1/blobs/missing").0, 404);
    let mut tombstone = snapshot(key, "attachment", "a1", 0, r#"{"id":"a1","deletedAt":5}"#);
    tombstone["deleted"] = json!(true);
    laptop.post("/v1/records", json!({ "envelopes": [tombstone] }));
    assert_eq!(phone.get_bytes("/v1/blobs/a1").0, 404);
    let (status, metrics) = Client::new(&server).get_bytes("/metrics");
    let metrics = String::from_utf8(metrics).unwrap();
    assert_eq!(status, 200);
    assert!(metrics.contains("opennotes_websockets 2"), "{metrics}");
    assert!(metrics.contains("opennotes_records 3"), "{metrics}");

    // Another account sees none of it.
    let (_, bob) = register(&anon, "bob", &credentials(), None);
    let bob = anon.with_token(&token(&bob));
    assert_eq!(bob.get("/v1/records").1["envelopes"], json!([]));
    assert_eq!(bob.get_bytes("/v1/blobs/a1").0, 404);
    assert_eq!(bob.post("/v1/invites", json!({})).0, 403);

    // Logout revokes the token.
    assert_eq!(phone.delete("/v1/sessions/current"), 204);
    assert_eq!(phone.get("/v1/account").0, 401);
    assert_eq!(anon.get("/v1/account").0, 401);
}

#[test]
fn admin_device_and_rotation() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let anon = Client::new(&server);
    let creds = credentials();
    let (_, session) = register(&anon, "ann", &creds, None);
    let laptop = anon.with_token(&token(&session));
    let laptop_id = session["deviceId"].as_str().unwrap().to_owned();
    let phone_key = keys::DeviceKey::generate();
    let (_, phone_session) = login(&anon, "ann", &creds.passphrase, &phone_key);
    let phone = anon.with_token(&token(&phone_session));
    let phone_id = phone_session["deviceId"].as_str().unwrap().to_owned();
    let tablet_key = keys::DeviceKey::generate();
    let (_, tablet_session) = login(&anon, "ann", &creds.passphrase, &tablet_key);
    let tablet = anon.with_token(&token(&tablet_session));

    // Nobody removes the administrator device, not even itself.
    assert_eq!(phone.delete(&format!("/v1/devices/{laptop_id}")), 403);
    assert_eq!(laptop.delete(&format!("/v1/devices/{laptop_id}")), 403);
    // Any other device may remove a normal device.
    let (_, watch_session) = login(
        &anon,
        "ann",
        &creds.passphrase,
        &keys::DeviceKey::generate(),
    );
    let watch = anon.with_token(&token(&watch_session));
    let watch_id = watch_session["deviceId"].as_str().unwrap().to_owned();
    assert_eq!(phone.delete(&format!("/v1/devices/{watch_id}")), 204);
    assert_eq!(watch.get("/v1/account").0, 401, "removed by the phone");
    assert_eq!(laptop.delete("/v1/sessions/current"), 403);
    // Handing over and taking back with the passphrase.
    assert_eq!(
        laptop.put_json("/v1/account/admin", json!({ "deviceId": phone_id })),
        204
    );
    assert_eq!(
        laptop.put_json("/v1/account/admin", json!({ "deviceId": laptop_id })),
        403
    );
    assert_eq!(phone.get("/v1/account").1["adminDeviceId"], json!(phone_id));
    let (status, _) = laptop.post(
        "/v1/account/admin/takeover",
        json!({ "authKey": auth_key(&anon, "ann", &keys::Passphrase::generate()) }),
    );
    assert_eq!(status, 401);
    let (status, _) = laptop.post(
        "/v1/account/admin/takeover",
        json!({ "authKey": auth_key(&anon, "ann", &creds.passphrase) }),
    );
    assert_eq!(status, 204);

    // Old data, then a rotation that keeps the phone and drops the tablet.
    laptop.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.keyring, "note", "n1", 0, r#"{"id":"n1"}"#)] }),
    );
    let blob = envelope::seal_blob(&creds.keyring, "a1", b"img").unwrap();
    assert_eq!(laptop.put_bytes("/v1/blobs/a1", &blob), 201);
    let rotated = creds.keyring.with_new_key();
    let new_passphrase = keys::Passphrase::generate();
    let (new_wrapped, new_keys) = keys::wrap_keyring(&rotated, &new_passphrase, &FAST_KDF).unwrap();
    let rotate = |client: &Client, version: u32| {
        client
            .post(
                "/v1/account/rotate",
                json!({
                    "authKey": new_keys.auth_key_base64(),
                    "keyring": new_wrapped,
                    "keyVersion": version,
                    "keyBoxes": {
                        laptop_id.clone(): key_box(&rotated, &creds.device),
                        phone_id.clone(): key_box(&rotated, &phone_key),
                    },
                }),
            )
            .0
    };
    assert_eq!(rotate(&phone, 2), 403);
    assert_eq!(rotate(&laptop, 3), 400);
    let mut phone_events = connect_events(&server, phone.token.as_ref().unwrap());
    next_seq(&mut phone_events);
    assert_eq!(rotate(&laptop, 2), 204);
    assert!(
        next_seq(&mut phone_events).is_some(),
        "devices are told to sync"
    );
    assert_eq!(tablet.get("/v1/account").0, 401, "removed");
    assert_eq!(
        login(&anon, "ann", &creds.passphrase, &tablet_key).0,
        401,
        "old passphrase"
    );
    // The phone reads the new key from its box; pushes with the old key are refused.
    let (_, own) = phone.get("/v1/devices/current/key-box");
    let own: KeyBoxBody = serde_json::from_value(own).unwrap();
    assert_eq!(own.key_version, 2);
    assert_eq!(
        keys::open_key_box(&own.key_box, &phone_key).unwrap(),
        rotated
    );
    let (_, refused) = phone.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.keyring, "note", "n2", 0, "{}")] }),
    );
    assert_eq!(refused["results"][0]["error"], "stale_key");
    assert_eq!(phone.get("/v1/records?after=0").1["keyVersion"], 2);

    // Re-encrypting: stale envelopes and blobs until nothing is left.
    let (_, stale) = laptop.get("/v1/account/stale");
    let stale: StaleResponse = serde_json::from_value(stale).unwrap();
    assert_eq!(
        (stale.envelopes.len(), stale.blobs.as_slice()),
        (1, ["a1".to_owned()].as_slice())
    );
    let old = &stale.envelopes[0];
    let json = envelope::open_envelope(&rotated, old).unwrap();
    let (_, pushed) = laptop.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&rotated, "note", "n1", old.revision, &json)] }),
    );
    assert_eq!(pushed["results"][0]["status"], "ok");
    let bytes = envelope::open_blob(&rotated, "a1", &blob).unwrap();
    let resealed = envelope::seal_blob(&rotated, "a1", &bytes).unwrap();
    assert_eq!(
        laptop.put_bytes("/v1/blobs/a1?replace=true", &resealed),
        201
    );
    let (_, stale) = laptop.get("/v1/account/stale");
    assert_eq!(
        stale,
        json!({ "envelopes": [], "blobs": [], "more": false })
    );
    let (_, fetched) = phone.get_bytes("/v1/blobs/a1");
    assert_eq!(envelope::blob_key_version(&fetched), Some(2));

    // Old keys are dropped by new boxes for every device.
    let current = rotated.only_current();
    assert_eq!(
        laptop.put_json(
            "/v1/account/key-boxes",
            json!({ "keyVersion": 2, "keyBoxes": { laptop_id.clone(): key_box(&current, &creds.device) } })
        ),
        400
    );
    assert_eq!(
        laptop.put_json(
            "/v1/account/key-boxes",
            json!({ "keyVersion": 2, "keyBoxes": {
                laptop_id.clone(): key_box(&current, &creds.device),
                phone_id.clone(): key_box(&current, &phone_key),
            } })
        ),
        204
    );
    // The new passphrase logs in; the admin device removes the phone and may then leave.
    assert_eq!(
        login(&anon, "ann", &new_passphrase, &keys::DeviceKey::generate()).0,
        200
    );
    let devices = laptop.get("/v1/account").1["devices"]
        .as_array()
        .unwrap()
        .clone();
    for device in devices.iter().filter(|d| d["id"] != json!(laptop_id)) {
        assert_eq!(
            laptop.delete(&format!("/v1/devices/{}", device["id"].as_str().unwrap())),
            204
        );
    }
    assert_eq!(laptop.delete("/v1/sessions/current"), 204);
}

#[test]
fn pairing_with_a_one_time_code() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let anon = Client::new(&server);
    let creds = credentials();
    let (_, session) = register(&anon, "ann", &creds, None);
    let laptop = anon.with_token(&token(&session));

    // The signed-in laptop shows the code; the new phone types it.
    let (status, created) = laptop.post("/v1/pairings", json!({}));
    assert_eq!(status, 200);
    let id = created["pairingId"].as_str().unwrap().to_owned();
    let code = pairing::generate_code();
    let (status, joined) = anon.post("/v1/pairings/join", json!({ "username": "ann" }));
    assert_eq!(status, 200, "{joined}");
    assert_eq!(joined["pairingId"], json!(id));
    let ticket = joined["ticket"].as_str().unwrap().to_owned();
    assert_eq!(
        anon.post("/v1/pairings/join", json!({ "username": "ann" }))
            .0,
        409
    );
    let new = |method: &str, path: &str, body: Option<Value>| -> (u16, Value) {
        let url = format!("{}{path}", server.url);
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .build()
            .into();
        let mut response = match (method, body) {
            ("GET", _) => agent
                .get(&url)
                .header(PAIRING_TICKET_HEADER, &ticket)
                .call(),
            ("PUT", Some(b)) => agent
                .put(&url)
                .header(PAIRING_TICKET_HEADER, &ticket)
                .send_json(b),
            ("DELETE", _) => agent
                .delete(&url)
                .header(PAIRING_TICKET_HEADER, &ticket)
                .call(),
            _ => unreachable!(),
        }
        .unwrap();
        (
            response.status().as_u16(),
            response.body_mut().read_json().unwrap_or(Value::Null),
        )
    };

    let laptop_pake = pairing::Pake::start(pairing::Side::SignedIn, &code).unwrap();
    let phone_pake =
        pairing::Pake::start(pairing::Side::New, &pairing::display_code(&code)).unwrap();
    assert_eq!(
        laptop.put_json(
            &format!("/v1/pairings/{id}/pake"),
            json!({ "message": laptop_pake.message })
        ),
        204
    );
    assert_eq!(
        new(
            "PUT",
            &format!("/v1/pairings/{id}/pake"),
            Some(json!({ "message": phone_pake.message }))
        )
        .0,
        204
    );
    assert_eq!(
        new(
            "PUT",
            &format!("/v1/pairings/{id}/pake"),
            Some(json!({ "message": "again" }))
        )
        .0,
        400
    );
    let (_, state) = new("GET", &format!("/v1/pairings/{id}"), None);
    let state: PairingState = serde_json::from_value(state).unwrap();
    let phone_session = phone_pake
        .finish(state.device.as_deref().unwrap(), &id)
        .unwrap();
    let phone_key = keys::DeviceKey::generate();
    let request = pairing::PairingRequest {
        public_key: phone_key.public_base64(),
        device_name: "Pixel 8".into(),
    };
    let sealed = phone_session.seal_request(&request).unwrap();
    assert_eq!(
        new(
            "PUT",
            &format!("/v1/pairings/{id}/request"),
            Some(json!({ "request": sealed }))
        )
        .0,
        204
    );

    // The laptop opens the request, approves and hands over the keyring.
    let (_, state) = laptop.get(&format!("/v1/pairings/{id}"));
    let state: PairingState = serde_json::from_value(state).unwrap();
    assert!(
        state.session.is_none(),
        "only the new side sees the session"
    );
    let laptop_session = laptop_pake
        .finish(state.new_device.as_deref().unwrap(), &id)
        .unwrap();
    let opened = laptop_session
        .open_request(state.request.as_deref().unwrap())
        .unwrap();
    assert_eq!(opened, request);
    let response = laptop_session
        .seal_response(&pairing::PairingResponse {
            account_id: session["accountId"].as_str().unwrap().into(),
            username: "ann".into(),
            keyring: creds.keyring.clone(),
        })
        .unwrap();
    let (status, _) = laptop.post(
        &format!("/v1/pairings/{id}/approve"),
        json!({
            "publicKey": opened.public_key,
            "deviceName": opened.device_name,
            "keyBox": key_box(&creds.keyring, &phone_key),
            "response": response,
        }),
    );
    assert_eq!(status, 204);
    let (_, state) = new("GET", &format!("/v1/pairings/{id}"), None);
    let state: PairingState = serde_json::from_value(state).unwrap();
    let received = phone_session
        .open_response(state.response.as_deref().unwrap())
        .unwrap();
    assert_eq!(received.keyring, creds.keyring);
    let phone = anon.with_token(&state.session.unwrap().token);
    let (_, account) = phone.get("/v1/account");
    assert_eq!(account["devices"][1]["name"], "Pixel 8");
    assert_eq!(new("DELETE", &format!("/v1/pairings/{id}"), None).0, 204);
    assert_eq!(new("GET", &format!("/v1/pairings/{id}"), None).0, 404);

    // The other direction: a new device opens the pairing, the signed-in one finds it.
    assert_eq!(laptop.get("/v1/pairings/current").0, 404);
    let (status, created) = anon.post("/v1/pairings/new", json!({ "username": "ann" }));
    assert_eq!(status, 200);
    assert!(created["ticket"].is_string());
    assert_eq!(
        laptop.get("/v1/pairings/current").1["pairingId"],
        created["pairingId"]
    );
    assert_eq!(
        anon.post("/v1/pairings/new", json!({ "username": "nobody" }))
            .0,
        404
    );
    // Strangers can't read it.
    assert_eq!(
        anon.get(&format!(
            "/v1/pairings/{}",
            created["pairingId"].as_str().unwrap()
        ))
        .0,
        401
    );
}

#[test]
fn invite_registration_and_rate_limit() {
    let dir = tempfile::tempdir().unwrap();
    let config = opennotes_server::config::Config {
        registration: Registration::Invite,
        ..testing::config(dir.path())
    };
    // An invite for the first account, as the command line would create it.
    let first = {
        let storage =
            opennotes_server::storage::SqliteStorage::open(&config.database_path).unwrap();
        opennotes_server::api::create_invite_code(&storage, None, 1)
            .unwrap()
            .code
    };
    let server = TestServer::start(config);
    let anon = Client::new(&server);
    assert_eq!(anon.get("/v1/info").1["registration"], "invite");

    let (status, body) = register(&anon, "ann", &credentials(), None);
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("invalid_invite"))
    );
    let (status, session) = register(&anon, "ann", &credentials(), Some(&first.to_lowercase()));
    assert_eq!(status, 200, "{session}");
    assert_eq!(register(&anon, "bob", &credentials(), Some(&first)).0, 403);

    let admin = anon.with_token(&token(&session));
    let (status, invite) = admin.post("/v1/invites", json!({ "expiresInDays": 2 }));
    assert_eq!(status, 200);
    let code = invite["code"].as_str().unwrap();
    let bob_creds = credentials();
    let (status, bob) = register(&anon, "bob", &bob_creds, Some(code));
    assert_eq!(status, 200);
    assert_eq!(bob["serverAdmin"], false);

    // Five wrong passphrases, then the username is locked for a while.
    let device = keys::DeviceKey::generate();
    for _ in 0..5 {
        assert_eq!(
            login(&anon, "bob", &keys::Passphrase::generate(), &device).0,
            401
        );
    }
    let (status, body) = login(&anon, "bob", &bob_creds.passphrase, &device);
    assert_eq!(
        (status, body["error"].as_str()),
        (429, Some("rate_limited"))
    );

    let (status, _) = Client::new(&server).get("/healthz");
    assert_eq!(status, 200);
}

#[test]
fn large_push_requests_are_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let anon = Client::new(&server);
    let creds = credentials();
    let (_, session) = register(&anon, "ann", &creds, None);
    let client = anon.with_token(&token(&session));
    // ~6 MB in one request: well above axum's 2 MB default, below MAX_PUSH_BYTES.
    let big = format!(r#"{{"id":"n1","text":"{}"}}"#, "x".repeat(6 * 1024 * 1024));
    let (status, body) = client.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.keyring, "note", "n1", 0, &big)] }),
    );
    assert_eq!(status, 200, "{body}");
}

#[test]
fn storage_usage_and_quota() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(opennotes_server::config::Config {
        default_quota: Some(20_000),
        ..testing::config(dir.path())
    });
    let anon = Client::new(&server);
    let creds = credentials();
    let (_, session) = register(&anon, "ann", &creds, None);
    let client = anon.with_token(&token(&session));

    let (status, body) = client.get("/v1/account/storage");
    assert_eq!(status, 200, "{body}");
    assert_eq!(body["limit"], 20_000);
    assert_eq!(body["used"]["records"], 0);

    // Random text does not compress, so the envelopes keep their size.
    let text = |bytes: usize| -> String {
        opennotes_core::crypto::random_bytes(bytes / 2)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    };
    let small = format!(r#"{{"id":"n1","text":"{}"}}"#, text(1_000));
    let (_, body) = client.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.keyring, "note", "n1", 0, &small)] }),
    );
    assert_eq!(body["results"][0]["status"], "ok", "{body}");
    let big = format!(r#"{{"id":"n2","text":"{}"}}"#, text(60_000));
    let (_, body) = client.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.keyring, "note", "n2", 0, &big)] }),
    );
    assert_eq!(body["results"][0]["status"], "rejected", "{body}");
    assert_eq!(body["results"][0]["error"], "quota_exceeded", "{body}");

    // Blobs: refused beyond the limit (507).
    let mut blob = vec![0, 0, 0, 1];
    blob.extend(opennotes_core::crypto::random_bytes(25_000));
    assert_eq!(client.put_bytes("/v1/blobs/a1", &blob), 507);
    assert_eq!(client.put_bytes("/v1/blobs/a2", &blob[..5_000]), 201);

    let (_, body) = client.get("/v1/account/storage");
    assert!(body["used"]["records"].as_u64().unwrap() > 1_000, "{body}");
    assert_eq!(body["used"]["blobs"], 5_000);
    assert_eq!(body["count"]["records"], 1);
    assert_eq!(body["count"]["notes"], 1);
    assert_eq!(body["count"]["blobs"], 1);
    assert!(body["used"].get("notes").is_none(), "{body}");

    // A full account can still delete: a tombstone is smaller than the note.
    let tombstone = serde_json::to_value(
        envelope::seal_snapshot(
            &creds.keyring,
            &SnapshotInput {
                record_type: "note",
                id: "n1",
                base_revision: 1,
                deleted: true,
                expires_at: None,
                record_json: r#"{"id":"n1","deletedAt":1}"#,
            },
        )
        .unwrap(),
    )
    .unwrap();
    let (_, body) = client.post("/v1/records", json!({ "envelopes": [tombstone] }));
    assert_eq!(body["results"][0]["status"], "ok", "{body}");
    // The tombstone is still a record, but no longer a note.
    let (_, body) = client.get("/v1/account/storage");
    assert_eq!(body["count"]["records"], 1);
    assert_eq!(body["count"]["notes"], 0);
}
