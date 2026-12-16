//! An RTMP publisher: the handshake, the chunk stream both ways, and the
//! commands that start publishing (connect, releaseStream, FCPublish,
//! createStream, publish). Over TCP for `rtmp://`, or TLS for `rtmps://`.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use thiserror::Error;

use crate::amf0::{Amf, AmfError};

/// The chunk size this client sends with (servers accept up to 65536).
const CHUNK_SIZE: usize = 4096;
const HANDSHAKE: usize = 1536;
/// How long the handshake and each command may take.
const ANSWER_WAIT: Duration = Duration::from_secs(10);
/// How long a write may block before the connection counts as lost.
const WRITE_WAIT: Duration = Duration::from_secs(10);

// Message types.
const SET_CHUNK_SIZE: u8 = 1;
const ACK: u8 = 3;
const USER_CONTROL: u8 = 4;
const WINDOW_ACK_SIZE: u8 = 5;
const AUDIO: u8 = 8;
const VIDEO: u8 = 9;
const DATA_AMF0: u8 = 18;
const COMMAND_AMF0: u8 = 20;

// Chunk streams this client writes on.
const CSID_CONTROL: u32 = 2;
const CSID_COMMAND: u32 = 3;
const CSID_AUDIO: u32 = 4;
const CSID_VIDEO: u32 = 6;

#[derive(Debug, Error)]
pub enum RtmpError {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("not an RTMP address: {0}")]
    Url(String),
    #[error("TLS: {0}")]
    Tls(String),
    #[error("the server sent bad data: {0}")]
    Protocol(String),
    #[error("the server refused: {0}")]
    Refused(String),
    #[error("the server did not answer in time")]
    Timeout,
    #[error("the server closed the connection")]
    Closed,
}

impl From<AmfError> for RtmpError {
    fn from(e: AmfError) -> Self {
        Self::Protocol(e.to_string())
    }
}

/// A server address: `rtmp://host[:port]/app[/…]` or `rtmps://…`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RtmpUrl {
    pub tls: bool,
    pub host: String,
    pub port: u16,
    pub app: String,
    /// The address as the server knows itself (`connect`'s tcUrl).
    pub tc_url: String,
}

impl RtmpUrl {
    pub fn parse(server: &str) -> Result<Self, RtmpError> {
        let server = server.trim().trim_end_matches('/');
        let bad = || RtmpError::Url(server.to_owned());
        let (tls, rest) = if let Some(rest) = server.strip_prefix("rtmps://") {
            (true, rest)
        } else if let Some(rest) = server.strip_prefix("rtmp://") {
            (false, rest)
        } else {
            return Err(bad());
        };
        let (authority, app) = rest.split_once('/').ok_or_else(bad)?;
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host, port.parse().map_err(|_| bad())?),
            None => (authority, if tls { 443 } else { 1935 }),
        };
        if host.is_empty() || app.is_empty() {
            return Err(bad());
        }
        Ok(Self {
            tls,
            host: host.to_owned(),
            port,
            app: app.to_owned(),
            tc_url: server.to_owned(),
        })
    }
}

/// A connection to a server: TCP, or TLS over TCP.
pub trait Transport: Read + Write + Send {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()>;
}

impl Transport for TcpStream {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, timeout)
    }
}

impl Transport for rustls::StreamOwned<rustls::ClientConnection, TcpStream> {
    fn set_read_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.sock.set_read_timeout(timeout)
    }
}

/// Opens a connection to the server (TLS checked against the Mac's trust
/// store for `rtmps://`).
pub fn open(url: &RtmpUrl, timeout: Duration) -> Result<Box<dyn Transport>, RtmpError> {
    let address = (url.host.as_str(), url.port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| RtmpError::Url(format!("{} has no address", url.host)))?;
    let tcp = TcpStream::connect_timeout(&address, timeout)?;
    tcp.set_nodelay(true)?;
    tcp.set_write_timeout(Some(WRITE_WAIT))?;
    if !url.tls {
        return Ok(Box::new(tcp));
    }
    use rustls_platform_verifier::ConfigVerifierExt as _;
    let config = rustls::ClientConfig::with_platform_verifier()
        .map_err(|e| RtmpError::Tls(e.to_string()))?;
    let name = rustls::pki_types::ServerName::try_from(url.host.clone())
        .map_err(|e| RtmpError::Tls(e.to_string()))?;
    let connection = rustls::ClientConnection::new(Arc::new(config), name)
        .map_err(|e| RtmpError::Tls(e.to_string()))?;
    Ok(Box::new(rustls::StreamOwned::new(connection, tcp)))
}

