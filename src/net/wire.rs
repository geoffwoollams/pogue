//! The encrypted connection between two Pogues: TCP, a short plain greeting ("POGUE-NET" and the wire version),
//! then a Noise XX handshake (Curve25519, ChaCha20-Poly1305, BLAKE2s) in which each side proves it holds its identity
//! key, and from then on only encrypted frames.
//!
//! A frame on the wire is its length (2 bytes, big-endian) and a Noise message of at most 65535 bytes. Inside, a frame
//! is a kind (1 byte), flags (1 byte) and its payload:
//!
//! - JSON: part of a message (flags bit 0: more parts follow). A message is read whole only up to the size the reader
//!   allows for what it expects next: an offer is small, a file list larger.
//! - DATA: a piece of a file's contents (flags bit 0: compressed with zstd).
//!
//! Nothing is read from the other side but what fits the frame being read: no length in a message makes the reader
//! keep more than the limit it set.
use super::identity::Identity;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::io::{ErrorKind, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

pub const NOISE: &str = "Noise_XX_25519_ChaChaPoly_BLAKE2s";
/// The greeting: "POGUE-NET" and the wire format's version (the frames, not what's said in them: that's the
/// protocol version in Hello, which both sides tell each other once encrypted).
pub const MAGIC: &[u8; 10] = b"POGUE-NET\x01";
const MAX_FRAME: usize = 65535;
const TAG: usize = 16;
/// The most a frame can carry: a Noise message less its tag, less the kind and flags.
pub const MAX_PAYLOAD: usize = MAX_FRAME - TAG - 2;

const KIND_JSON: u8 = 1;
const KIND_DATA: u8 = 2;

pub enum Frame {
    /// A whole JSON message.
    Json(Vec<u8>),
    /// File contents, and whether they are compressed.
    Data { compressed: bool, bytes: Vec<u8> },
}

pub struct Channel {
    stream: TcpStream,
    noise: snow::TransportState,
    /// The other side's identity key, as it proved in the handshake.
    pub remote: [u8; 32],
    /// The handshake's hash: what pairing ties its code to, so a code typed into one connection can't be used on another.
    pub hash: Vec<u8>,
    out: Vec<u8>,
    inb: Vec<u8>,
    plain: Vec<u8>,
    patience: Duration,
    /// The next messages have to be there by then.
    until: Option<Instant>,
}

fn io(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn write_frame(s: &mut TcpStream, b: &[u8]) -> Result<(), String> {
    let len = u16::try_from(b.len()).map_err(|_| "frame too big".to_string())?;
    let mut buf = Vec::with_capacity(2 + b.len());
    buf.extend_from_slice(&len.to_be_bytes());
    buf.extend_from_slice(b);
    s.write_all(&buf).map_err(io)
}

/// How long the other side is waited for.
struct Wait<'a> {
    /// Until something comes.
    each: Duration,
    /// For all of what is read, however slowly it trickles in.
    until: Option<Instant>,
    stop: Option<&'a dyn Fn() -> bool>,
}

impl Wait<'_> {
    fn read(&self, s: &mut TcpStream, mut buf: &mut [u8]) -> Result<(), String> {
        let slice = if self.stop.is_some() { Duration::from_millis(250) } else { self.each };
        let mut heard = Instant::now();
        while !buf.is_empty() {
            let left = self.until.map(|u| u.saturating_duration_since(Instant::now()));
            if left.is_some_and(|l| l.is_zero()) || heard.elapsed() >= self.each {
                return Err("it took too long".into());
            }
            if self.stop.is_some_and(|stop| stop()) {
                return Err("stopped".into());
            }
            s.set_read_timeout(Some(left.map_or(slice, |l| l.min(slice)).max(Duration::from_millis(1)))).map_err(io)?;
            match s.read(buf) {
                Ok(0) => return Err("the connection ended".into()),
                Ok(n) => {
                    buf = &mut buf[n..];
                    heard = Instant::now();
                }
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
                Err(e) => return Err(io(e)),
            }
        }
        Ok(())
    }

    fn frame(&self, s: &mut TcpStream, buf: &mut Vec<u8>) -> Result<(), String> {
        let mut len = [0u8; 2];
        self.read(s, &mut len)?;
        buf.resize(u16::from_be_bytes(len) as usize, 0);
        self.read(s, buf)
    }
}

/// Each side's greeting, before anything else: a stranger that isn't a Pogue gets nothing more.
fn greet(s: &mut TcpStream, wait: &Wait) -> Result<(), String> {
    s.write_all(MAGIC).map_err(io)?;
    let mut theirs = [0u8; 10];
    wait.read(s, &mut theirs)?;
    if &theirs[..9] != &MAGIC[..9] {
        return Err("not a Pogue".into());
    }
    if theirs[9] != MAGIC[9] {
        return Err(t!("The other computer's Pogue is too new for this one: update Pogue").into());
    }
    Ok(())
}

