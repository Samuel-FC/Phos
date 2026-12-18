//! A small RTMP server for the tests: it answers the handshake and the
//! publishing commands, then hands over every audio, video and data
//! message it receives.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use crossbeam_channel::{Receiver, Sender};

use crate::amf0::Amf;
use crate::rtmp::{ChunkReader, ChunkWriter, Message, command};

/// What the fake server saw.
#[derive(Clone, Debug, PartialEq)]
pub enum Seen {
    /// A client connected to this app and published this key.
    Published {
        app: String,
        key: String,
    },
    Media(Message),
    /// The connection ended.
    Gone,
}

/// How the fake server treats each connection.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Accept,
    /// Refuses the key with NetStream.Publish.BadName.
    BadKey,
    /// Closes the connection after this many media messages.
    DropAfter(usize),
}

/// Starts a server on a free local port: its address and what it sees.
pub fn serve(modes: Vec<Mode>) -> (String, Receiver<Seen>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("address").port();
    let (seen, receiver) = crossbeam_channel::unbounded();
    std::thread::spawn(move || {
        let mut modes = modes.into_iter();
        let mut mode = Mode::Accept;
        for conn in listener.incoming() {
            let Ok(conn) = conn else { break };
            mode = modes.next().unwrap_or(mode);
            let seen = seen.clone();
            std::thread::spawn(move || {
                let _ = connection(conn, mode, &seen);
                let _ = seen.send(Seen::Gone);
            });
        }
    });
    (format!("rtmp://127.0.0.1:{port}/live2"), receiver)
}

fn connection(mut conn: TcpStream, mode: Mode, seen: &Sender<Seen>) -> std::io::Result<()> {
    conn.set_read_timeout(Some(Duration::from_secs(10)))?;
    let mut c0c1 = vec![0u8; 1537];
    conn.read_exact(&mut c0c1)?;
    let mut reply = vec![3u8];
    reply.extend_from_slice(&[0u8; 1536]);
    reply.extend_from_slice(&c0c1[1..]);
    conn.write_all(&reply)?;
    let mut c2 = vec![0u8; 1536];
    conn.read_exact(&mut c2)?;
    let mut reader = ChunkReader::new();
    let writer = ChunkWriter { chunk_size: 128 };
    let (mut app, mut media) = (String::new(), 0);
    let mut buf = [0u8; 8192];
    loop {
        let n = conn.read(&mut buf)?;
        if n == 0 {
            return Ok(());
        }
        let messages = reader
            .feed(&buf[..n])
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        for message in messages {
            let mut out = Vec::new();
            match message.kind {
                20 => {
                    let values = Amf::decode_all(&message.payload).unwrap_or_default();
                    let name = values.first().and_then(Amf::as_str).unwrap_or_default();
                    let txn = values.get(1).and_then(Amf::as_number).unwrap_or(0.0);
                    let answer = |values: &[Amf], out: &mut Vec<u8>| {
                        let message = Message {
                            kind: 20,
                            stream: 0,
                            timestamp: 0,
                            payload: command(values),
                        };
                        writer.write(out, 3, &message);
                    };
                    match name {
                        "connect" => {
                            app = values
                                .get(2)
                                .and_then(|o| o.get("app"))
                                .and_then(Amf::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            // A small acknowledgement window, so the
                            // client's acknowledgements are exercised.
                            let window = Message {
                                kind: 5,
                                stream: 0,
                                timestamp: 0,
                                payload: 64u32.to_be_bytes().to_vec(),
                            };
                            writer.write(&mut out, 2, &window);
                            answer(
                                &[Amf::str("_result"), Amf::Number(txn), Amf::Null],
                                &mut out,
                            );
                        }
                        "createStream" => answer(
                            &[
                                Amf::str("_result"),
                                Amf::Number(txn),
                                Amf::Null,
                                Amf::Number(1.0),
                            ],
                            &mut out,
                        ),
                        "publish" => {
                            let key = values
                                .get(3)
                                .and_then(Amf::as_str)
                                .unwrap_or_default()
                                .to_owned();
                            let (level, code) = if mode == Mode::BadKey {
                                ("error", "NetStream.Publish.BadName")
                            } else {
                                ("status", "NetStream.Publish.Start")
                            };
                            answer(
                                &[
                                    Amf::str("onStatus"),
                                    Amf::Number(0.0),
                                    Amf::Null,
                                    Amf::Object(vec![
                                        ("level".into(), Amf::str(level)),
                                        ("code".into(), Amf::str(code)),
                                    ]),
                                ],
                                &mut out,
                            );
                            if mode != Mode::BadKey {
                                let _ = seen.send(Seen::Published {
                                    app: app.clone(),
                                    key,
                                });
                            }
                            // A ping the client must answer.
                            let ping = Message {
                                kind: 4,
                                stream: 0,
                                timestamp: 0,
                                payload: vec![0, 6, 0, 0, 1, 0],
                            };
                            writer.write(&mut out, 2, &ping);
                        }
                        _ => {}
                    }
                }
                8 | 9 | 18 => {
                    media += 1;
                    let _ = seen.send(Seen::Media(message));
                    if let Mode::DropAfter(n) = mode
                        && media >= n
                    {
                        return Ok(());
                    }
                }
                _ => {}
            }
            conn.write_all(&out)?;
        }
    }
}