/// A whole RTMP message.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub kind: u8,
    pub stream: u32,
    pub timestamp: u32,
    pub payload: Vec<u8>,
}

/// Writes messages as chunks.
pub struct ChunkWriter {
    pub chunk_size: usize,
}

impl ChunkWriter {
    /// Appends `payload` as one message on chunk stream `csid` (2–63): a
    /// full header, then continuation chunks.
    pub fn write(&self, out: &mut Vec<u8>, csid: u32, message: &Message) {
        let csid = csid.clamp(2, 63) as u8;
        let extended = message.timestamp >= 0xFF_FFFF;
        let stamp = if extended {
            0xFF_FFFF
        } else {
            message.timestamp
        };
        out.push(csid);
        out.extend_from_slice(&stamp.to_be_bytes()[1..]);
        out.extend_from_slice(&(message.payload.len() as u32).to_be_bytes()[1..]);
        out.push(message.kind);
        out.extend_from_slice(&message.stream.to_le_bytes());
        if extended {
            out.extend_from_slice(&message.timestamp.to_be_bytes());
        }
        for (i, piece) in message.payload.chunks(self.chunk_size.max(1)).enumerate() {
            if i > 0 {
                out.push(0xC0 | csid);
                if extended {
                    out.extend_from_slice(&message.timestamp.to_be_bytes());
                }
            }
            out.extend_from_slice(piece);
        }
    }
}

/// A message being put together from chunks on one chunk stream.
#[derive(Default)]
struct Partial {
    timestamp: u32,
    delta: u32,
    length: usize,
    kind: u8,
    stream: u32,
    extended: bool,
    body: Vec<u8>,
}

/// Reads chunks into messages, from bytes as they arrive (a chunk is taken
/// only once all of it is there).
#[derive(Default)]
pub struct ChunkReader {
    pub chunk_size: usize,
    pending: Vec<u8>,
    streams: HashMap<u32, Partial>,
}

impl ChunkReader {
    pub fn new() -> Self {
        Self {
            chunk_size: 128,
            ..Self::default()
        }
    }

    /// Takes `bytes` and returns the messages they complete. A Set Chunk
    /// Size message changes the size at once (and is returned too).
    pub fn feed(&mut self, bytes: &[u8]) -> Result<Vec<Message>, RtmpError> {
        self.pending.extend_from_slice(bytes);
        let mut messages = Vec::new();
        while let Some((used, message)) = self.chunk()? {
            self.pending.drain(..used);
            if let Some(message) = message {
                if message.kind == SET_CHUNK_SIZE && message.payload.len() >= 4 {
                    let size = u32::from_be_bytes(four(&message.payload)) & 0x7FFF_FFFF;
                    self.chunk_size = (size as usize).max(1);
                }
                messages.push(message);
            }
        }
        Ok(messages)
    }

