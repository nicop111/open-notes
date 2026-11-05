//! The LAN transport (spec/CRYPTO.md, "LAN transport"): a 19-byte preamble, then a Noise
//! `XXpsk3` handshake with the device keys and a PSK from the account key, then application
//! messages (`length ‖ kind ‖ content`) carried as a byte stream over Noise transport messages.

use std::io::{Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

use opennotes_sync::lan::{
    self, LanMessage, MAX_MESSAGE_BYTES, NOISE_PATTERN, PREAMBLE_LEN, preamble, read_preamble,
};
use zeroize::Zeroizing;

use crate::{Result, SyncError};

/// Largest Noise message and the plaintext that fits into one (16 bytes tag).
const NOISE_MAX: usize = 65535;
const CHUNK: usize = NOISE_MAX - 16;
const KIND_JSON: u8 = 0;
const KIND_BINARY: u8 = 1;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

fn net(e: impl std::fmt::Display) -> SyncError {
    SyncError::Network(e.to_string())
}

fn noise(e: snow::Error) -> SyncError {
    SyncError::Network(format!("LAN handshake: {e}"))
}

/// A received application message.
#[derive(Debug)]
pub enum Incoming {
    Message(LanMessage),
    Binary(Vec<u8>),
}

struct ReadSide {
    stream: TcpStream,
    /// Decrypted bytes not yet returned as messages.
    buffer: Vec<u8>,
}

/// An established, authenticated connection. `send` may be called from any thread; `recv` from
/// one reader at a time.
pub struct Connection {
    read: Mutex<ReadSide>,
    write: Mutex<TcpStream>,
    noise: Mutex<snow::TransportState>,
    remote_key: [u8; 32],
    key_version: u32,
    peer_addr: Option<SocketAddr>,
}

fn write_frame(stream: &mut TcpStream, frame: &[u8]) -> Result<()> {
    let len = u16::try_from(frame.len()).map_err(|_| net("frame too large"))?;
    stream.write_all(&len.to_be_bytes()).map_err(net)?;
    stream.write_all(frame).map_err(net)
}

fn read_frame(stream: &mut TcpStream) -> Result<Vec<u8>> {
    let mut len = [0u8; 2];
    stream.read_exact(&mut len).map_err(net)?;
    let mut frame = vec![0u8; u16::from_be_bytes(len) as usize];
    stream.read_exact(&mut frame).map_err(net)?;
    Ok(frame)
}

fn builder<'a>(
    private_key: &'a [u8; 32],
    psk: &'a [u8; 32],
    prologue: &'a [u8],
) -> Result<snow::Builder<'a>> {
    snow::Builder::new(NOISE_PATTERN.parse().map_err(noise)?)
        .local_private_key(private_key)
        .and_then(|b| b.psk(3, psk))
        .and_then(|b| b.prologue(prologue))
        .map_err(noise)
}

fn remote_key(state: &snow::HandshakeState) -> Result<[u8; 32]> {
    state
        .get_remote_static()
        .and_then(|k| k.try_into().ok())
        .ok_or_else(|| net("the other device sent no key"))
}