fn builder(id: &Identity) -> Result<snow::Builder<'_>, String> {
    snow::Builder::new(NOISE.parse().map_err(|e| format!("{e:?}"))?)
        .prologue(super::ways().prologue).map_err(io)?
        .local_private_key(&id.private).map_err(io)
}

impl Channel {
    /// Connect as the one sending (Noise's initiator).
    pub fn connect(addr: std::net::SocketAddr, id: &Identity, timeout: Duration) -> Result<Channel, String> {
        let mut s = TcpStream::connect_timeout(&addr, timeout).map_err(io)?;
        let wait = Wait { each: timeout, until: Some(Instant::now() + timeout), stop: None };
        s.set_write_timeout(Some(timeout)).map_err(io)?;
        let _ = s.set_nodelay(true);
        greet(&mut s, &wait)?;
        let mut hs = builder(id)?.build_initiator().map_err(io)?;
        let mut buf = vec![0u8; MAX_FRAME];
        let mut msg = Vec::new();
        // -> e
        let n = hs.write_message(&[], &mut buf).map_err(io)?;
        write_frame(&mut s, &buf[..n])?;
        // <- e, ee, s, es
        wait.frame(&mut s, &mut msg)?;
        hs.read_message(&msg, &mut buf).map_err(io)?;
        // -> s, se
        let n = hs.write_message(&[], &mut buf).map_err(io)?;
        write_frame(&mut s, &buf[..n])?;
        Self::finish(s, hs, timeout)
    }

    /// Answer a connection (Noise's responder).
    pub fn accept(mut s: TcpStream, id: &Identity, timeout: Duration) -> Result<Channel, String> {
        let wait = Wait { each: timeout, until: Some(Instant::now() + timeout), stop: None };
        s.set_write_timeout(Some(timeout)).map_err(io)?;
        let _ = s.set_nodelay(true);
        greet(&mut s, &wait)?;
        let mut hs = builder(id)?.build_responder().map_err(io)?;
        let mut buf = vec![0u8; MAX_FRAME];
        let mut msg = Vec::new();
        wait.frame(&mut s, &mut msg)?;
        hs.read_message(&msg, &mut buf).map_err(io)?;
        let n = hs.write_message(&[], &mut buf).map_err(io)?;
        write_frame(&mut s, &buf[..n])?;
        wait.frame(&mut s, &mut msg)?;
        hs.read_message(&msg, &mut buf).map_err(io)?;
        Self::finish(s, hs, timeout)
    }

    fn finish(stream: TcpStream, hs: snow::HandshakeState, patience: Duration) -> Result<Channel, String> {
        let hash = hs.get_handshake_hash().to_vec();
        let mut remote = [0u8; 32];
        let r = hs.get_remote_static().ok_or("no key from the other side")?;
        if r.len() != 32 {
            return Err("a key of the wrong size".into());
        }
        remote.copy_from_slice(r);
        let noise = hs.into_transport_mode().map_err(io)?;
        Ok(Channel { stream, noise, remote, hash, out: vec![0u8; MAX_FRAME], inb: Vec::new(), plain: vec![0u8; MAX_FRAME], patience, until: None })
    }

    pub fn set_timeout(&mut self, t: Duration) {
        self.patience = t;
        let _ = self.stream.set_write_timeout(Some(t));
    }

    /// What is read from now on has to be there within this time, all of it (None: each piece within the timeout).
    pub fn all_within(&mut self, t: Option<Duration>) {
        self.until = t.map(|t| Instant::now() + t);
    }

    pub fn peer_addr(&self) -> Option<std::net::SocketAddr> {
        self.stream.peer_addr().ok()
    }

    fn send_frame(&mut self, kind: u8, flags: u8, payload: &[u8]) -> Result<(), String> {
        debug_assert!(payload.len() <= MAX_PAYLOAD);
        let mut p = Vec::with_capacity(2 + payload.len());
        p.push(kind);
        p.push(flags);
        p.extend_from_slice(payload);
        let n = self.noise.write_message(&p, &mut self.out).map_err(io)?;
        let len = (n as u16).to_be_bytes();
        // one write: the length and the frame together
        let mut w = Vec::with_capacity(2 + n);
        w.extend_from_slice(&len);
        w.extend_from_slice(&self.out[..n]);
        self.stream.write_all(&w).map_err(io)
    }