    /// The next chunk, if all of it has arrived: the bytes it took and the
    /// message it completed.
    fn chunk(&mut self) -> Result<Option<(usize, Option<Message>)>, RtmpError> {
        let data = &self.pending;
        let Some(&first) = data.first() else {
            return Ok(None);
        };
        let format = first >> 6;
        let (csid, mut at) = match first & 0x3F {
            0 => match data.get(1) {
                Some(b) => (64 + u32::from(*b), 2),
                None => return Ok(None),
            },
            1 => match (data.get(1), data.get(2)) {
                (Some(a), Some(b)) => (64 + u32::from(*a) + u32::from(*b) * 256, 3),
                _ => return Ok(None),
            },
            n => (u32::from(n), 1),
        };
        let header = [11, 7, 3, 0][usize::from(format)];
        if data.len() < at + header {
            return Ok(None);
        }
        let h = &data[at..at + header];
        let partial = self.streams.entry(csid).or_default();
        let starting = partial.body.is_empty();
        let mut stamp = None;
        if format <= 2 {
            stamp = Some(u32::from_be_bytes([0, h[0], h[1], h[2]]));
        }
        if format <= 1 {
            partial.length = u32::from_be_bytes([0, h[3], h[4], h[5]]) as usize;
            partial.kind = h[6];
        }
        if format == 0 {
            partial.stream = u32::from_le_bytes([h[7], h[8], h[9], h[10]]);
        }
        at += header;
        let extended = match stamp {
            Some(s) => s == 0xFF_FFFF,
            None => partial.extended,
        };
        let mut value = stamp.unwrap_or(partial.delta);
        if extended {
            if data.len() < at + 4 {
                return Ok(None);
            }
            value = u32::from_be_bytes(four(&data[at..]));
            at += 4;
        }
        let want = (partial.length - partial.body.len()).min(self.chunk_size);
        if data.len() < at + want {
            return Ok(None);
        }
        // Only now is the chunk taken: update the stream's state.
        partial.extended = extended;
        if starting {
            match format {
                0 => {
                    partial.timestamp = value;
                    partial.delta = 0;
                }
                1 | 2 => {
                    partial.delta = value;
                    partial.timestamp = partial.timestamp.wrapping_add(value);
                }
                _ => partial.timestamp = partial.timestamp.wrapping_add(partial.delta),
            }
        }
        partial.body.extend_from_slice(&data[at..at + want]);
        at += want;
        let message = (partial.body.len() >= partial.length).then(|| Message {
            kind: partial.kind,
            stream: partial.stream,
            timestamp: partial.timestamp,
            payload: std::mem::take(&mut partial.body),
        });
        Ok(Some((at, message)))
    }
}

fn four(bytes: &[u8]) -> [u8; 4] {
    [bytes[0], bytes[1], bytes[2], bytes[3]]
}

/// An AMF0 command message's values.
pub fn command(values: &[Amf]) -> Vec<u8> {
    let mut out = Vec::new();
    for value in values {
        value.encode(&mut out);
    }
    out
}

/// A connection that publishes one stream.
pub struct Publisher {
    conn: Box<dyn Transport>,
    writer: ChunkWriter,
    reader: ChunkReader,
    stream: u32,
    out: Vec<u8>,
    received: u64,
    acked: u64,
    window: u64,
    /// Bytes written since the start.
    pub sent: u64,
}

impl Publisher {
    /// Connects to `server` and starts publishing `key`.
    pub fn start(server: &str, key: &str) -> Result<Self, RtmpError> {
        let url = RtmpUrl::parse(server)?;
        let conn = open(&url, ANSWER_WAIT)?;
        Self::over(conn, &url, key)
    }

