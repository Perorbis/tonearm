//! Chromecast (Cast v2): a TLS connection to port 8009 carrying length-prefixed protobuf
//! `CastMessage`s with JSON payloads. Tonearm launches Google's Default Media Receiver, hands it
//! the song's URL on the server, and follows its media status.
//!
//! The protobuf is small enough to write by hand: six fields, two of them varints.

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::{Cmd, Device, Media, Update};

const DEFAULT_RECEIVER: &str = "CC1AD845";
const NS_CONNECTION: &str = "urn:x-cast:com.google.cast.tp.connection";
const NS_HEARTBEAT: &str = "urn:x-cast:com.google.cast.tp.heartbeat";
const NS_RECEIVER: &str = "urn:x-cast:com.google.cast.receiver";
const NS_MEDIA: &str = "urn:x-cast:com.google.cast.media";
const SENDER: &str = "sender-tonearm";
const RECEIVER: &str = "receiver-0";

fn varint(out: &mut Vec<u8>, mut v: u64) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn field_str(out: &mut Vec<u8>, field: u64, s: &str) {
    varint(out, field << 3 | 2);
    varint(out, s.len() as u64);
    out.extend_from_slice(s.as_bytes());
}

/// A `CastMessage`, framed: big-endian length, then the message.
pub fn encode(source: &str, dest: &str, namespace: &str, payload: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(payload.len() + 96);
    varint(&mut m, 1 << 3); // protocol_version = CASTV2_1_0
    varint(&mut m, 0);
    field_str(&mut m, 2, source);
    field_str(&mut m, 3, dest);
    field_str(&mut m, 4, namespace);
    varint(&mut m, 5 << 3); // payload_type = STRING
    varint(&mut m, 0);
    field_str(&mut m, 6, payload);
    let mut out = (m.len() as u32).to_be_bytes().to_vec();
    out.extend(m);
    out
}

/// A received message: who from, its namespace and JSON payload.
#[derive(Debug, PartialEq)]
pub struct Message {
    pub source: String,
    pub namespace: String,
    pub payload: String,
}

/// Reads one `CastMessage` body (without the length).
pub fn decode(mut b: &[u8]) -> Option<Message> {
    fn read_varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }
    let mut m = Message { source: String::new(), namespace: String::new(), payload: String::new() };
    while !b.is_empty() {
        let key = read_varint(&mut b)?;
        match key & 7 {
            0 => {
                read_varint(&mut b)?;
            }
            2 => {
                let n = read_varint(&mut b)? as usize;
                if n > b.len() {
                    return None;
                }
                let (v, rest) = b.split_at(n);
                b = rest;
                let s = String::from_utf8_lossy(v).into_owned();
                match key >> 3 {
                    2 => m.source = s,
                    4 => m.namespace = s,
                    6 => m.payload = s,
                    _ => {}
                }
            }
            _ => return None,
        }
    }
    Some(m)
}

type Tls = native_tls::TlsStream<TcpStream>;

struct Session {
    tls: Tls,
    buf: Vec<u8>,
    next_id: u64,
    /// The receiver app's transport and session, once launched.
    transport: Option<String>,
    app_session: Option<String>,
    media_session: Option<u64>,
    media: Option<Media>,
    tried_fallback: bool,
    /// The receiver said it plays the current media (so IDLE afterwards is its end).
    started: bool,
    /// A load waits for the receiver app.
    pending: Option<Media>,
    volume: Option<f32>,
}

impl Session {
    fn send(&mut self, dest: &str, ns: &str, payload: Value) -> std::io::Result<()> {
        let frame = encode(SENDER, dest, ns, &payload.to_string());
        self.tls.write_all(&frame)?;
        self.tls.flush()
    }

    fn request(&mut self, dest: &str, ns: &str, mut payload: Value) -> std::io::Result<u64> {
        self.next_id += 1;
        let id = self.next_id;
        payload["requestId"] = json!(id);
        self.send(dest, ns, payload)?;
        Ok(id)
    }

    /// Reads what has arrived (waits at most the socket's timeout).
    fn read(&mut self) -> std::io::Result<Vec<Message>> {
        let mut chunk = [0u8; 8192];
        match self.tls.read(&mut chunk) {
            Ok(0) => return Err(std::io::Error::new(ErrorKind::UnexpectedEof, "closed")),
            Ok(n) => self.buf.extend_from_slice(&chunk[..n]),
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {}
            Err(e) => return Err(e),
        }
        let mut out = Vec::new();
        while self.buf.len() >= 4 {
            let n = u32::from_be_bytes([self.buf[0], self.buf[1], self.buf[2], self.buf[3]]) as usize;
            if n > 1 << 20 {
                return Err(std::io::Error::new(ErrorKind::InvalidData, "message too long"));
            }
            if self.buf.len() < 4 + n {
                break;
            }
            if let Some(m) = decode(&self.buf[4..4 + n]) {
                out.push(m);
            }
            self.buf.drain(..4 + n);
        }
        Ok(out)
    }

