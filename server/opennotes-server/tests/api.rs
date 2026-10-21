//! Protocol tests against a real server on a local port (HTTP via ureq, WebSocket via
//! tungstenite), following spec/SYNC.md.

use std::time::Duration;

use opennotes_server::config::Registration;
use opennotes_server::testing::{self, FAST_KDF, TestServer};
use opennotes_sync::envelope::{self, SnapshotInput};
use opennotes_sync::keys;
use opennotes_sync::protocol::*;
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
    account_key: Vec<u8>,
    wrapped: keys::WrappedAccountKey,
    auth_key: String,
}

fn credentials(password: &str) -> Credentials {
    let account_key = keys::generate_account_key();
    let (wrapped, derived) = keys::wrap_account_key(&account_key, password, &FAST_KDF).unwrap();
    Credentials {
        account_key: account_key.to_vec(),
        wrapped,
        auth_key: derived.auth_key_base64(),
    }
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
            "accountKey": creds.wrapped,
            "inviteCode": invite,
            "deviceName": "laptop",
        }),
    )
}

fn login(client: &Client, username: &str, password: &str) -> (u16, Value) {
    let (_, prelogin) = client.post("/v1/prelogin", json!({ "username": username }));
    let prelogin: PreloginResponse = serde_json::from_value(prelogin).unwrap();
    let derived = keys::derive_keys_for_login(password, &prelogin).unwrap();
    client.post(
        "/v1/sessions",
        json!({ "username": username, "authKey": derived.auth_key_base64(), "deviceName": "phone" }),
    )
}