    /// Starts publishing `key` over an open connection.
    pub fn over(mut conn: Box<dyn Transport>, url: &RtmpUrl, key: &str) -> Result<Self, RtmpError> {
        conn.set_read_timeout(Some(ANSWER_WAIT))?;
        handshake(&mut conn)?;
        let mut publisher = Self {
            conn,
            writer: ChunkWriter {
                chunk_size: CHUNK_SIZE,
            },
            reader: ChunkReader::new(),
            stream: 0,
            out: Vec::new(),
            received: 0,
            acked: 0,
            window: 2_500_000,
            sent: 0,
        };
        // Our chunk size, then connect, written with the old size.
        let size = Message {
            kind: SET_CHUNK_SIZE,
            stream: 0,
            timestamp: 0,
            payload: (CHUNK_SIZE as u32).to_be_bytes().to_vec(),
        };
        ChunkWriter { chunk_size: 128 }.write(&mut publisher.out, CSID_CONTROL, &size);
        publisher.call(
            1.0,
            "connect",
            Amf::Object(vec![
                ("app".into(), Amf::str(&url.app)),
                ("type".into(), Amf::str("nonprivate")),
                ("flashVer".into(), Amf::str("FMLE/3.0 (compatible; ProBS)")),
                ("tcUrl".into(), Amf::str(&url.tc_url)),
            ]),
            &[],
        )?;
        publisher.answer(1.0)?;
        publisher.call(2.0, "releaseStream", Amf::Null, &[Amf::str(key)])?;
        publisher.call(3.0, "FCPublish", Amf::Null, &[Amf::str(key)])?;
        publisher.call(4.0, "createStream", Amf::Null, &[])?;
        let created = publisher.answer(4.0)?;
        let stream = created
            .get(3)
            .and_then(Amf::as_number)
            .ok_or_else(|| RtmpError::Protocol("createStream gave no stream".into()))?;
        publisher.stream = stream as u32;
        let publish = Message {
            kind: COMMAND_AMF0,
            stream: publisher.stream,
            timestamp: 0,
            payload: command(&[
                Amf::str("publish"),
                Amf::Number(5.0),
                Amf::Null,
                Amf::str(key),
                Amf::str("live"),
            ]),
        };
        publisher.send(CSID_COMMAND, &publish)?;
        publisher.status("NetStream.Publish.Start")?;
        // From here on, reading only picks up what has arrived.
        publisher
            .conn
            .set_read_timeout(Some(Duration::from_millis(1)))?;
        Ok(publisher)
    }

    fn call(&mut self, txn: f64, name: &str, object: Amf, args: &[Amf]) -> Result<(), RtmpError> {
        let mut values = vec![Amf::str(name), Amf::Number(txn), object];
        values.extend_from_slice(args);
        let message = Message {
            kind: COMMAND_AMF0,
            stream: 0,
            timestamp: 0,
            payload: command(&values),
        };
        self.send(CSID_COMMAND, &message)
    }

    fn send(&mut self, csid: u32, message: &Message) -> Result<(), RtmpError> {
        self.writer.write(&mut self.out, csid, message);
        self.conn.write_all(&self.out)?;
        self.conn.flush()?;
        self.sent += self.out.len() as u64;
        self.out.clear();
        Ok(())
    }

    /// Waits for the `_result` of transaction `txn` (an `_error` refuses).
    fn answer(&mut self, txn: f64) -> Result<Vec<Amf>, RtmpError> {
        let deadline = Instant::now() + ANSWER_WAIT;
        loop {
            for message in self.read_some(deadline)? {
                if message.kind != COMMAND_AMF0 {
                    continue;
                }
                let values = Amf::decode_all(&message.payload)?;
                let name = values.first().and_then(Amf::as_str).unwrap_or_default();
                let id = values.get(1).and_then(Amf::as_number);
                match name {
                    "_result" if id == Some(txn) => return Ok(values),
                    "_error" if id == Some(txn) => {
                        return Err(RtmpError::Refused(describe(&values)));
                    }
                    _ => {}
                }
            }
        }
    }

    /// Waits for `onStatus` with `code`; another error status refuses.
    fn status(&mut self, code: &str) -> Result<(), RtmpError> {
        let deadline = Instant::now() + ANSWER_WAIT;
        loop {
            for message in self.read_some(deadline)? {
                if message.kind != COMMAND_AMF0 {
                    continue;
                }
                let values = Amf::decode_all(&message.payload)?;
                if values.first().and_then(Amf::as_str) != Some("onStatus") {
                    continue;
                }
                let info = values.get(3);
                let got = info.and_then(|i| i.get("code")).and_then(Amf::as_str);
                let level = info.and_then(|i| i.get("level")).and_then(Amf::as_str);
                if got == Some(code) {
                    return Ok(());
                }
                if level == Some("error") {
                    return Err(RtmpError::Refused(describe(&values)));
                }
            }
        }
    }

