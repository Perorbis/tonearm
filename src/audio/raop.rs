//! An AirPlay speaker as the engine's output (RAOP, AirPlay's audio protocol).
//!
//! RTSP over TCP sets up a session; audio goes over UDP as RTP packets of 352 frames, 44.1 kHz,
//! 16-bit stereo, each an ALAC frame in its uncompressed form (so nothing is lost and no
//! encoder is needed). The speaker plays each frame about two seconds after it's sent; sync
//! packets once a second tie its clock to ours, it asks this side for the time (timing port)
//! and for packets it missed (control port).
//!
//! The engine sees an ordinary device: the sender takes samples from the same ring a sound
//! card would, at the same pace. What it reports as played is what the speaker plays *now*,
//! two seconds behind what's been sent, so the time, the lyrics and the next song's start
//! follow what's heard. Pausing flushes the speaker and keeps the two seconds it hadn't
//! played yet, to send again on resuming; a seek or a skip flushes it too, so they're heard at
//! once. The volume goes to the speaker, not into the samples.
//!
//! Speakers that ask for a password, a PIN or AirPlay 2 pairing aren't supported.

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::output::{Feeder, OutShared};

pub const RATE: u32 = 44_100;
/// What opening a speaker that takes only AirPlay 2 with pairing fails with: a Mac's AirPlay
/// Receiver, for one, pairs without showing a code, and Tonearm sends AirPlay 1.
pub const NEEDS_PAIRING: &str = "AirPlay: it only takes AirPlay 2 with pairing (as a Mac's AirPlay Receiver does), which Tonearm can't send yet";
const FRAMES: usize = 352;
/// How far ahead of the speaker's clock the sender runs, in frames: the delay iTunes uses.
const LATENCY: u64 = 88_200;
/// How far ahead of now packets go out (well inside the speaker's buffer).
const LEAD: u64 = (RATE as u64) / 4;
/// Packets kept for resending.
const BACKLOG: usize = 1024;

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

/// `target` is "host:port/Name", as `cast::Device::airplay_output` writes it after
/// "airplay://".
pub(super) fn open(target: &str, shared: Arc<OutShared>, make_feeder: impl FnOnce(u32, usize) -> Feeder) -> Result<AirPlay, String> {
    let (addr, name) = target.split_once('/').unwrap_or((target, "AirPlay"));
    let addr: SocketAddr = addr.parse().map_err(|_| format!("AirPlay: bad address {addr}"))?;
    let name = name.to_string();
    let mut session = Session::connect(addr, &name)?;
    let feeder = make_feeder(RATE, 2);
    let running = Arc::new(AtomicBool::new(false));
    let alive = Arc::new(AtomicBool::new(true));
    let (r, a) = (running.clone(), alive.clone());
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

/// The RTSP side.
struct Rtsp {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
    cseq: u32,
    url: String,
    session: Option<String>,
    instance: String,
    active_remote: String,
}

struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
}

impl Reply {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }
}