fn snapshot(key: &[u8], record_type: &str, id: &str, base: i64, json: &str) -> Value {
    serde_json::to_value(
        envelope::seal_snapshot(
            key,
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

#[test]
fn accounts_records_and_notifications() {
    let dir = tempfile::tempdir().unwrap();
    let server = TestServer::start(testing::config(dir.path()));
    let anon = Client::new(&server);

    let (status, info) = anon.get("/v1/info");
    assert_eq!((status, info["protocol"].as_i64()), (200, Some(1)));
    assert_eq!(info["registration"], "open");

    // Register; the first account is admin. Usernames are normalized and unique.
    let creds = credentials("correct-horse-1");
    let (status, session) = register(&anon, "  Ann ", &creds, None);
    assert_eq!(status, 200, "{session}");
    assert_eq!(session["admin"], true);
    let laptop = anon.with_token(&token(&session));
    assert_eq!(
        register(&anon, "ann", &credentials("x"), None).1["error"],
        "username_taken"
    );

    // Hints and weak parameters are refused.
    let mut hinted = credentials("x");
    hinted.wrapped.hint = Some("my dog".into());
    assert_eq!(register(&anon, "hint", &hinted, None).0, 400);

    // Prelogin: real parameters for ann, stable fake ones for unknown users.
    let (_, pre) = anon.post("/v1/prelogin", json!({ "username": "ANN" }));
    assert_eq!(pre["salt"], json!(creds.wrapped.salt));
    let (_, ghost1) = anon.post("/v1/prelogin", json!({ "username": "ghost" }));
    let (_, ghost2) = anon.post("/v1/prelogin", json!({ "username": "ghost" }));
    assert_eq!(ghost1, ghost2);
    assert_eq!(ghost1["memoryKiB"], 65536);

    // Login with the password from a second device; the wrapped key unwraps there.
    assert_eq!(login(&anon, "ann", "wrong").0, 401);
    let (status, session) = login(&anon, "ann", "correct-horse-1");
    assert_eq!(status, 200);
    let phone = anon.with_token(&token(&session));
    let (_, key) = phone.get("/v1/account/key");
    let wrapped: keys::WrappedAccountKey = serde_json::from_value(key).unwrap();
    let (account_key, _) = keys::unwrap_account_key(&wrapped, "correct-horse-1").unwrap();
    assert_eq!(account_key.to_vec(), creds.account_key);
    let (_, account) = phone.get("/v1/account");
    assert_eq!(account["devices"].as_array().unwrap().len(), 2);
    assert_eq!(account["username"], "ann");

    // The phone listens; the laptop's own socket is not notified of its own writes.
    let mut phone_events = connect_events(&server, &token(&session));
    assert_eq!(next_seq(&mut phone_events), Some(0));
    let mut laptop_events = connect_events(&server, laptop.token.as_ref().unwrap());
    assert_eq!(next_seq(&mut laptop_events), Some(0));

    let key = &creds.account_key;
    let (status, pushed) = laptop.post(
        "/v1/records",
        json!({ "envelopes": [
            snapshot(key, "folder", "f1", 0, r#"{"id":"f1","name":"Work"}"#),
            snapshot(key, "note", "n1", 0, r#"{"id":"n1"}"#),
            { "type": "note", "id": "bad/id", "kind": "snapshot", "revision": 1, "baseRevision": 0, "ciphertext": "AAAA" },
            { "type": "note", "id": "n9", "kind": "delta", "revision": 1, "baseRevision": 0, "ciphertext": "AAAA" },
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

    // Pull: latest version per record, ordered by seq, paged.
    let (_, pulled) = laptop.get("/v1/records?after=0");
    let pulled: PullResponse = serde_json::from_value(pulled).unwrap();
    let order: Vec<_> = pulled
        .envelopes
        .iter()
        .map(|e| (e.id.as_str(), e.revision))
        .collect();
    assert_eq!(order, [("n1", 1), ("f1", 2)]);
    assert_eq!((pulled.seq, pulled.more), (3, false));
    let (_, page) = laptop.get("/v1/records?after=0&limit=1");
    assert_eq!(
        (page["seq"].as_i64(), page["more"].as_bool()),
        (Some(2), Some(true))
    );

    // Blobs are immutable; an attachment tombstone deletes the blob.
    let blob = envelope::seal_blob(key, "a1", b"png bytes").unwrap();
    assert_eq!(laptop.put_bytes("/v1/blobs/a1", &blob), 201);
    assert_eq!(laptop.put_bytes("/v1/blobs/a1", b"other"), 200);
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
    let (_, bob) = register(&anon, "bob", &credentials("pw"), None);
    let bob = anon.with_token(&token(&bob));
    assert_eq!(bob.get("/v1/records").1["envelopes"], json!([]));
    assert_eq!(bob.get_bytes("/v1/blobs/a1").0, 404);
    assert_eq!(bob.post("/v1/invites", json!({})).0, 403);

    // Password change: same account key, new wrapping; the old password stops working.
    let (_, pre) = phone.post("/v1/prelogin", json!({ "username": "ann" }));
    let old = keys::derive_keys_for_login("correct-horse-1", &serde_json::from_value(pre).unwrap())
        .unwrap();
    let (new_wrapped, new_keys) =
        keys::wrap_account_key(&account_key, "new-password", &FAST_KDF).unwrap();
    assert_eq!(
        phone.put_json(
            "/v1/account/password",
            json!({ "authKey": old.auth_key_base64(), "newAuthKey": new_keys.auth_key_base64(), "accountKey": new_wrapped }),
        ),
        204
    );
    assert_eq!(login(&anon, "ann", "correct-horse-1").0, 401);
    assert_eq!(login(&anon, "ann", "new-password").0, 200);

    // Logout revokes the token.
    assert_eq!(phone.delete("/v1/sessions/current"), 204);
    assert_eq!(phone.get("/v1/account").0, 401);
    assert_eq!(anon.get("/v1/account").0, 401);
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

    let (status, body) = register(&anon, "ann", &credentials("pw"), None);
    assert_eq!(
        (status, body["error"].as_str()),
        (403, Some("invalid_invite"))
    );
    let (status, session) = register(
        &anon,
        "ann",
        &credentials("pw"),
        Some(&first.to_lowercase()),
    );
    assert_eq!(status, 200, "{session}");
    assert_eq!(
        register(&anon, "bob", &credentials("pw"), Some(&first)).0,
        403
    );

    let admin = anon.with_token(&token(&session));
    let (status, invite) = admin.post("/v1/invites", json!({ "expiresInDays": 2 }));
    assert_eq!(status, 200);
    let code = invite["code"].as_str().unwrap();
    let (status, bob) = register(&anon, "bob", &credentials("pw"), Some(code));
    assert_eq!(status, 200);
    assert_eq!(bob["admin"], false);

    // Five wrong passwords, then the username is locked for a while.
    for _ in 0..5 {
        assert_eq!(login(&anon, "bob", "wrong").0, 401);
    }
    let (status, body) = login(&anon, "bob", "pw");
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
    let creds = credentials("pw");
    let (_, session) = register(&anon, "ann", &creds, None);
    let client = anon.with_token(&token(&session));
    // ~6 MB in one request: well above axum's 2 MB default, below MAX_PUSH_BYTES.
    let big = format!(r#"{{"id":"n1","text":"{}"}}"#, "x".repeat(6 * 1024 * 1024));
    let (status, body) = client.post(
        "/v1/records",
        json!({ "envelopes": [snapshot(&creds.account_key, "note", "n1", 0, &big)] }),
    );
    assert_eq!(status, 200, "{body}");
}