    /// Reads until at least one message arrives (or the deadline).
    fn read_some(&mut self, deadline: Instant) -> Result<Vec<Message>, RtmpError> {
        loop {
            let messages = self.receive()?;
            if !messages.is_empty() {
                return Ok(messages);
            }
            if Instant::now() >= deadline {
                return Err(RtmpError::Timeout);
            }
        }
    }

    /// Reads what has arrived (up to the read timeout), answers the
    /// protocol's housekeeping, and returns the messages.
    fn receive(&mut self) -> Result<Vec<Message>, RtmpError> {
        let mut buf = [0u8; 4096];
        let n = match self.conn.read(&mut buf) {
            Ok(0) => return Err(RtmpError::Closed),
            Ok(n) => n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Ok(Vec::new());
            }
            Err(e) => return Err(e.into()),
        };
        self.received += n as u64;
        let messages = self.reader.feed(&buf[..n])?;
        for message in &messages {
            match message.kind {
                WINDOW_ACK_SIZE if message.payload.len() >= 4 => {
                    self.window = u64::from(u32::from_be_bytes(four(&message.payload))).max(1);
                }
                // Ping request: answer with the same time.
                USER_CONTROL if message.payload.len() >= 6 && message.payload[1] == 6 => {
                    let mut payload = vec![0, 7];
                    payload.extend_from_slice(&message.payload[2..6]);
                    let pong = Message {
                        kind: USER_CONTROL,
                        stream: 0,
                        timestamp: 0,
                        payload,
                    };
                    self.send(CSID_CONTROL, &pong)?;
                }
                _ => {}
            }
        }
        if self.received - self.acked >= self.window {
            self.acked = self.received;
            let ack = Message {
                kind: ACK,
                stream: 0,
                timestamp: 0,
                payload: (self.received as u32).to_be_bytes().to_vec(),
            };
            self.send(CSID_CONTROL, &ack)?;
        }
        Ok(messages)
    }

    /// Reads what the server sent meanwhile; fails when it closed the
    /// connection or stopped the stream.
    pub fn poll(&mut self) -> Result<(), RtmpError> {
        for message in self.receive()? {
            if message.kind != COMMAND_AMF0 {
                continue;
            }
            let values = Amf::decode_all(&message.payload)?;
            let level = values
                .get(3)
                .and_then(|i| i.get("level"))
                .and_then(Amf::as_str);
            if values.first().and_then(Amf::as_str) == Some("onStatus") && level == Some("error") {
                return Err(RtmpError::Refused(describe(&values)));
            }
        }
        Ok(())
    }

    /// Ends the stream politely (FCUnpublish, deleteStream), so the
    /// service ends it at once; errors are of no interest any more.
    pub fn finish(&mut self) {
        let _ = self.call(6.0, "FCUnpublish", Amf::Null, &[]);
        let stream = f64::from(self.stream);
        let _ = self.call(7.0, "deleteStream", Amf::Null, &[Amf::Number(stream)]);
    }

    /// `@setDataFrame onMetaData` (see [`crate::flv::metadata`]).
    pub fn metadata(&mut self, body: Vec<u8>) -> Result<(), RtmpError> {
        let message = Message {
            kind: DATA_AMF0,
            stream: self.stream,
            timestamp: 0,
            payload: body,
        };
        self.send(CSID_AUDIO, &message)
    }

    pub fn video(&mut self, timestamp: u32, body: Vec<u8>) -> Result<(), RtmpError> {
        let message = Message {
            kind: VIDEO,
            stream: self.stream,
            timestamp,
            payload: body,
        };
        self.send(CSID_VIDEO, &message)
    }

    pub fn audio(&mut self, timestamp: u32, body: Vec<u8>) -> Result<(), RtmpError> {
        let message = Message {
            kind: AUDIO,
            stream: self.stream,
            timestamp,
            payload: body,
        };
        self.send(CSID_AUDIO, &message)
    }
}

/// An error status's description, for the operator.
fn describe(values: &[Amf]) -> String {
    let info = values.get(3);
    let text = |key| info.and_then(|i| i.get(key)).and_then(Amf::as_str);
    match (text("description"), text("code")) {
        (Some(d), _) if !d.is_empty() => d.to_owned(),
        (_, Some(code)) => code.to_owned(),
        _ => "no reason given".to_owned(),
    }
}