    pub fn send_json<T: Serialize>(&mut self, msg: &T) -> Result<(), String> {
        let b = serde_json::to_vec(msg).map_err(io)?;
        let parts: Vec<&[u8]> = if b.is_empty() { vec![&b[..]] } else { b.chunks(MAX_PAYLOAD).collect() };
        let last = parts.len() - 1;
        for (i, part) in parts.into_iter().enumerate() {
            self.send_frame(KIND_JSON, (i != last) as u8, part)?;
        }
        Ok(())
    }

    /// File contents: at most MAX_PAYLOAD bytes.
    pub fn send_data(&mut self, bytes: &[u8], compressed: bool) -> Result<(), String> {
        self.send_frame(KIND_DATA, compressed as u8, bytes)
    }

    /// One frame, decrypted: its kind, flags and payload (in self.plain).
    fn recv_frame(&mut self, stop: Option<&dyn Fn() -> bool>) -> Result<(u8, u8, usize), String> {
        Wait { each: self.patience, until: self.until, stop }.frame(&mut self.stream, &mut self.inb)?;
        let n = self.noise.read_message(&self.inb, &mut self.plain).map_err(|_| "a frame that doesn't decrypt".to_string())?;
        if n < 2 {
            return Err("an empty frame".into());
        }
        Ok((self.plain[0], self.plain[1], n))
    }

    /// The next message: a whole JSON message no bigger than `limit`, or a piece of a file.
    pub fn recv(&mut self, limit: usize) -> Result<Frame, String> {
        self.recv_unless(limit, None)
    }

    /// The same, given up once `stop` says so.
    pub fn recv_unless(&mut self, limit: usize, stop: Option<&dyn Fn() -> bool>) -> Result<Frame, String> {
        let mut json: Vec<u8> = Vec::new();
        loop {
            let (kind, flags, n) = self.recv_frame(stop)?;
            match kind {
                KIND_JSON => {
                    // (a part with nothing in it leads nowhere)
                    if json.len() + n - 2 > limit || n == 2 && flags & 1 != 0 {
                        return Err(t!("The other computer sent something it shouldn't have").into());
                    }
                    json.extend_from_slice(&self.plain[2..n]);
                    if flags & 1 == 0 {
                        return Ok(Frame::Json(json));
                    }
                }
                KIND_DATA if json.is_empty() => {
                    return Ok(Frame::Data { compressed: flags & 1 != 0, bytes: self.plain[2..n].to_vec() });
                }
                _ => return Err(t!("The other computer sent something it shouldn't have").into()),
            }
        }
    }

    /// The next message, which must be JSON of this type.
    pub fn recv_json<T: DeserializeOwned>(&mut self, limit: usize) -> Result<T, String> {
        match self.recv(limit)? {
            Frame::Json(b) => serde_json::from_slice(&b).map_err(|_| t!("The other computer sent something it shouldn't have").into()),
            Frame::Data { .. } => Err("file contents where a message was expected".into()),
        }
    }

}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn ids() -> (Identity, Identity) {
        let mk = || {
            let kp = snow::Builder::new(NOISE.parse().unwrap()).generate_keypair().unwrap();
            let mut i = Identity { private: [0; 32], public: [0; 32] };
            i.private.copy_from_slice(&kp.private);
            i.public.copy_from_slice(&kp.public);
            i
        };
        (mk(), mk())
    }

    #[test]
    fn talks_encrypted_and_knows_who() {
        let (a, b) = ids();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let bpub = b.public;
        let apub = a.public;
        let t = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            let mut c = Channel::accept(s, &b, Duration::from_secs(5)).unwrap();
            assert_eq!(c.remote, apub);
            let m: serde_json::Value = c.recv_json(1 << 20).unwrap();
            assert_eq!(m["hello"], "x".repeat(200_000));
            match c.recv(10).unwrap() {
                Frame::Data { compressed, bytes } => assert!(compressed && bytes == b"abc"),
                _ => panic!(),
            }
            // too big for what's allowed
            assert!(c.recv_json::<serde_json::Value>(1000).is_err());
            c.hash.clone()
        });
        let mut c = Channel::connect(addr, &a, Duration::from_secs(5)).unwrap();
        assert_eq!(c.remote, bpub);
        c.send_json(&serde_json::json!({"hello": "x".repeat(200_000)})).unwrap();
        c.send_data(b"abc", true).unwrap();
        c.send_json(&serde_json::json!({"big": "y".repeat(5000)})).unwrap();
        let h = t.join().unwrap();
        assert_eq!(h, c.hash);
    }

    #[test]
    fn strangers_are_turned_away() {
        let (_, b) = ids();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let t = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            Channel::accept(s, &b, Duration::from_secs(5)).err()
        });
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
        assert!(t.join().unwrap().is_some());
    }
}