impl Rtsp {
    fn request(&mut self, method: &str, uri: Option<&str>, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<Reply, String> {
        self.cseq += 1;
        let mut req = format!("{method} {} RTSP/1.0\r\nCSeq: {}\r\nUser-Agent: Tonearm/{}\r\nClient-Instance: {}\r\nDACP-ID: {}\r\nActive-Remote: {}\r\n", uri.unwrap_or(&self.url), self.cseq, env!("CARGO_PKG_VERSION"), self.instance, self.instance, self.active_remote);
        if let Some(s) = &self.session {
            req.push_str(&format!("Session: {s}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        if let Some((ty, b)) = body {
            req.push_str(&format!("Content-Type: {ty}\r\nContent-Length: {}\r\n", b.len()));
        }
        req.push_str("\r\n");
        let mut bytes = req.into_bytes();
        if let Some((_, b)) = body {
            bytes.extend_from_slice(b);
        }
        self.stream.write_all(&bytes).map_err(|e| format!("AirPlay: {e}"))?;
        let mut line = String::new();
        self.reader.read_line(&mut line).map_err(|e| format!("AirPlay: {e}"))?;
        let status = line.split_whitespace().nth(1).and_then(|s| s.parse().ok()).ok_or_else(|| format!("AirPlay: the speaker answered “{}”", line.trim()))?;
        let mut headers = Vec::new();
        loop {
            let mut h = String::new();
            self.reader.read_line(&mut h).map_err(|e| format!("AirPlay: {e}"))?;
            let h = h.trim_end();
            if h.is_empty() {
                break;
            }
            if let Some((k, v)) = h.split_once(':') {
                headers.push((k.trim().to_string(), v.trim().to_string()));
            }
        }
        let reply = Reply { status, headers };
        if let Some(n) = reply.header("Content-Length").and_then(|n| n.parse::<usize>().ok()) {
            let mut skip = vec![0; n.min(1 << 16)];
            let _ = self.reader.read_exact(&mut skip);
        }
        Ok(reply)
    }

    fn expect_ok(&mut self, method: &str, headers: &[(&str, String)], body: Option<(&str, &[u8])>) -> Result<Reply, String> {
        let r = self.request(method, None, headers, body)?;
        match r.status {
            200 => Ok(r),
            401 => Err("AirPlay: the speaker asks for a password, which Tonearm doesn't support yet".into()),
            403 | 470 => Err(NEEDS_PAIRING.into()),
            453 => Err("AirPlay: the speaker is busy playing from another device".into()),
            n => Err(format!("AirPlay: the speaker refused {method} ({n})")),
        }
    }
}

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
}

fn port_in(transport: &str, key: &str) -> Option<u16> {
    transport.split(';').find_map(|p| p.trim().strip_prefix(key)?.strip_prefix('=')?.parse().ok())
}

impl Session {
    fn connect(addr: SocketAddr, name: &str) -> Result<Session, String> {
        let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5)).map_err(|e| format!("AirPlay: can't reach {name}: {e}"))?;
        stream.set_read_timeout(Some(Duration::from_secs(5))).map_err(|e| e.to_string())?;
        let _ = stream.set_nodelay(true);
        let local = stream.local_addr().map_err(|e| e.to_string())?.ip();
        let sid = random_u32();
        let host = if local.is_ipv6() { format!("[{local}]") } else { local.to_string() };
        let mut rtsp = Rtsp {
            reader: BufReader::new(stream.try_clone().map_err(|e| e.to_string())?),
            stream,
            cseq: 0,
            url: format!("rtsp://{host}/{sid}"),
            session: None,
            instance: format!("{:08X}{:08X}", random_u32(), random_u32()),
            active_remote: random_u32().to_string(),
        };
        let any = if local.is_ipv6() { "[::]:0" } else { "0.0.0.0:0" };
        let audio = UdpSocket::bind(any).map_err(|e| e.to_string())?;
        let control = UdpSocket::bind(any).map_err(|e| e.to_string())?;
        let timing = UdpSocket::bind(any).map_err(|e| e.to_string())?;
        let (control_local, timing_local) = (control.local_addr().map_err(|e| e.to_string())?.port(), timing.local_addr().map_err(|e| e.to_string())?.port());

        let r = rtsp.request("OPTIONS", Some("*"), &[], None)?;
        if r.status != 200 {
            rtsp.expect_ok("OPTIONS", &[], None)?;
        }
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

        // The speaker asks for our time; answer for as long as the session lasts.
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
            .map_err(|e| e.to_string())?;
        let backlog = Arc::new(Mutex::new(VecDeque::with_capacity(BACKLOG)));
        // Resend requests.
        {
            let control = control.try_clone().map_err(|e| e.to_string())?;
            let backlog = backlog.clone();
            let peer = SocketAddr::new(addr.ip(), control_port);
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
                                    let mut out = vec![0x80, 0xd6, 0x00, 0x01];
                                    out.extend_from_slice(&p.packet);
                                    let _ = control.send_to(&out, peer);
                                }
                            }
                        }
                    }
                })
                .map_err(|e| e.to_string())?;
        }
        Ok(Session { rtsp, audio, control, peer: addr.ip(), server_port, control_port, seq, rtp: 0, rtp_base, backlog, volume_db: None })
    }

    fn wire_rtp(&self, rtp: u64) -> u32 {
        self.rtp_base.wrapping_add(rtp as u32)
    }

    fn send_packet(&mut self, pcm: Vec<i16>, index: u64, first: bool) -> Result<(), String> {
        let mut packet = Vec::with_capacity(12 + 8 + pcm.len() * 2);
        packet.push(0x80);
        packet.push(if first { 0xe0 } else { 0x60 });
        packet.extend_from_slice(&self.seq.to_be_bytes());
        packet.extend_from_slice(&self.wire_rtp(self.rtp).to_be_bytes());
        packet.extend_from_slice(&0x7f4e_7e01u32.to_be_bytes());
        alac_uncompressed(&pcm, &mut packet);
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
        // The latency iTunes announces; receivers add 11025 frames of their own to it.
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

    fn teardown(&mut self) {
        let _ = self.rtsp.request("TEARDOWN", None, &[], None);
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
            if keepalive.elapsed() > Duration::from_secs(25) {
                keepalive = Instant::now();
                let _ = self.rtsp.request("OPTIONS", Some("*"), &[], None);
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
}
