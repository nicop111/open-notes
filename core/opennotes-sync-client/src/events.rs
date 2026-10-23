//! The `/v1/events` WebSocket (spec/SYNC.md, "Real-time notifications"): a blocking loop that
//! reconnects with exponential backoff (1 s … 60 s) and reports every `seq` message.

use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use opennotes_sync::protocol::ServerMessage;
use tungstenite::client::IntoClientRequest;
use tungstenite::{Connector, Message};

/// What the listener reports.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Event {
    /// Connected (again); the client should pull, it may have missed notifications.
    Connected,
    /// The account's seq advanced by a write of another device.
    Seq(i64),
    /// Devices, the administrator role or the key changed; reload the account.
    Account,
    /// The connection was lost; reconnecting.
    Disconnected(String),
    /// The token was refused; the listener stops.
    Unauthorized,
}

/// How long without any message (the server pings every 30 s) before the connection counts as
/// dead.
const SILENCE_LIMIT: Duration = Duration::from_secs(75);
const POLL: Duration = Duration::from_millis(500);

fn tls_connector() -> Connector {
    let roots = rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .expect("ring supports the default protocol versions")
    .with_root_certificates(roots)
    .with_no_client_auth();
    Connector::Rustls(Arc::new(config))
}

/// The WebSocket URL for a server URL: `https://x` → `wss://x/v1/events`.
pub fn events_url(server_url: &str) -> String {
    let base = server_url.trim_end_matches('/');
    let base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = base.strip_prefix("http://") {
        format!("ws://{rest}")
    } else {
        base.to_owned()
    };
    format!("{base}/v1/events")
}

enum Ended {
    Stopped,
    Unauthorized,
    Lost(String),
}

/// Listens until `stop` is set or the token is refused. Blocks; run it on its own thread.
pub fn listen(server_url: &str, token: &str, stop: &AtomicBool, mut on_event: impl FnMut(Event)) {
    let url = events_url(server_url);
    let mut backoff = Duration::from_secs(1);
    while !stop.load(Ordering::Relaxed) {
        let started = Instant::now();
        match run_connection(&url, token, stop, &mut on_event) {
            Ended::Stopped => return,
            Ended::Unauthorized => {
                on_event(Event::Unauthorized);
                return;
            }
            Ended::Lost(reason) => {
                on_event(Event::Disconnected(reason));
                if started.elapsed() > Duration::from_secs(60) {
                    backoff = Duration::from_secs(1);
                }
            }
        }
        let wake = Instant::now() + backoff;
        while Instant::now() < wake {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(POLL.min(wake - Instant::now()));
        }
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

fn run_connection(
    url: &str,
    token: &str,
    stop: &AtomicBool,
    on_event: &mut impl FnMut(Event),
) -> Ended {
    let mut request = match url.into_client_request() {
        Ok(r) => r,
        Err(e) => return Ended::Lost(e.to_string()),
    };
    match format!("Bearer {token}").parse() {
        Ok(value) => {
            request.headers_mut().insert("Authorization", value);
        }
        Err(_) => return Ended::Unauthorized,
    }
    let uri = request.uri().clone();
    let host = uri.host().unwrap_or("localhost").to_owned();
    let port = uri
        .port_u16()
        .unwrap_or(if uri.scheme_str() == Some("wss") {
            443
        } else {
            80
        });
    let address = match (host.as_str(), port)
        .to_socket_addrs()
        .map(|mut a| a.next())
    {
        Ok(Some(address)) => address,
        Ok(None) => return Ended::Lost(format!("cannot resolve {host}")),
        Err(e) => return Ended::Lost(e.to_string()),
    };
    let stream = match TcpStream::connect_timeout(&address, Duration::from_secs(10)) {
        Ok(s) => s,
        Err(e) => return Ended::Lost(e.to_string()),
    };
    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let connector = (uri.scheme_str() == Some("wss")).then(tls_connector);
    let mut socket = match tungstenite::client_tls_with_config(request, stream, None, connector) {
        Ok((socket, _)) => socket,
        Err(tungstenite::HandshakeError::Failure(tungstenite::Error::Http(response)))
            if response.status().as_u16() == 401 =>
        {
            return Ended::Unauthorized;
        }
        Err(e) => return Ended::Lost(e.to_string()),
    };
    let set_timeout =
        |socket: &tungstenite::WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>| {
            let stream = match socket.get_ref() {
                tungstenite::stream::MaybeTlsStream::Plain(s) => s,
                tungstenite::stream::MaybeTlsStream::Rustls(s) => s.get_ref(),
                _ => return,
            };
            let _ = stream.set_read_timeout(Some(POLL));
        };
    set_timeout(&socket);
    on_event(Event::Connected);
    let mut last_message = Instant::now();
    loop {
        if stop.load(Ordering::Relaxed) {
            let _ = socket.close(None);
            let _ = socket.flush();
            return Ended::Stopped;
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                last_message = Instant::now();
                match serde_json::from_str(&text) {
                    Ok(ServerMessage::Seq { seq }) => on_event(Event::Seq(seq)),
                    Ok(ServerMessage::Account) => on_event(Event::Account),
                    _ => {}
                }
            }
            Ok(Message::Close(_)) => return Ended::Lost("closed by the server".into()),
            Ok(_) => {
                // Pings are answered by tungstenite on the next flush.
                last_message = Instant::now();
                let _ = socket.flush();
            }
            Err(tungstenite::Error::Io(e))
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                let _ = socket.flush();
                if last_message.elapsed() > SILENCE_LIMIT {
                    return Ended::Lost("no messages from the server".into());
                }
            }
            Err(e) => return Ended::Lost(e.to_string()),
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn urls() {
        assert_eq!(
            super::events_url("https://n.example.org/"),
            "wss://n.example.org/v1/events"
        );
        assert_eq!(
            super::events_url("http://127.0.0.1:8080"),
            "ws://127.0.0.1:8080/v1/events"
        );
    }
}
