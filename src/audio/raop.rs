//! An AirPlay speaker as the engine's output: AirPlay 1 (RAOP) or AirPlay 2.
//!
//! RTSP over TCP sets up a session; audio goes over UDP as RTP packets of 352 frames, 44.1 kHz,
//! 16-bit stereo, each an ALAC frame in its uncompressed form (so nothing is lost and no
//! encoder is needed). The speaker plays each frame about two seconds after it's sent; sync
//! packets once a second tie its clock to ours, it asks this side for the time (timing port,
//! NTP) and for packets it missed (control port).
//!
//! **AirPlay 2** adds, before that: HomeKit pairing ([`super::hap`]) — transient for most
//! speakers, with a code the speaker shows (or its password) for those that ask, after which
//! the keys are kept and later sessions only verify them. Then the RTSP connection runs
//! encrypted, the session and the stream are set up with binary plists, the speaker opens an
//! event connection back, and each packet's audio is encrypted with a key sent in the setup.
//! The rest (timing, sync, resends, flush, volume) is as in AirPlay 1. Speakers that take
//! AirPlay 1 still get it (it's proven on more of them); AirPlay 2 is for those that need it,
//! and for those that turn AirPlay 1 away.
//!
//! The engine sees an ordinary device: the sender takes samples from the same ring a sound
//! card would, at the same pace. What it reports as played is what the speaker plays *now*,
//! two seconds behind what's been sent, so the time, the lyrics and the next song's start
//! follow what's heard. Pausing flushes the speaker and keeps the two seconds it hadn't
//! played yet, to send again on resuming; a seek or a skip flushes it too, so they're heard at
//! once. The volume goes to the speaker, not into the samples.

use std::collections::VecDeque;
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::hap::{self, Cipher, Identity, PairError};
use super::output::{Feeder, OutShared};

pub const RATE: u32 = 44_100;
/// What opening fails with when the speaker takes only AirPlay 2 with pairing and can't get
/// it (it doesn't announce AirPlay 2).
pub const NEEDS_PAIRING: &str = "AirPlay: it only takes AirPlay 2 with pairing, and it doesn't say it supports AirPlay 2";
/// The speaker is showing a code to pair with; [`pair`] takes it.
pub const NEEDS_PIN: &str = "AirPlay: the speaker shows a code to pair with";
/// The speaker asks for its AirPlay password; [`pair`] takes it.
pub const NEEDS_PASSWORD: &str = "AirPlay: the speaker asks for its password";
/// [`pair`] with a code or password the speaker didn't take.
pub const WRONG_PIN: &str = "AirPlay: that code didn't work";
const FRAMES: usize = 352;
/// How far ahead of the speaker's clock the sender runs, in frames: the delay iTunes uses.
const LATENCY: u64 = 88_200;
/// How far ahead of now packets go out (well inside the speaker's buffer).
const LEAD: u64 = (RATE as u64) / 4;
/// Packets kept for resending.
const BACKLOG: usize = 1024;
/// AirPlay 2's RTSP client name: HomePods check it.
const AP2_AGENT: &str = "AirPlay/999.0.0";