    fn load(&mut self, m: Media, url: &str, mime: &str) -> std::io::Result<()> {
        let (Some(transport), Some(sid)) = (self.transport.clone(), self.app_session.clone()) else {
            self.pending = Some(m);
            return Ok(());
        };
        let mut metadata = json!({ "metadataType": 3, "title": m.title, "artist": m.artist, "albumName": m.album });
        if !m.art_url.is_empty() {
            metadata["images"] = json!([{ "url": m.art_url }]);
        }
        let payload = json!({
            "type": "LOAD",
            "sessionId": sid,
            "media": { "contentId": url, "streamType": "BUFFERED", "contentType": mime, "metadata": metadata, "duration": m.duration },
            "autoplay": m.play,
            "currentTime": m.start,
        });
        self.media = Some(m);
        self.media_session = None;
        self.started = false;
        self.request(&transport, NS_MEDIA, payload).map(drop)
    }

    fn media_cmd(&mut self, ty: &str, extra: Value) -> std::io::Result<()> {
        let (Some(transport), Some(ms)) = (self.transport.clone(), self.media_session) else { return Ok(()) };
        let mut p = json!({ "type": ty, "mediaSessionId": ms });
        if let (Value::Object(p), Value::Object(e)) = (&mut p, extra) {
            p.extend(e);
        }
        self.request(&transport, NS_MEDIA, p).map(drop)
    }

    fn set_volume(&mut self, v: f32) -> std::io::Result<()> {
        self.volume = Some(v);
        self.request(RECEIVER, NS_RECEIVER, json!({ "type": "SET_VOLUME", "volume": { "level": v.clamp(0.0, 1.0) } })).map(drop)
    }

    /// The song failed: once more as MP3, then the app hears of it.
    fn failed(&mut self, message: String, report: &dyn Fn(Update)) -> std::io::Result<()> {
        let Some(m) = self.media.take() else { return Ok(()) };
        if !self.tried_fallback
            && let Some((u, t)) = m.fallback.clone()
        {
            self.tried_fallback = true;
            return self.load(m, &u, &t);
        }
        report(Update::Failed { token: m.token, message });
        Ok(())
    }

    fn handle(&mut self, msg: Message, report: &dyn Fn(Update)) -> std::io::Result<()> {
        let Ok(v) = serde_json::from_str::<Value>(&msg.payload) else { return Ok(()) };
        let ty = v["type"].as_str().unwrap_or("");
        match (msg.namespace.as_str(), ty) {
            (NS_HEARTBEAT, "PING") => self.send(&msg.source, NS_HEARTBEAT, json!({ "type": "PONG" }))?,
            (NS_RECEIVER, "RECEIVER_STATUS") => {
                let app = v["status"]["applications"].as_array().and_then(|a| a.iter().find(|x| x["appId"] == DEFAULT_RECEIVER)).cloned();
                match app {
                    Some(app) => {
                        let transport = app["transportId"].as_str().unwrap_or("").to_string();
                        if self.transport.as_deref() != Some(&transport) && !transport.is_empty() {
                            self.transport = Some(transport.clone());
                            self.app_session = app["sessionId"].as_str().map(str::to_string);
                            self.send(&transport, NS_CONNECTION, json!({ "type": "CONNECT" }))?;
                            report(Update::Connected);
                            if let Some(v) = self.volume {
                                self.set_volume(v)?;
                            }
                            if let Some(m) = self.pending.take() {
                                let (u, t) = (m.url.clone(), m.mime.clone());
                                self.load(m, &u, &t)?;
                            }
                        }
                    }
                    // Someone else's app took over the screen: the session is over.
                    None if self.transport.is_some() => {
                        self.transport = None;
                        report(Update::Lost("Another app took over the Chromecast".into()));
                    }
                    None => {}
                }
            }
            (NS_RECEIVER, "LAUNCH_ERROR") => report(Update::Lost(format!("The Chromecast couldn't start its player: {}", v["reason"].as_str().unwrap_or("unknown")))),
            (NS_MEDIA, "MEDIA_STATUS") => {
                let Some(st) = v["status"].as_array().and_then(|a| a.first()) else { return Ok(()) };
                let Some(m) = self.media.clone() else { return Ok(()) };
                if let Some(id) = st["mediaSessionId"].as_u64() {
                    self.media_session = Some(id);
                }
                let state = st["playerState"].as_str().unwrap_or("");
                let position = st["currentTime"].as_f64().unwrap_or(0.0);
                let duration = st["media"]["duration"].as_f64().filter(|d| *d > 0.0).unwrap_or(m.duration);
                match state {
                    "IDLE" => match st["idleReason"].as_str() {
                        Some("FINISHED") if self.started => {
                            self.media = None;
                            report(Update::Ended { token: m.token });
                        }
                        Some("ERROR") => self.failed("The Chromecast couldn't play it".into(), report)?,
                        _ => {}
                    },
                    _ => {
                        self.started |= state == "PLAYING";
                        report(Update::Position { token: m.token, position, duration, playing: state == "PLAYING" || state == "BUFFERING", buffering: state == "BUFFERING" });
                    }
                }
            }
            (NS_MEDIA, "LOAD_FAILED" | "LOAD_CANCELLED") => self.failed("The Chromecast couldn't load it".into(), report)?,
            (NS_CONNECTION, "CLOSE") if msg.source != RECEIVER => {
                self.transport = None;
                report(Update::Lost("The Chromecast closed the session".into()));
            }
            _ => {}
        }
        Ok(())
    }
}