/// The simple handshake: C0 C1, S0 S1 S2, C2.
fn handshake(conn: &mut Box<dyn Transport>) -> Result<(), RtmpError> {
    let mut c0c1 = vec![0u8; 1 + HANDSHAKE];
    c0c1[0] = 3;
    // Time, then zeros (the simple scheme), then anything.
    let mut seed: u32 = 0x9E37_79B9;
    for byte in c0c1[9..].iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *byte = seed as u8;
    }
    conn.write_all(&c0c1)?;
    conn.flush()?;
    let mut s0s1s2 = vec![0u8; 1 + HANDSHAKE * 2];
    read_full(conn, &mut s0s1s2)?;
    if s0s1s2[0] != 3 {
        return Err(RtmpError::Protocol(format!("RTMP version {}", s0s1s2[0])));
    }
    conn.write_all(&s0s1s2[1..=HANDSHAKE])?;
    conn.flush()?;
    Ok(())
}

fn read_full(conn: &mut Box<dyn Transport>, buf: &mut [u8]) -> Result<(), RtmpError> {
    let mut at = 0;
    while at < buf.len() {
        match conn.read(&mut buf[at..]) {
            Ok(0) => return Err(RtmpError::Closed),
            Ok(n) => at += n,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) =>
            {
                return Err(RtmpError::Timeout);
            }
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn addresses_are_read() {
        let yt = RtmpUrl::parse("rtmp://a.rtmp.youtube.com/live2/").expect("url");
        assert_eq!(
            (yt.tls, yt.host.as_str(), yt.port, yt.app.as_str()),
            (false, "a.rtmp.youtube.com", 1935, "live2")
        );
        assert_eq!(yt.tc_url, "rtmp://a.rtmp.youtube.com/live2");
        let tls = RtmpUrl::parse("rtmps://a.rtmps.youtube.com:443/live2").expect("url");
        assert_eq!((tls.tls, tls.port), (true, 443));
        assert_eq!(
            RtmpUrl::parse("rtmp://localhost:1940/app/inst")
                .expect("url")
                .app,
            "app/inst"
        );
        assert!(RtmpUrl::parse("http://example.com/live").is_err());
        assert!(RtmpUrl::parse("rtmp://host").is_err());
        assert!(RtmpUrl::parse("rtmp://host:x/app").is_err());
    }

    #[test]
    fn chunks_go_out_and_come_back_whole() {
        let writer = ChunkWriter { chunk_size: 100 };
        let big = Message {
            kind: VIDEO,
            stream: 1,
            timestamp: 40,
            payload: (0..=255u8).cycle().take(1000).collect(),
        };
        // Past 0xFFFFFF ms (4.6 hours): the extended timestamp.
        let late = Message {
            kind: AUDIO,
            stream: 1,
            timestamp: 0x0100_0000,
            payload: vec![7; 250],
        };
        let mut bytes = Vec::new();
        writer.write(&mut bytes, CSID_VIDEO, &big);
        writer.write(&mut bytes, CSID_AUDIO, &late);
        let mut reader = ChunkReader::new();
        reader.chunk_size = 100;
        // Fed a few bytes at a time, as a network delivers them.
        let mut got = Vec::new();
        for piece in bytes.chunks(37) {
            got.extend(reader.feed(piece).expect("chunks"));
        }
        assert_eq!(got, [big, late]);
        // A Set Chunk Size message changes the reader's size.
        let mut bytes = Vec::new();
        let size = Message {
            kind: SET_CHUNK_SIZE,
            stream: 0,
            timestamp: 0,
            payload: 4096u32.to_be_bytes().to_vec(),
        };
        ChunkWriter { chunk_size: 128 }.write(&mut bytes, CSID_CONTROL, &size);
        reader.feed(&bytes).expect("chunks");
        assert_eq!(reader.chunk_size, 4096);
    }
}