/// A live AirPlay session.
pub struct AirPlay {
    pub name: String,
    running: Arc<AtomicBool>,
    alive: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl AirPlay {
    pub fn set_running(&self, on: bool) {
        self.running.store(on, Ordering::Release);
    }
}

impl Drop for AirPlay {
    fn drop(&mut self) {
        self.alive.store(false, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Where and how to reach a speaker: `target` is what `cast::Device::airplay_output` writes
/// after "airplay://": "host:port/Name" for AirPlay 1, "host:port;ap2=ID/Name" for AirPlay 2
/// (ID: the speaker's device id, which its kept keys go by), with ";ap1" when AirPlay 1 is
/// worth trying first.
#[derive(Debug, PartialEq)]
struct Target {
    addr: SocketAddr,
    name: String,
    ap2: Option<String>,
    ap1_first: bool,
}

fn parse_target(target: &str) -> Result<Target, String> {
    let (head, name) = target.split_once('/').unwrap_or((target, "AirPlay"));
    let mut parts = head.split(';');
    let addr = parts.next().unwrap_or("");
    let addr: SocketAddr = addr.parse().map_err(|_| format!("AirPlay: bad address {addr}"))?;
    let (mut ap2, mut ap1_first) = (None, false);
    for p in parts {
        if let Some(id) = p.strip_prefix("ap2=") {
            ap2 = Some(id.to_string());
        } else if p == "ap1" {
            ap1_first = true;
        }
    }
    Ok(Target { addr, name: name.to_string(), ap2, ap1_first })
}

pub(super) fn open(target: &str, shared: Arc<OutShared>, make_feeder: impl FnOnce(u32, usize) -> Feeder) -> Result<AirPlay, String> {
    let t = parse_target(target)?;
    let mut session = match &t.ap2 {
        None => Session::connect(t.addr, &t.name)?,
        Some(id) if t.ap1_first => match Session::connect(t.addr, &t.name) {
            // A Mac's receiver announces AirPlay 1 and then turns it away.
            Err(e) if e == NEEDS_PAIRING => Session::connect_v2(t.addr, &t.name, id)?,
            other => other?,
        },
        Some(id) => Session::connect_v2(t.addr, &t.name, id)?,
    };
    let feeder = make_feeder(RATE, 2);
    let running = Arc::new(AtomicBool::new(false));
    let alive = Arc::new(AtomicBool::new(true));
    let (r, a) = (running.clone(), alive.clone());
    let name = t.name;
    let thread = std::thread::Builder::new()
        .name("tonearm-airplay".into())
        .spawn(move || {
            if let Err(e) = session.stream(feeder, &shared, &r, &a) {
                eprintln!("tonearm: AirPlay: {e}");
                shared.failed.store(true, Ordering::Release);
            }
            session.teardown();
        })
        .map_err(|e| e.to_string())?;
    Ok(AirPlay { name, running, alive, thread: Some(thread) })
}

/// Pairs with an AirPlay 2 speaker using the code it shows (after an open failed with
/// [`NEEDS_PIN`]) or its password ([`NEEDS_PASSWORD`]), and keeps its keys: opening it works
/// from then on. Blocks for the exchange (well under a second on a home network).
pub fn pair(target: &str, code: &str) -> Result<(), String> {
    let t = parse_target(target)?;
    let id = t.ap2.ok_or("AirPlay: this speaker doesn't pair")?;
    let mut rtsp = Rtsp::connect(t.addr, &t.name, true)?;
    let me = Identity::load();
    let result = hap::pair_pin(&mut |path: &str, body: &[u8]| rtsp.pair_post(path, body, "3"), code.trim(), &me);
    match result {
        Ok((_, key)) => {
            Identity::set_speaker_key(&id, Some(key));
            Ok(())
        }
        Err(PairError::WrongPin) => Err(WRONG_PIN.into()),
        Err(e) => Err(format!("AirPlay: pairing failed: {e}")),
    }
}

/// Seconds since 1900 as NTP's 32.32 fixed point.
fn ntp_now() -> u64 {
    let d = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let secs = d.as_secs() + 2_208_988_800;
    let frac = (u64::from(d.subsec_nanos()) << 32) / 1_000_000_000;
    secs << 32 | frac
}

fn random_u32() -> u32 {
    let mut b = [0u8; 4];
    let _ = getrandom::fill(&mut b);
    u32::from_le_bytes(b)
}

fn uuid() -> String {
    let mut r = [0u8; 16];
    let _ = getrandom::fill(&mut r);
    r[6] = (r[6] & 0x0f) | 0x40;
    r[8] = (r[8] & 0x3f) | 0x80;
    let h: String = r.iter().map(|b| format!("{b:02X}")).collect();
    format!("{}-{}-{}-{}-{}", &h[0..8], &h[8..12], &h[12..16], &h[16..20], &h[20..32])
}

fn bplist(v: plist::Value) -> Vec<u8> {
    let mut out = Vec::new();
    let _ = v.to_writer_binary(&mut out);
    out
}

fn dict(entries: Vec<(&str, plist::Value)>) -> plist::Value {
    plist::Value::Dictionary(entries.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

fn uint(n: u64) -> plist::Value {
    plist::Value::Integer(n.into())
}

/// The RTSP side: plain, or encrypted after AirPlay 2 pairing.
struct Rtsp {
    stream: TcpStream,
    /// Received bytes not read yet (decrypted).
    buf: Vec<u8>,
    /// Received bytes not decrypted yet (a partial frame).
    raw: Vec<u8>,
    cipher: Option<Cipher>,
    cseq: u32,
    url: String,
    session: Option<String>,
    instance: String,
    active_remote: String,
    agent: String,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    fn plist(&self) -> Option<plist::Value> {
        plist::Value::from_reader(std::io::Cursor::new(&self.body)).ok()
    }
}

impl Rtsp {
    fn connect(addr: SocketAddr, name: &str, ap2: bool) -> Result<Rtsp, String> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("AirPlay: can't reach {name}: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let local = stream.local_addr().map_err(|e| e.to_string())?.ip();
        let host = if local.is_ipv6() { format!("[{local}]") } else { local.to_string() };
        Ok(Rtsp {
            stream,
            buf: Vec::new(),
            raw: Vec::new(),
            cipher: None,
            cseq: 0,
            url: format!("rtsp://{host}/{}", random_u32()),
            session: None,
            instance: format!("{:08X}{:08X}", random_u32(), random_u32()),
            active_remote: random_u32().to_string(),
            agent: if ap2 { AP2_AGENT.to_string() } else { format!("Tonearm/{}", env!("CARGO_PKG_VERSION")) },
        })
    }

    fn local_ip(&self) -> IpAddr {
        self.stream.local_addr().map(|a| a.ip()).unwrap_or(IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
    }

    /// Reads more from the speaker into `buf`.
    fn fill(&mut self) -> Result<(), String> {
        let mut chunk = [0u8; 4096];
        let n = self.stream.read(&mut chunk).map_err(|e| format!("AirPlay: {e}"))?;
        if n == 0 {
            return Err("AirPlay: the speaker closed the connection".into());
        }
        match &mut self.cipher {
            Some(c) => {
                self.raw.extend_from_slice(&chunk[..n]);
                let plain = c.open(&mut self.raw)?;
                self.buf.extend_from_slice(&plain);
            }
            None => self.buf.extend_from_slice(&chunk[..n]),
        }
        Ok(())
    }

    fn read_line(&mut self) -> Result<String, String> {
        loop {
            if let Some(i) = self.buf.iter().position(|&b| b == b'\n') {
                let line: Vec<u8> = self.buf.drain(..=i).collect();
                return Ok(String::from_utf8_lossy(&line).trim_end().to_string());
            }
            if self.buf.len() > 1 << 16 {
                return Err("AirPlay: the speaker's reply is garbled".into());
            }
            self.fill()?;
        }
    }

    fn read_body(&mut self, n: usize) -> Result<Vec<u8>, String> {
        while self.buf.len() < n {
            self.fill()?;
        }
        Ok(self.buf.drain(..n).collect())
    }

    fn request(&mut self, method: &str, uri: Option<&str>, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<Reply, String> {
        self.cseq += 1;
        let mut req = format!("{method} {} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: {}\r\nClient-Instance: {}\r\nDACP-ID: {}\r\nActive-Remote: {}\r\n", uri.unwrap_or(&self.url), self.cseq, self.agent, self.instance, self.instance, self.active_remote);
        if self.agent == AP2_AGENT {
            req.push_str("X-Apple-Client-Name: Tonearm\r\n");
        }
        if let Some(s) = &self.session {
            req.push_str(&format!("Session: {s}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        match body {
            Some((ty, b)) => req.push_str(&format!("Content-Type: {ty}\r\nContent-Length: {}\r\n", b.len())),
            None if method == "POST" => req.push_str("Content-Length: 0\r\n"),
            None => {}
        }
        req.push_str("\r\n");
        let mut bytes = req.into_bytes();
        if let Some((_, b)) = body {
            bytes.extend_from_slice(b);
        }
        let wire = match &mut self.cipher {
            Some(c) => c.seal(&bytes),
            None => bytes,
        };
        self.stream.write_all(&wire).map_err(|e| format!("AirPlay: {e}"))?;
        let line = self.read_line()?;
        let status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| format!("AirPlay: the speaker answered “{}”", line.trim()))?;
        let mut headers = Vec::new();
        loop {
            let h = self.read_line()?;
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let length = headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("Content-Length")).and_then(|(_, n)| n.parse::<usize>().ok()).unwrap_or(0);
        let body = self.read_body(length.min(1 << 20))?;
        Ok(Reply { status, headers, body })
    }

    fn expect_ok(&mut self, method: &str, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<Reply, String> {
        let r = self.request(method, None, headers, body)?;
        match r.status {
            200 => Ok(r),
            401 => Err("AirPlay: the speaker asks for a password, which Tonearm can't send it over AirPlay 1".into()),
            403 | 470 => Err(NEEDS_PAIRING.into()),
            453 => Err("AirPlay: the speaker is busy playing from another device".into()),
            n => Err(format!("AirPlay: the speaker refused {method} ({n})")),
        }
    }

    /// One pairing message; `hkp` says which kind of pairing ("3" with a code, "4" transient).
    fn pair_post(&mut self, path: &str, body: &[u8], hkp: &str) -> Result<(u16, Vec<u8>), String> {
        let r = self.request("POST", Some(path), &[("X-Apple-HKP", hkp.to_string())], Some(("application/octet-stream", body)))?;
        Ok((r.status, r.body))
    }

    /// Asks the speaker to show a code (unless it wants its password), and says which.
    fn ask_for_code(&mut self, status_flags: u64) -> String {
        if status_flags & FLAG_PASSWORD != 0 && status_flags & (FLAG_PIN | FLAG_ONE_TIME_PAIRING) == 0 {
            return NEEDS_PASSWORD.into();
        }
        match self.request("POST", Some("/pair-pin-start"), &[("X-Apple-HKP", "3".into())], None) {
            Ok(r) if r.status == 200 => NEEDS_PIN.into(),
            Ok(r) => format!("AirPlay: the speaker wouldn't show a code ({})", r.status),
            Err(e) => e,
        }
    }
}

/// `/info`'s status flags.
const FLAG_PIN: u64 = 1 << 3;
const FLAG_PASSWORD: u64 = 1 << 7;
const FLAG_ONE_TIME_PAIRING: u64 = 1 << 9;
/// The "MFi authentication" feature: these want an (unchecked) `/auth-setup` first.
const FEATURE_AUTH_SETUP: u64 = 1 << 26;

/// One packet sent, kept to send again (on a resend request, or after a pause).
struct Sent {
    seq: u16,
    /// Frames since the session's first, on our side (the wire carries the low 32 bits).
    rtp: u64,
    /// The ring index (in samples) of the packet's first sample.
    index: u64,
    pcm: Vec<i16>,
    packet: Vec<u8>,
}

struct Session {
    rtsp: Rtsp,
    audio: UdpSocket,
    control: UdpSocket,
    peer: IpAddr,
    server_port: u16,
    control_port: u16,
    seq: u16,
    /// The RTP time of the next packet.
    rtp: u64,
    rtp_base: u32,
    backlog: Arc<Mutex<VecDeque<Sent>>>,
    volume_db: Option<f32>,
    /// AirPlay 2: each packet's audio is encrypted with this.
    audio_key: Option<hap::AudioKey>,
    /// Ends the helper threads (AirPlay 2's event connection).
    stop: Arc<AtomicBool>,
}

fn port_in(transport: &str, key: &str) -> Option<u16> {
    transport.split(';').find_map(|p| p.trim().strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

/// UDP sockets for audio, control and timing, on the address family of `local`.
fn sockets(local: IpAddr) -> Result<(UdpSocket, UdpSocket, UdpSocket), String> {
    let any = if local.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
    let bind = || UdpSocket::bind(any).map_err(|e| e.to_string());
    Ok((bind()?, bind()?, bind()?))
}

/// The speaker asks for our time; answers for as long as the session lasts.
fn answer_timing(timing: UdpSocket) -> Result<(), String> {
    std::thread::Builder::new()
        .name("tonearm-airplay-timing".into())
        .spawn(move || {
            let _ = timing.set_read_timeout(Some(Duration::from_secs(30)));
            let mut buf = [0u8; 128];
            while let Ok((n, from)) = timing.recv_from(&mut buf) {
                if n >= 32 && buf[1] & 0x7f == 0x52 {
                    let received = ntp_now();
                    let mut reply = [0u8; 32];
                    reply[0] = 0x80;
                    reply[1] = 0xd3;
                    reply[2..4].copy_from_slice(&7u16.to_be_bytes());
                    reply[8..16].copy_from_slice(&buf[24..32]);
                    reply[16..24].copy_from_slice(&received.to_be_bytes());
                    reply[24..32].copy_from_slice(&ntp_now().to_be_bytes());
                    let _ = timing.send_to(&reply, from);
                }
            }
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

/// Resend requests: AirPlay 1 gets the packet wrapped on the control port, AirPlay 2 gets it
/// again on the audio port (`data`).
fn answer_resends(control: &UdpSocket, backlog: Arc<Mutex<VecDeque<Sent>>>, peer: SocketAddr, data: Option<(UdpSocket, SocketAddr)>) -> Result<(), String> {
    let control = control.try_clone().map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("tonearm-airplay-control".into())
        .spawn(move || {
            let _ = control.set_read_timeout(Some(Duration::from_secs(30)));
            let mut buf = [0u8; 64];
            while let Ok((n, _)) = control.recv_from(&mut buf) {
                if n >= 8 && buf[1] & 0x7f == 0x55 {
                    let first = u16::from_be_bytes([buf[4], buf[5]]);
                    let count = u16::from_be_bytes([buf[6], buf[7]]);
                    let list = backlog.lock().unwrap_or_else(|e| e.into_inner());
                    for k in 0..count {
                        let want = first.wrapping_add(k);
                        if let Some(p) = list.iter().find(|p: &&Sent| p.seq == want) {
                            match &data {
                                Some((sock, to)) => {
                                    let _ = sock.send_to(&p.packet, *to);
                                }
                                None => {
                                    let mut out = vec![0x80, 0xd6, 0x00, 0x01];
                                    out.extend_from_slice(&p.packet);
                                    let _ = control.send_to(&out, peer);
                                }
                            }
                        }
                    }
                }
            }
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

/// AirPlay 2's event connection: the speaker sends requests (remote commands, state) and
/// wants an answer to each; Tonearm acknowledges them.
fn answer_events(stream: TcpStream, mut cipher: Cipher, stop: Arc<AtomicBool>) -> Result<(), String> {
    std::thread::Builder::new()
        .name("tonearm-airplay-events".into())
        .spawn(move || {
            let mut stream = stream;
            let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
            let (mut raw, mut plain) = (Vec::new(), Vec::<u8>::new());
            let mut chunk = [0u8; 4096];
            while !stop.load(Ordering::Acquire) {
                match stream.read(&mut chunk) {
                    Ok(0) => return,
                    Ok(n) => {
                        raw.extend_from_slice(&chunk[..n]);
                        match cipher.open(&mut raw) {
                            Ok(p) => plain.extend_from_slice(&p),
                            Err(_) => return,
                        }
                    }
                    Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => continue,
                    Err(_) => return,
                }
                while let Some(end) = plain.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&plain[..end]).into_owned();
                    let header = |name: &str| head.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case(name)).map(|(_, v)| v.trim().to_string()));
                    let length = header("Content-Length").and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                    if plain.len() < end + 4 + length {
                        break;
                    }
                    plain.drain(..end + 4 + length);
                    let cseq = header("CSeq").unwrap_or_else(|| "0".into());
                    let reply = format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\nServer: AirTunes/366.0\r\nContent-Length: 0\r\n\r\n");
                    if stream.write_all(&cipher.seal(reply.as_bytes())).is_err() {
                        return;
                    }
                }
            }
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

impl Session {
    /// AirPlay 1: ANNOUNCE, SETUP, RECORD, unencrypted.
    fn connect(addr: SocketAddr, name: &str) -> Result<Session, String> {
        let mut rtsp = Rtsp::connect(addr, name, false)?;
        let local = rtsp.local_ip();
        let (audio, control, timing) = sockets(local)?;
        let (control_local, timing_local) = (control.local_addr().map_err(|e| e.to_string())?.port(), timing.local_addr().map_err(|e| e.to_string())?.port());

        let r = rtsp.request("OPTIONS", Some("*"), &[], None)?;
        if r.status != 200 {
            rtsp.expect_ok("OPTIONS", &[], None)?;
        }
        let sid = rtsp.url.rsplit('/').next().unwrap_or("0").to_string();
        let sdp = format!(
            "v=0\r\no=iTunes {sid} 0 IN IP4 {local}\r\ns=iTunes\r\nc=IN IP4 {}\r\nt=0 0\r\nm=audio 0 RTP/AVP 96\r\na=rtpmap:96 AppleLossless\r\na=fmtp:96 {FRAMES} 0 16 40 10 14 2 255 0 0 {RATE}\r\n",
            addr.ip()
        );
        rtsp.expect_ok("ANNOUNCE", &[], Some(("application/sdp", sdp.as_bytes())))?;
        let r = rtsp.expect_ok("SETUP", &[("Transport", format!("RTP/AVP/UDP;unicast;interleaved=0-1;mode=record;control_port={control_local};timing_port={timing_local}"))], None)?;
        let transport = r.header("Transport").unwrap_or("").to_string();
        rtsp.session = r.header("Session").map(|s| s.split(';').next().unwrap_or(s).to_string());
        let server_port = port_in(&transport, "server_port").ok_or("AirPlay: the speaker gave no audio port")?;
        let control_port = port_in(&transport, "control_port").unwrap_or(server_port + 1);
        let seq = random_u32() as u16;
        let rtp_base = random_u32();
        rtsp.expect_ok("RECORD", &[("Range", "npt=0-".into()), ("RTP-Info", format!("seq={seq};rtptime={rtp_base}"))], None)?;
        rtsp.stream.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;

        answer_timing(timing)?;
        let backlog = Arc::new(Mutex::new(VecDeque::with_capacity(BACKLOG)));
        answer_resends(&control, backlog.clone(), SocketAddr::new(addr.ip(), control_port), None)?;
        Ok(Session { rtsp, audio, control, peer: addr.ip(), server_port, control_port, seq, rtp: 0, rtp_base, backlog, volume_db: None, audio_key: None, stop: Arc::new(AtomicBool::new(false)) })
    }

    /// AirPlay 2: `/info`, pairing, then encrypted SETUPs (session, then stream) with plists.
    /// `speaker` is the speaker's device id, which kept keys go by.
    fn connect_v2(addr: SocketAddr, name: &str, speaker: &str) -> Result<Session, String> {
        let mut rtsp = Rtsp::connect(addr, name, true)?;
        let me = Identity::load();
        let info = rtsp.request("GET", Some("/info"), &[], None)?;
        let info = if info.status == 200 { info.plist() } else { None };
        let info = info.as_ref().and_then(|v| v.as_dictionary());
        // Integers, or (some receivers) hex strings.
        let number = |k: &str| {
            info.and_then(|d| d.get(k))
                .and_then(|v| v.as_unsigned_integer().or_else(|| v.as_signed_integer().map(|n| n as u64)).or_else(|| v.as_string().and_then(|s| u64::from_str_radix(s.trim_start_matches("0x"), 16).ok())))
                .unwrap_or(0)
        };
        let (flags, features) = (number("statusFlags"), number("features"));

        // Pairing: the kept keys, else transient, else a code.
        let secret = if let Some(key) = me.speaker_key(speaker) {
            match hap::pair_verify(&mut |p: &str, b: &[u8]| rtsp.pair_post(p, b, "3"), &me, &key) {
                Ok(s) => s,
                Err(PairError::Forgotten) => {
                    Identity::set_speaker_key(speaker, None);
                    return Err(rtsp.ask_for_code(flags));
                }
                Err(e) => return Err(format!("AirPlay: pairing failed: {e}")),
            }
        } else if flags & (FLAG_PIN | FLAG_ONE_TIME_PAIRING | FLAG_PASSWORD) != 0 {
            return Err(rtsp.ask_for_code(flags));
        } else {
            match hap::pair_transient(&mut |p: &str, b: &[u8]| rtsp.pair_post(p, b, "4")) {
                Ok(s) => s,
                // Refused, or the fixed code didn't match: it wants a code it didn't announce.
                Err(PairError::NeedsPin | PairError::WrongPin) => return Err(rtsp.ask_for_code(flags | FLAG_PIN)),
                Err(e) => return Err(format!("AirPlay: pairing failed: {e}")),
            }
        };
        if features & FEATURE_AUTH_SETUP != 0 {
            // Some speakers want this before anything else; it isn't checked either way.
            let mut body = vec![0x01];
            body.extend_from_slice(&AUTH_SETUP_KEY);
            let _ = rtsp.request("POST", Some("/auth-setup"), &[], Some(("application/octet-stream", &body)));
        }
        rtsp.cipher = Some(Cipher::control(&secret));

        let local = rtsp.local_ip();
        let (audio, control, timing) = sockets(local)?;
        let (control_local, timing_local) = (control.local_addr().map_err(|e| e.to_string())?.port(), timing.local_addr().map_err(|e| e.to_string())?.port());
        answer_timing(timing)?;
        let bin = "application/x-apple-binary-plist";
        let setup = bplist(dict(vec![
            ("deviceID", me.device_id.clone().into()),
            ("sessionUUID", uuid().into()),
            ("timingPort", uint(timing_local.into())),
            // "None" makes some (Apple TVs) ignore the stream's SETUP.
            ("timingProtocol", "NTP".into()),
            ("name", "Tonearm".into()),
        ]));
        let r = rtsp.expect_ok("SETUP", &[], Some((bin, &setup))).map_err(|e| if e == NEEDS_PAIRING { NEEDS_PIN.to_string() } else { e })?;
        let stop = Arc::new(AtomicBool::new(false));
        let event_port = r.plist().as_ref().and_then(|v| v.as_dictionary()).and_then(|d| d.get("eventPort")).and_then(|v| v.as_unsigned_integer()).unwrap_or(0) as u16;
        if event_port != 0
            && let Ok(events) = TcpStream::connect_timeout(&SocketAddr::new(addr.ip(), event_port), Duration::from_secs(3))
        {
            answer_events(events, Cipher::events(&secret), stop.clone())?;
        }
        rtsp.expect_ok("RECORD", &[], None)?;

        let key = hap::AudioKey::random();
        let sid = u64::from(random_u32());
        let stream = dict(vec![
            ("audioFormat", uint(0x40000)), // ALAC, 44.1 kHz, 16-bit, stereo
            ("audioMode", "default".into()),
            ("controlPort", uint(control_local.into())),
            ("ct", uint(2)), // ALAC
            ("isMedia", true.into()),
            ("latencyMax", uint(LATENCY)),
            ("latencyMin", uint(11_025)),
            ("shk", plist::Value::Data(key.bytes().to_vec())),
            ("spf", uint(FRAMES as u64)),
            ("sr", uint(RATE.into())),
            ("type", uint(96)), // real-time audio
            ("supportsDynamicStreamID", false.into()),
            ("streamConnectionID", uint(sid)),
        ]);
        let body = bplist(dict(vec![("streams", plist::Value::Array(vec![stream]))]));
        let r = rtsp.expect_ok("SETUP", &[], Some((bin, &body)))?;
        let reply = r.plist();
        let first = reply.as_ref().and_then(|v| v.as_dictionary()).and_then(|d| d.get("streams")).and_then(|v| v.as_array()).and_then(|a| a.first()).and_then(|v| v.as_dictionary());
        let port = |k: &str| first.and_then(|d| d.get(k)).and_then(|v| v.as_unsigned_integer()).unwrap_or(0) as u16;
        let (server_port, control_port) = (port("dataPort"), port("controlPort"));
        if server_port == 0 || control_port == 0 {
            return Err("AirPlay: the speaker gave no audio port".into());
        }
        rtsp.stream.set_read_timeout(Some(Duration::from_secs(2))).map_err(|e| e.to_string())?;
        let backlog = Arc::new(Mutex::new(VecDeque::with_capacity(BACKLOG)));
        let data = (audio.try_clone().map_err(|e| e.to_string())?, SocketAddr::new(addr.ip(), server_port));
        answer_resends(&control, backlog.clone(), SocketAddr::new(addr.ip(), control_port), Some(data))?;
        Ok(Session { rtsp, audio, control, peer: addr.ip(), server_port, control_port, seq: random_u32() as u16, rtp: 0, rtp_base: random_u32(), backlog, volume_db: None, audio_key: Some(key), stop })
    }

    fn wire_rtp(&self, rtp: u64) -> u32 {
        self.rtp_base.wrapping_add(rtp as u32)
    }

    fn send_packet(&mut self, pcm: Vec<i16>, index: u64, first: bool) -> Result<(), String> {
        let mut header = [0u8; 12];
        header[0] = 0x80;
        header[1] = if first { 0xe0 } else { 0x60 };
        header[2..4].copy_from_slice(&self.seq.to_be_bytes());
        header[4..8].copy_from_slice(&self.wire_rtp(self.rtp).to_be_bytes());
        header[8..12].copy_from_slice(&0x7f4e_7e01u32.to_be_bytes());
        let mut payload = Vec::with_capacity(8 + pcm.len() * 2);
        alac_uncompressed(&pcm, &mut payload);
        let packet = match &self.audio_key {
            Some(key) => key.seal_packet(&header, &payload, self.seq),
            None => [&header[..], &payload].concat(),
        };
        self.audio.send_to(&packet, SocketAddr::new(self.peer, self.server_port)).map_err(|e| format!("AirPlay: {e}"))?;
        let mut list = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
        if list.len() >= BACKLOG {
            list.pop_front();
        }
        list.push_back(Sent { seq: self.seq, rtp: self.rtp, index, pcm, packet });
        drop(list);
        self.seq = self.seq.wrapping_add(1);
        self.rtp += FRAMES as u64;
        Ok(())
    }

    /// Tells the speaker which of our frames plays at `now_rtp` (plus the latency).
    fn sync(&self, now_rtp: u64, first: bool) {
        let mut p = [0u8; 20];
        p[0] = if first { 0x90 } else { 0x80 };
        p[1] = 0xd4;
        p[2..4].copy_from_slice(&7u16.to_be_bytes());
        // The latency iTunes announces; receivers add 11025 frames of their own to it (AirPlay
        // 2 speakers the stream's `latencyMin`, the same).
        p[4..8].copy_from_slice(&self.wire_rtp(now_rtp).wrapping_sub((LATENCY - 11_025) as u32).to_be_bytes());
        p[8..16].copy_from_slice(&ntp_now().to_be_bytes());
        p[16..20].copy_from_slice(&self.wire_rtp(now_rtp).to_be_bytes());
        let _ = self.control.send_to(&p, SocketAddr::new(self.peer, self.control_port));
    }

    /// Drops what the speaker hasn't played yet.
    fn flush(&mut self) -> Result<(), String> {
        let info = format!("seq={};rtptime={}", self.seq, self.wire_rtp(self.rtp));
        self.rtsp.expect_ok("FLUSH", &[("RTP-Info", info)], None).map(drop)
    }

    fn set_volume(&mut self, gain: f32) -> Result<(), String> {
        // The engine's gain follows a cubic curve of the slider; AirPlay takes -30..0 dB.
        let v = gain.max(0.0).cbrt();
        let db = if v < 0.005 { -144.0 } else { -30.0 * (1.0 - v) };
        if self.volume_db.is_some_and(|d| (d - db).abs() < 0.2) {
            return Ok(());
        }
        self.volume_db = Some(db);
        let body = format!("volume: {db:.6}\r\n");
        self.rtsp.expect_ok("SET_PARAMETER", &[], Some(("text/parameters", body.as_bytes()))).map(drop)
    }

    /// Keeps the session from timing out: AirPlay 1 speakers take an OPTIONS, AirPlay 2 ones
    /// want `/feedback` every couple of seconds, as iOS sends it.
    fn keepalive_every(&self) -> Duration {
        if self.audio_key.is_some() { Duration::from_secs(2) } else { Duration::from_secs(25) }
    }

    fn keepalive(&mut self) {
        let _ = if self.audio_key.is_some() { self.rtsp.request("POST", Some("/feedback"), &[], None) } else { self.rtsp.request("OPTIONS", Some("*"), &[], None) };
    }

    fn teardown(&mut self) {
        if self.audio_key.is_some() {
            let empty = bplist(dict(vec![]));
            let _ = self.rtsp.request("TEARDOWN", None, &[], Some(("application/x-apple-binary-plist", &empty)));
        } else {
            let _ = self.rtsp.request("TEARDOWN", None, &[], None);
        }
        self.stop.store(true, Ordering::Release);
    }

    /// The ring index of the sample the speaker plays now (frames sent before `heard_rtp`).
    fn heard_index(&self, heard_rtp: u64) -> Option<u64> {
        let list = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
        let p = list.iter().rev().find(|p| p.rtp <= heard_rtp)?;
        Some(p.index + (heard_rtp - p.rtp).min(FRAMES as u64) * 2)
    }

    fn stream(&mut self, mut feeder: Feeder, shared: &OutShared, running: &AtomicBool, alive: &AtomicBool) -> Result<(), String> {
        let mut buf = vec![0f32; FRAMES * 2];
        // The run of packets since the last start, resume or flush: when it began, and at
        // which of our frames.
        let mut run: Option<(Instant, u64)> = None;
        let mut replay: VecDeque<(Vec<i16>, u64)> = VecDeque::new();
        let mut first_packet = true;
        let mut next_sync = Instant::now();
        let mut discard_seen = shared.discard_until.load(Ordering::Acquire);
        let mut last_volume = Instant::now() - Duration::from_secs(1);
        let mut keepalive = Instant::now();
        let mut heard_at: u64 = 0;
        while alive.load(Ordering::Acquire) {
            // A seek or a skip: what the speaker holds is stale.
            let discard = shared.discard_until.load(Ordering::Acquire);
            if discard != discard_seen {
                discard_seen = discard;
                if run.is_some() || !replay.is_empty() {
                    self.flush()?;
                }
                replay.clear();
                self.backlog.lock().unwrap_or_else(|e| e.into_inner()).clear();
                run = None;
                first_packet = true;
                heard_at = heard_at.max(discard);
            }
            if last_volume.elapsed() > Duration::from_millis(120) {
                last_volume = Instant::now();
                self.set_volume(f32::from_bits(shared.gain.load(Ordering::Relaxed)))?;
            }
            if keepalive.elapsed() > self.keepalive_every() {
                keepalive = Instant::now();
                self.keepalive();
            }
            if !running.load(Ordering::Acquire) {
                if let Some((t0, rtp0)) = run.take() {
                    // Paused: keep what the speaker hadn't played, to send again.
                    let now_rtp = rtp0 + (t0.elapsed().as_secs_f64() * RATE as f64) as u64;
                    let heard = now_rtp.saturating_sub(LATENCY);
                    let list = self.backlog.lock().unwrap_or_else(|e| e.into_inner());
                    let unheard: Vec<(Vec<i16>, u64)> = list.iter().filter(|p| p.rtp + FRAMES as u64 > heard).map(|p| (p.pcm.clone(), p.index)).collect();
                    drop(list);
                    let mut keep: VecDeque<(Vec<i16>, u64)> = unheard.into();
                    keep.extend(replay.drain(..));
                    replay = keep;
                    self.flush()?;
                    self.backlog.lock().unwrap_or_else(|e| e.into_inner()).clear();
                    first_packet = true;
                }
                std::thread::sleep(Duration::from_millis(10));
                continue;
            }
            let (t0, rtp0) = *run.get_or_insert((Instant::now(), self.rtp));
            let now_rtp = rtp0 + (t0.elapsed().as_secs_f64() * RATE as f64) as u64;
            if Instant::now() >= next_sync || first_packet {
                self.sync(now_rtp, first_packet);
                next_sync = Instant::now() + Duration::from_secs(1);
            }
            while self.rtp < now_rtp + LEAD {
                let (pcm, index) = match replay.pop_front() {
                    Some(p) => p,
                    None => {
                        let index = feeder.index();
                        feeder.fill(&mut buf);
                        (buf.iter().map(|s| (s.clamp(-1.0, 1.0) * 32767.0).round() as i16).collect(), index)
                    }
                };
                self.send_packet(pcm, index, first_packet)?;
                first_packet = false;
            }
            // What plays now is what's reported as played.
            let heard_rtp = now_rtp.saturating_sub(LATENCY);
            if heard_rtp >= rtp0
                && let Some(i) = self.heard_index(heard_rtp)
            {
                heard_at = heard_at.max(i);
            }
            shared.consumed.store(heard_at, Ordering::Release);
            std::thread::sleep(Duration::from_millis(4));
        }
        Ok(())
    }
}

/// The Curve25519 key OwnTone sends to `/auth-setup` (with the "no encryption" flag): the
/// speakers that want the step don't check it.
const AUTH_SETUP_KEY: [u8; 32] = [
    0x59, 0x02, 0xed, 0xe9, 0x0d, 0x4e, 0xf2, 0xbd, 0x4c, 0xb6, 0x8a, 0x63, 0x30, 0x03, 0x82, 0x07, 0xa9, 0x4d, 0xbd, 0x50, 0xd8, 0xaa, 0x46, 0x5b, 0x5d, 0x8c, 0x01, 0x2a, 0x0c, 0x7e, 0x1d, 0x4e,
];

/// An ALAC frame holding `pcm` (interleaved stereo) uncompressed: a channel-pair element with
/// the "not compressed" flag, the samples big-endian, then the end tag.
fn alac_uncompressed(pcm: &[i16], out: &mut Vec<u8>) {
    let mut w = Bits { out, acc: 0, n: 0 };
    w.put(1, 3); // ID_CPE
    w.put(0, 4); // element instance
    w.put(0, 12); // unused
    let partial = pcm.len() / 2 != FRAMES;
    w.put(u32::from(partial), 1);
    w.put(0, 2); // bytes shifted
    w.put(1, 1); // not compressed
    if partial {
        w.put((pcm.len() / 2) as u32, 32);
    }
    for s in pcm {
        w.put(*s as u16 as u32, 16);
    }
    w.put(7, 3); // ID_END
    w.finish();
}

struct Bits<'a> {
    out: &'a mut Vec<u8>,
    acc: u64,
    n: u32,
}

impl Bits<'_> {
    fn put(&mut self, v: u32, bits: u32) {
        self.acc = (self.acc << bits) | (u64::from(v) & ((1u64 << bits) - 1));
        self.n += bits;
        while self.n >= 8 {
            self.n -= 8;
            self.out.push((self.acc >> self.n) as u8);
        }
        self.acc &= (1u64 << self.n) - 1;
    }
    fn finish(&mut self) {
        if self.n > 0 {
            let pad = 8 - self.n;
            self.put(0, pad);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_uncompressed_alac() {
        let pcm: Vec<i16> = (0..FRAMES * 2).map(|i| i as i16).collect();
        let mut out = Vec::new();
        alac_uncompressed(&pcm, &mut out);
        // The header as iTunes and libraop write it: 0x20 0x00 then the escape flag.
        assert_eq!(&out[..3], &[0x20, 0x00, 0x02]);
        // 3 + 4 + 12 + 1 + 2 + 1 header bits, 16 per sample, 3 for the end: rounded up.
        assert_eq!(out.len(), (23 + 16 * FRAMES * 2 + 3).div_ceil(8));
        // The first sample (0) then the second (1), shifted by the 23 header bits.
        let bits: u64 = u64::from_be_bytes(out[2..10].try_into().unwrap());
        assert_eq!((bits >> (64 - 7 - 16)) & 0xffff, 0);
        assert_eq!((bits >> (64 - 7 - 32)) & 0xffff, 1);
    }

    #[test]
    fn reads_transport_ports() {
        let t = "RTP/AVP/UDP;unicast;mode=record;server_port=6000;control_port=6001;timing_port=6002";
        assert_eq!(port_in(t, "server_port"), Some(6000));
        assert_eq!(port_in(t, "control_port"), Some(6001));
    }

    /// Streams a known ramp (left counts up, right is its negative) to the receiver in
    /// `TONEARM_TEST_AIRPLAY_PCM` (an output target, "host:port;ap2=ID" for AirPlay 2). With
    /// `TONEARM_TEST_AIRPLAY_PCM_OUT`, the file a test receiver writes the 16-bit stereo it
    /// decoded to: the ramp must be in it sample for sample (the path is lossless).
    #[test]
    fn delivers_samples_exactly() {
        let Ok(target) = std::env::var("TONEARM_TEST_AIRPLAY_PCM") else { return };
        let out = std::env::var("TONEARM_TEST_AIRPLAY_PCM_OUT").ok();
        if let Some(p) = &out {
            let _ = std::fs::remove_file(p);
        }
        const SECONDS: usize = 3;
        let ramp = |i: usize| (i % 20_000) as i16 - 10_000;
        let (mut producer, consumer) = rtrb::RingBuffer::<f32>::new(RATE as usize * 2 * (SECONDS + 1));
        for i in 0..RATE as usize * SECONDS {
            let v = ramp(i);
            let _ = producer.push(f32::from(v) / 32767.0);
            let _ = producer.push(f32::from(-v) / 32767.0);
        }
        let shared = Arc::new(OutShared::default());
        shared.set_gain(1.0);
        let fs = shared.clone();
        let ap = open(&format!("{target}/Test"), shared.clone(), move |r, c| Feeder::new(consumer, fs, r, c).for_network()).expect("opens");
        ap.set_running(true);
        std::thread::sleep(Duration::from_secs(SECONDS as u64 + 3));
        assert!(!shared.failed.load(Ordering::Acquire), "the session failed");
        drop(ap);
        let Some(p) = out else { return };
        std::thread::sleep(Duration::from_millis(500));
        let bytes = std::fs::read(&p).expect("the receiver's output");
        let got: Vec<(i16, i16)> = bytes.as_chunks::<4>().0.iter().map(|c| (i16::from_le_bytes([c[0], c[1]]), i16::from_le_bytes([c[2], c[3]]))).collect();
        // Where the ramp starts (after the receiver's silence), then every sample after it.
        let start = got.iter().position(|&(l, r)| l == ramp(0) && r == -ramp(0)).expect("the ramp arrived");
        let heard = &got[start..];
        let matching = heard.iter().enumerate().take_while(|&(i, &(l, r))| l == ramp(i) && r == -l).count();
        eprintln!("{} frames decoded, the ramp unbroken for {matching} from frame {start}", got.len());
        assert!(matching >= RATE as usize * SECONDS - FRAMES, "the ramp broke at frame {matching}: got {:?}, wanted {}", heard.get(matching), ramp(matching));
    }

    /// Pairs with a code: `TONEARM_TEST_AIRPLAY_CODE` is "target|code" for an AirPlay 2
    /// receiver that wants one (a password, or a code it shows). Opening is refused until
    /// paired, a wrong code fails, the right one pairs, and then opening plays (pair-verify
    /// with the kept keys).
    #[test]
    fn pairs_with_a_code() {
        let Ok(spec) = std::env::var("TONEARM_TEST_AIRPLAY_CODE") else { return };
        let (target, code) = spec.split_once('|').expect("target|code");
        let id = parse_target(target).unwrap().ap2.expect("an AirPlay 2 target");
        Identity::set_speaker_key(&id, None);
        let opening = || {
            let (_producer, consumer) = rtrb::RingBuffer::<f32>::new(8192);
            let shared = Arc::new(OutShared::default());
            let fs = shared.clone();
            open(&format!("{target}/Test"), shared.clone(), move |r, c| Feeder::new(consumer, fs, r, c).for_network()).map(|ap| (ap, shared))
        };
        let refused = opening().err().expect("refused before pairing");
        assert!(refused == NEEDS_PIN || refused == NEEDS_PASSWORD, "{refused}");
        assert_eq!(pair(target, "0000").err().as_deref(), Some(WRONG_PIN));
        pair(target, code).expect("pairs");
        assert!(Identity::load().speaker_key(&id).is_some(), "keeps the speaker's key");
        let (ap, shared) = opening().expect("opens once paired");
        ap.set_running(true);
        std::thread::sleep(Duration::from_secs(2));
        assert!(!shared.failed.load(Ordering::Acquire), "the session failed");
        drop(ap);
        Identity::set_speaker_key(&id, None);
    }

    #[test]
    fn reads_targets() {
        let t = parse_target("10.0.0.5:7000/Kitchen").unwrap();
        assert_eq!((t.addr.port(), t.name.as_str(), t.ap2, t.ap1_first), (7000, "Kitchen", None, false));
        let t = parse_target("10.0.0.5:7000;ap2=AABBCCDDEEFF;ap1/Living Room/Den").unwrap();
        assert_eq!((t.name.as_str(), t.ap2.as_deref(), t.ap1_first), ("Living Room/Den", Some("AABBCCDDEEFF"), true));
        let t = parse_target("[fe80::1]:7000;ap2=X/HomePod").unwrap();
        assert!(t.addr.is_ipv6() && t.ap2.as_deref() == Some("X") && !t.ap1_first);
    }
}
