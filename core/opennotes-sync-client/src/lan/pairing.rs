//! Pairing on the LAN (spec/SYNC.md, "Pairing on the LAN"): the one-time code and SPAKE2 of
//! server pairing over a direct TCP connection. The device showing the code listens
//! ([`Listening`]); the other one connects ([`connect`]) – by the QR code's address, or one found
//! by discovery. Either the member or the new device can show the code; the sessions are
//! [`member`] and [`new_device`].

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::time::Duration;

use opennotes_sync::group::GroupState;
use opennotes_sync::keys::{DeviceKey, Keyring};
use opennotes_sync::pairing::{
    self, LanInvite, LanPairingResponse, LanPake, PairingRequest, Side, display_code,
};
use opennotes_sync::protocol::PAIRING_LIFETIME_MS;
use opennotes_sync::storage::SyncStorage;
use serde_json::{Value, json};

use crate::group;
use crate::pairing::{Cancel, Shown};
use crate::{Result, SyncError};

const MAX_MESSAGE: usize = 1024 * 1024;
const STEP_TIMEOUT: Duration = Duration::from_secs(30);

fn net(e: impl std::fmt::Display) -> SyncError {
    SyncError::Network(e.to_string())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn send(stream: &mut TcpStream, value: &Value) -> Result<()> {
    let bytes = serde_json::to_vec(value).expect("serializable");
    stream
        .write_all(&(bytes.len() as u32).to_be_bytes())
        .and_then(|()| stream.write_all(&bytes))
        .map_err(net)
}

/// The next message; `error` messages end the pairing.
fn recv(stream: &mut TcpStream, cancel: &Cancel) -> Result<Value> {
    let mut len = [0u8; 4];
    loop {
        match stream.read_exact(&mut len) {
            Ok(()) => break,
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                if cancel.is_cancelled() {
                    return Err(SyncError::Cancelled);
                }
            }
            Err(e) => return Err(net(e)),
        }
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > MAX_MESSAGE {
        return Err(net("pairing message too large"));
    }
    let mut bytes = vec![0u8; len];
    stream.read_exact(&mut bytes).map_err(net)?;
    let value: Value = serde_json::from_slice(&bytes).map_err(|e| SyncError::Core(e.into()))?;
    if value["type"] == "error" {
        return Err(match value["error"].as_str() {
            Some("wrong_code") => SyncError::WrongCode,
            _ => SyncError::PairingGone,
        });
    }
    Ok(value)
}

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str> {
    value[name]
        .as_str()
        .ok_or_else(|| SyncError::Network(format!("pairing message without {name}")))
}

/// This device's address on the LAN, for the QR code: the interface of the default route, or –
/// on a network without one (no gateway) – the one that reaches the private address ranges or
/// the mDNS group.
pub fn local_ip() -> Option<IpAddr> {
    // Connecting a UDP socket sends nothing; it only picks the route and so the interface.
    const PROBES: [&str; 5] = [
        "192.0.2.1:9",
        "192.168.255.254:9",
        "10.255.255.254:9",
        "172.31.255.254:9",
        "224.0.0.251:5353",
    ];
    PROBES.iter().find_map(|probe| {
        let socket = UdpSocket::bind("0.0.0.0:0").ok()?;
        socket.connect(probe).ok()?;
        let ip = socket.local_addr().ok()?.ip();
        (!ip.is_unspecified() && !ip.is_loopback()).then_some(ip)
    })
}

/// The device showing a code: listens until the other device connects.
pub struct Listening {
    listener: TcpListener,
    pub code: String,
    pub pairing_id: String,
    pub expires_at: i64,
    ip: IpAddr,
}

impl Listening {
    pub fn open() -> Result<Listening> {
        let listener = crate::lan::listen(opennotes_sync::lan::PAIRING_PORT)?;
        listener.set_nonblocking(true).map_err(net)?;
        Ok(Listening {
            listener,
            code: pairing::generate_code(),
            pairing_id: pairing::new_pairing_id(),
            expires_at: now_ms() + PAIRING_LIFETIME_MS,
            ip: local_ip().unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST)),
        })
    }

    pub fn port(&self) -> u16 {
        self.listener.local_addr().map(|a| a.port()).unwrap_or(0)
    }

    pub fn invite(&self) -> LanInvite {
        LanInvite {
            addr: SocketAddr::new(self.ip, self.port()).to_string(),
            pairing_id: self.pairing_id.clone(),
            code: self.code.clone(),
        }
    }

    /// What to show: the code and the QR code with the address.
    pub fn shown(&self) -> Shown {
        Shown {
            code: display_code(&self.code),
            qr_payload: self.invite().qr_payload(),
            expires_at: self.expires_at,
        }
    }

    /// Waits for the other device (until cancelled or expired).
    pub fn accept(&self, cancel: &Cancel) -> Result<TcpStream> {
        loop {
            if cancel.is_cancelled() {
                return Err(SyncError::Cancelled);
            }
            if now_ms() > self.expires_at {
                return Err(SyncError::PairingGone);
            }
            match self.listener.accept() {
                Ok((stream, _)) => {
                    stream.set_nonblocking(false).map_err(net)?;
                    stream
                        .set_read_timeout(Some(Duration::from_millis(500)))
                        .map_err(net)?;
                    return Ok(stream);
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(net(e)),
            }
        }
    }
}