fn connect(dev: &Device) -> Result<Tls, String> {
    let addr = SocketAddr::new(dev.host, dev.port);
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("Can't reach {}: {e}", dev.name))?;
    let _ = tcp.set_nodelay(true);
    // Chromecasts present certificates of their own, not ones a public authority signed.
    let tls = native_tls::TlsConnector::builder().danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true).build().map_err(|e| e.to_string())?;
    let stream = tls.connect(&dev.host.to_string(), tcp).map_err(|e| format!("Can't reach {}: {e}", dev.name))?;
    stream.get_ref().set_read_timeout(Some(Duration::from_millis(150))).map_err(|e| e.to_string())?;
    Ok(stream)
}

pub fn run(dev: &Device, rx: Receiver<Cmd>, report: &dyn Fn(Update)) {
    let tls = match connect(dev) {
        Ok(t) => t,
        Err(e) => return report(Update::Lost(e)),
    };
    let mut s = Session { tls, buf: Vec::new(), next_id: 0, transport: None, app_session: None, media_session: None, media: None, tried_fallback: false, started: false, pending: None, volume: None };
    let start = (|| -> std::io::Result<()> {
        s.send(RECEIVER, NS_CONNECTION, json!({ "type": "CONNECT" }))?;
        s.request(RECEIVER, NS_RECEIVER, json!({ "type": "LAUNCH", "appId": DEFAULT_RECEIVER }))?;
        Ok(())
    })();
    if let Err(e) = start {
        return report(Update::Lost(format!("Lost the connection to {}: {e}", dev.name)));
    }
    let mut ping = Instant::now();
    let mut status = Instant::now();
    let r = (|| -> std::io::Result<()> {
        loop {
            loop {
                match rx.try_recv() {
                    Ok(Cmd::Load(m)) => {
                        s.tried_fallback = false;
                        let (u, t) = (m.url.clone(), m.mime.clone());
                        s.load(*m, &u, &t)?;
                    }
                    Ok(Cmd::Play) => s.media_cmd("PLAY", json!({}))?,
                    Ok(Cmd::Pause) => s.media_cmd("PAUSE", json!({}))?,
                    Ok(Cmd::Seek(t)) => s.media_cmd("SEEK", json!({ "currentTime": t }))?,
                    Ok(Cmd::Volume(v)) => s.set_volume(v)?,
                    Ok(Cmd::Stop) | Err(TryRecvError::Disconnected) => {
                        if let Some(sid) = s.app_session.clone() {
                            let _ = s.request(RECEIVER, NS_RECEIVER, json!({ "type": "STOP", "sessionId": sid }));
                        }
                        return Ok(());
                    }
                    Err(TryRecvError::Empty) => break,
                }
            }
            for m in s.read()? {
                s.handle(m, report)?;
            }
            if ping.elapsed() > Duration::from_secs(5) {
                ping = Instant::now();
                s.send(RECEIVER, NS_HEARTBEAT, json!({ "type": "PING" }))?;
            }
            // The receiver reports changes by itself; a status a second keeps the clock true.
            if s.media.is_some() && status.elapsed() > Duration::from_secs(1) {
                status = Instant::now();
                s.media_cmd("GET_STATUS", json!({}))?;
            }
        }
    })();
    if let Err(e) = r {
        report(Update::Lost(format!("Lost the connection to {}: {e}", dev.name)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_round_trip() {
        let f = encode("sender-0", "receiver-0", NS_HEARTBEAT, r#"{"type":"PING"}"#);
        let n = u32::from_be_bytes([f[0], f[1], f[2], f[3]]) as usize;
        assert_eq!(n, f.len() - 4);
        let m = decode(&f[4..]).unwrap();
        assert_eq!(m, Message { source: "sender-0".into(), namespace: NS_HEARTBEAT.into(), payload: r#"{"type":"PING"}"#.into() });
        // A long payload takes a two-byte length.
        let long = "x".repeat(300);
        assert_eq!(decode(&encode("a", "b", "c", &long)[4..]).unwrap().payload, long);
    }
}