impl Connection {
    /// Connects to a host or client at `addr` with key version `key_version` (whose PSK is
    /// `psk`), authenticating with `private_key` (the device key).
    pub fn connect(
        addr: SocketAddr,
        private_key: &[u8; 32],
        key_version: u32,
        psk: &[u8; 32],
    ) -> Result<Connection> {
        let mut stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT).map_err(net)?;
        stream.set_nodelay(true).map_err(net)?;
        stream
            .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(net)?;
        let prologue = preamble(key_version);
        stream.write_all(&prologue).map_err(net)?;
        let mut state = builder(private_key, psk, &prologue)?
            .build_initiator()
            .map_err(noise)?;
        let mut buf = vec![0u8; NOISE_MAX];
        // -> e
        let n = state.write_message(&[], &mut buf).map_err(noise)?;
        write_frame(&mut stream, &buf[..n])?;
        // <- e, ee, s, es
        let frame = read_frame(&mut stream)?;
        state.read_message(&frame, &mut buf).map_err(noise)?;
        // -> s, se, psk
        let n = state.write_message(&[], &mut buf).map_err(noise)?;
        write_frame(&mut stream, &buf[..n])?;
        let remote = remote_key(&state)?;
        Connection::finish(stream, state, remote, key_version)
    }

    /// Answers a connection that `accept()` returned. `psk_for` gives the PSK of the key version
    /// the other side announced, `None` to refuse it.
    pub fn accept(
        mut stream: TcpStream,
        private_key: &[u8; 32],
        psk_for: impl FnOnce(u32) -> Option<Zeroizing<[u8; 32]>>,
    ) -> Result<Connection> {
        stream.set_nodelay(true).map_err(net)?;
        stream
            .set_read_timeout(Some(HANDSHAKE_TIMEOUT))
            .map_err(net)?;
        let mut prologue = [0u8; PREAMBLE_LEN];
        stream.read_exact(&mut prologue).map_err(net)?;
        let key_version =
            read_preamble(&prologue).ok_or_else(|| net("not an Open Notes connection"))?;
        let psk = psk_for(key_version)
            .ok_or_else(|| net(format!("unknown key version {key_version}")))?;
        let mut state = builder(private_key, &psk, &prologue)?
            .build_responder()
            .map_err(noise)?;
        let mut buf = vec![0u8; NOISE_MAX];
        let frame = read_frame(&mut stream)?;
        state.read_message(&frame, &mut buf).map_err(noise)?;
        let n = state.write_message(&[], &mut buf).map_err(noise)?;
        write_frame(&mut stream, &buf[..n])?;
        // A wrong PSK (not in the group) fails here.
        let frame = read_frame(&mut stream)?;
        state.read_message(&frame, &mut buf).map_err(noise)?;
        let remote = remote_key(&state)?;
        Connection::finish(stream, state, remote, key_version)
    }

    fn finish(
        stream: TcpStream,
        state: snow::HandshakeState,
        remote_key: [u8; 32],
        key_version: u32,
    ) -> Result<Connection> {
        stream.set_read_timeout(None).map_err(net)?;
        let peer_addr = stream.peer_addr().ok();
        let write = stream.try_clone().map_err(net)?;
        Ok(Connection {
            read: Mutex::new(ReadSide {
                stream,
                buffer: Vec::new(),
            }),
            write: Mutex::new(write),
            noise: Mutex::new(state.into_transport_mode().map_err(noise)?),
            remote_key,
            key_version,
            peer_addr,
        })
    }

    /// The other device's public key (authenticated by the handshake).
    pub fn remote_key(&self) -> &[u8; 32] {
        &self.remote_key
    }

    pub fn key_version(&self) -> u32 {
        self.key_version
    }

    pub fn peer_addr(&self) -> Option<SocketAddr> {
        self.peer_addr
    }

    /// Sends one JSON message, followed by `binary` in chunks of 1 MiB (blobs). The whole
    /// sequence goes out without other messages in between.
    pub fn send(&self, message: &LanMessage, binary: Option<&[u8]>) -> Result<()> {
        let mut stream = self.write.lock().expect("not poisoned");
        let mut buf = vec![0u8; NOISE_MAX];
        let mut put = |stream: &mut TcpStream, kind: u8, content: &[u8]| -> Result<()> {
            let len = u32::try_from(content.len()).map_err(|_| net("message too large"))?;
            let mut plain = Vec::with_capacity(content.len() + 5);
            plain.extend_from_slice(&len.to_be_bytes());
            plain.push(kind);
            plain.extend_from_slice(content);
            for chunk in plain.chunks(CHUNK) {
                let n = self
                    .noise
                    .lock()
                    .expect("not poisoned")
                    .write_message(chunk, &mut buf)
                    .map_err(noise)?;
                write_frame(stream, &buf[..n])?;
            }
            Ok(())
        };
        put(&mut stream, KIND_JSON, &message.to_bytes())?;
        if let Some(bytes) = binary {
            for chunk in bytes.chunks(lan::BLOB_CHUNK_BYTES) {
                put(&mut stream, KIND_BINARY, chunk)?;
            }
        }
        stream.flush().map_err(net)
    }

    /// Blocks until the next message arrives (or the connection ends: `Network` error).
    pub fn recv(&self) -> Result<Incoming> {
        let mut side = self.read.lock().expect("not poisoned");
        let mut buf = vec![0u8; NOISE_MAX];
        loop {
            if side.buffer.len() >= 5 {
                let len =
                    u32::from_be_bytes(side.buffer[..4].try_into().expect("4 bytes")) as usize;
                if len > MAX_MESSAGE_BYTES + 1024 {
                    return Err(net("message too large"));
                }
                if side.buffer.len() >= len + 5 {
                    let kind = side.buffer[4];
                    let content: Vec<u8> = side.buffer.drain(..len + 5).skip(5).collect();
                    return match kind {
                        KIND_JSON => Ok(Incoming::Message(LanMessage::from_bytes(&content)?)),
                        KIND_BINARY => Ok(Incoming::Binary(content)),
                        _ => continue,
                    };
                }
            }
            let frame = read_frame(&mut side.stream)?;
            let n = self
                .noise
                .lock()
                .expect("not poisoned")
                .read_message(&frame, &mut buf)
                .map_err(noise)?;
            side.buffer.extend_from_slice(&buf[..n]);
        }
    }

    /// Reads the binary messages after a header announcing `size` bytes.
    pub fn recv_binary(&self, size: u64) -> Result<Vec<u8>> {
        let size = usize::try_from(size).map_err(|_| net("blob too large"))?;
        let mut bytes = Vec::with_capacity(size.min(MAX_MESSAGE_BYTES));
        while bytes.len() < size {
            match self.recv()? {
                Incoming::Binary(chunk) => bytes.extend_from_slice(&chunk),
                Incoming::Message(_) => return Err(net("blob interrupted")),
            }
        }
        if bytes.len() != size {
            return Err(net("blob has the wrong size"));
        }
        Ok(bytes)
    }

    /// Ends the connection; a thread blocked in `recv` returns with an error.
    pub fn close(&self) {
        if let Ok(stream) = self.write.lock() {
            let _ = stream.shutdown(Shutdown::Both);
        }
    }
}