/// What to say when the other device does not answer: usually a firewall on it, or another
/// network (spec/SYNC.md, "Connection").
pub fn unreachable(addr: SocketAddr, e: std::io::Error) -> String {
    format!(
        "could not reach the other device at {} ({e}). Are both on the same network? A firewall \
         on it may block Open Notes: allow TCP ports {}–{} (on Linux: sudo ufw allow \"Open Notes\")",
        addr.ip(),
        opennotes_sync::lan::SYNC_PORT,
        opennotes_sync::lan::PAIRING_PORT,
    )
}

/// Connects to the device showing the code.
pub fn connect(addr: SocketAddr) -> Result<TcpStream> {
    let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
        .map_err(|e| SyncError::Lan(unreachable(addr, e)))?;
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(net)?;
    Ok(stream)
}

/// Runs SPAKE2: both send their message (with the pairing id), then derive the session key.
fn pake(
    stream: &mut TcpStream,
    side: Side,
    code: &str,
    pairing_id: &str,
    cancel: &Cancel,
) -> Result<pairing::LanSessionKey> {
    let pake = LanPake::start(side, code).map_err(|_| SyncError::WrongCode)?;
    send(
        stream,
        &json!({ "type": "pake", "message": pake.message, "id": pairing_id }),
    )?;
    let other = recv(stream, cancel)?;
    if other["type"] != "pake" || field(&other, "id")? != pairing_id {
        let _ = send(stream, &json!({ "type": "error", "error": "wrong_code" }));
        return Err(SyncError::WrongCode);
    }
    Ok(pake.finish(field(&other, "message")?, pairing_id)?)
}

/// The member's side: checks the code, asks `confirm(name)` ("Add *name*?"), adds the device to
/// the group and hands over keyring and group state. Returns the new device's name.
pub fn member(
    mut stream: TcpStream,
    store: &mut dyn SyncStorage,
    code: &str,
    pairing_id: &str,
    cancel: &Cancel,
    confirm: impl FnOnce(&str) -> bool,
) -> Result<String> {
    let key = pake(&mut stream, Side::SignedIn, code, pairing_id, cancel)?;
    let message = recv(&mut stream, cancel)?;
    let request: PairingRequest = match key.open_request(field(&message, "request")?) {
        Ok(request) => request,
        Err(_) => {
            let _ = send(
                &mut stream,
                &json!({ "type": "error", "error": "wrong_code" }),
            );
            return Err(SyncError::WrongCode);
        }
    };
    stream.set_read_timeout(Some(STEP_TIMEOUT)).map_err(net)?;
    if !confirm(&request.device_name) {
        let _ = send(
            &mut stream,
            &json!({ "type": "error", "error": "declined" }),
        );
        return Err(SyncError::Cancelled);
    }
    let state = group::add_member(store, &request.public_key, &request.device_name)?;
    let keyring = store
        .account()?
        .ok_or(SyncError::NotConfigured)?
        .keyring()?;
    let response = key.seal_response(&LanPairingResponse {
        group_id: state.group_id.clone(),
        keyring,
        group: serde_json::to_value(&state).expect("serializable"),
    })?;
    send(
        &mut stream,
        &json!({ "type": "response", "response": response }),
    )?;
    Ok(request.device_name)
}

/// The new device's side: sends its key and name, waits for the member's answer and joins the
/// group.
pub fn new_device(
    mut stream: TcpStream,
    store: &mut dyn SyncStorage,
    code: &str,
    pairing_id: &str,
    device_name: &str,
    cancel: &Cancel,
) -> Result<()> {
    let key = pake(&mut stream, Side::New, code, pairing_id, cancel)?;
    let device = DeviceKey::generate();
    let request = key.seal_request(&PairingRequest {
        public_key: device.public_base64(),
        device_name: device_name.to_owned(),
    })?;
    send(
        &mut stream,
        &json!({ "type": "request", "request": request }),
    )?;
    // The member's user decides: wait as long as the code lives.
    stream
        .set_read_timeout(Some(Duration::from_millis(500)))
        .map_err(net)?;
    let message = recv(&mut stream, cancel)?;
    let response = key
        .open_response(field(&message, "response")?)
        .map_err(|_| SyncError::WrongCode)?;
    let state: GroupState =
        serde_json::from_value(response.group).map_err(|e| SyncError::Core(e.into()))?;
    if state.group_id != response.group_id || !state.is_member(&device.public_base64()) {
        return Err(SyncError::Network(
            "the other device sent a wrong group".into(),
        ));
    }
    let keyring: Keyring = response.keyring;
    group::join(store, &state, &keyring, &device)
}
