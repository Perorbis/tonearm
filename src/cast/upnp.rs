//! UPnP/DLNA media renderers: found with SSDP, driven over SOAP (AVTransport to play,
//! RenderingControl for the volume), followed by asking where they are once a second.

use std::net::{IpAddr, Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::{Duration, Instant};

use super::{Cmd, Device, Kind, Media, Update, xml_escape};

const SSDP: SocketAddrV4 = SocketAddrV4::new(Ipv4Addr::new(239, 255, 255, 250), 1900);
const RENDERER: &str = "urn:schemas-upnp-org:device:MediaRenderer:1";
const AVT: &str = "urn:schemas-upnp-org:service:AVTransport:1";
const RC: &str = "urn:schemas-upnp-org:service:RenderingControl:1";
const CM: &str = "urn:schemas-upnp-org:service:ConnectionManager:1";

/// Sends M-SEARCH on every IPv4 interface and reports the renderers that answer within a few
/// seconds.
pub fn search(stop: &AtomicBool, found: &(dyn Fn(Device) + Send + Sync)) {
    let agent = crate::subsonic::agent(Duration::from_secs(4));
    let mut socks = Vec::new();
    for ip in local_ipv4s() {
        let Ok(s) = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, Some(socket2::Protocol::UDP)) else { continue };
        let _ = s.set_multicast_if_v4(&ip);
        let _ = s.set_multicast_ttl_v4(2);
        if s.bind(&SocketAddr::new(IpAddr::V4(ip), 0).into()).is_err() {
            continue;
        }
        let sock: UdpSocket = s.into();
        let _ = sock.set_read_timeout(Some(Duration::from_millis(250)));
        socks.push(sock);
    }
    let msg = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {RENDERER}\r\n\r\n");
    for s in &socks {
        // Twice: UDP gets lost.
        let _ = s.send_to(msg.as_bytes(), SSDP);
        let _ = s.send_to(msg.as_bytes(), SSDP);
    }
    let mut seen = std::collections::HashSet::new();
    let until = Instant::now() + Duration::from_secs(4);
    let mut buf = [0u8; 2048];
    while Instant::now() < until && !stop.load(Ordering::Acquire) {
        for s in &socks {
            let Ok((n, _)) = s.recv_from(&mut buf) else { continue };
            let text = String::from_utf8_lossy(&buf[..n]);
            let Some(location) = header(&text, "location") else { continue };
            if !seen.insert(location.clone()) {
                continue;
            }
            if let Some(dev) = describe(&agent, &location) {
                found(dev);
            }
        }
    }
}

fn local_ipv4s() -> Vec<Ipv4Addr> {
    let mut out: Vec<Ipv4Addr> = if_addrs::get_if_addrs()
        .map(|l| l.into_iter().filter(|i| !i.is_loopback()).filter_map(|i| match i.ip() {
            IpAddr::V4(v4) if !v4.is_link_local() => Some(v4),
            _ => None,
        }).collect())
        .unwrap_or_default();
    if out.is_empty() {
        out.push(Ipv4Addr::UNSPECIFIED);
    }
    out
}

fn header(text: &str, name: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (k, v) = l.split_once(':')?;
        k.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
    })
}

/// The text of the first `<tag>` (any namespace prefix) in `xml`.
fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = xml[from..].find('<') {
        let start = from + i + 1;
        let end = start + xml[start..].find('>')?;
        let head = &xml[start..end];
        let local = head.split_whitespace().next().unwrap_or("").rsplit(':').next().unwrap_or("");
        if local == name && !head.starts_with('/') && !head.ends_with('/') {
            let body = &xml[end + 1..];
            let close = body.find("</")?;
            return Some(body[..close].trim());
        }
        from = end;
    }
    None
}

fn unescape(s: &str) -> String {
    s.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

/// The control URLs of a renderer, from its description.
#[derive(Clone, Debug, Default)]
struct Controls {
    avt: String,
    rc: String,
    cm: String,
}

fn controls(xml: &str, location: &str) -> Controls {
    let base = tag(xml, "URLBase").map(str::to_string).unwrap_or_else(|| origin(location));
    let mut c = Controls::default();
    for block in xml.split("<service>").skip(1) {
        let (Some(ty), Some(url)) = (tag(block, "serviceType"), tag(block, "controlURL")) else { continue };
        let url = join(&base, &unescape(url));
        if ty.starts_with(&AVT[..AVT.len() - 1]) {
            c.avt = url;
        } else if ty.starts_with(&RC[..RC.len() - 1]) {
            c.rc = url;
        } else if ty.starts_with(&CM[..CM.len() - 1]) {
            c.cm = url;
        }
    }
    c
}

fn origin(url: &str) -> String {
    let after = url.find("://").map_or(0, |i| i + 3);
    let end = url[after..].find('/').map_or(url.len(), |i| after + i);
    url[..end].to_string()
}

fn join(base: &str, path: &str) -> String {
    if path.starts_with("http://") || path.starts_with("https://") {
        path.to_string()
    } else {
        format!("{}/{}", origin(base).trim_end_matches('/'), path.trim_start_matches('/'))
    }
}

fn describe(agent: &ureq::Agent, location: &str) -> Option<Device> {
    let xml = agent.get(location).call().ok()?.body_mut().read_to_string().ok()?;
    let c = controls(&xml, location);
    if c.avt.is_empty() {
        return None;
    }
    let host_port = origin(location);
    let addr: SocketAddr = host_port.split("://").nth(1)?.parse().ok().or_else(|| format!("{}:80", host_port.split("://").nth(1)?).parse().ok())?;
    let name = unescape(tag(&xml, "friendlyName").unwrap_or("Speaker"));
    let udn = tag(&xml, "UDN").unwrap_or(location).to_string();
    Some(Device {
        id: format!("upnp:{udn}"),
        name,
        kind: Kind::Upnp,
        host: addr.ip(),
        port: addr.port(),
        model: unescape(tag(&xml, "modelName").unwrap_or("")),
        location: location.to_string(),
        needs_pairing: false,
        airplay2: None,
    })
}

fn soap(agent: &ureq::Agent, url: &str, service: &str, action: &str, args: &str) -> Result<String, String> {
    let body = format!(
        r#"<?xml version="1.0" encoding="utf-8"?><s:Envelope xmlns:s="http://schemas.xmlsoap.org/soap/envelope/" s:encodingStyle="http://schemas.xmlsoap.org/soap/encoding/"><s:Body><u:{action} xmlns:u="{service}">{args}</u:{action}></s:Body></s:Envelope>"#
    );
    let resp = agent
        .post(url)
        .header("Content-Type", "text/xml; charset=\"utf-8\"")
        .header("SOAPAction", &format!("\"{service}#{action}\""))
        .config()
        .http_status_as_error(false)
        .build()
        .send(body.as_bytes());
    let mut resp = resp.map_err(|e| e.to_string())?;
    let status = resp.status();
    let text = resp.body_mut().read_to_string().unwrap_or_default();
    if status.is_success() {
        Ok(text)
    } else {
        let detail = tag(&text, "errorDescription").map(str::to_string).unwrap_or_else(|| format!("HTTP {status}"));
        Err(format!("{action}: {detail}"))
    }
}

fn hms(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60)
}

fn parse_hms(t: &str) -> f64 {
    let mut total = 0.0;
    for part in t.split(':') {
        total = total * 60.0 + part.parse::<f64>().unwrap_or(0.0);
    }
    total
}

/// DIDL-Lite for a song: what renderers with a screen show.
fn didl(m: &Media, url: &str, mime: &str) -> String {
    let dur = format!("{}.000", hms(m.duration));
    let art = if m.art_url.is_empty() { String::new() } else { format!("<upnp:albumArtURI>{}</upnp:albumArtURI>", xml_escape(&m.art_url)) };
    format!(
        r#"<DIDL-Lite xmlns="urn:schemas-upnp-org:metadata-1-0/DIDL-Lite/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:upnp="urn:schemas-upnp-org:metadata-1-0/upnp/"><item id="tonearm-{}" parentID="0" restricted="1"><dc:title>{}</dc:title><upnp:artist>{}</upnp:artist><dc:creator>{}</dc:creator><upnp:album>{}</upnp:album>{art}<upnp:class>object.item.audioItem.musicTrack</upnp:class><res protocolInfo="http-get:*:{mime}:*" duration="{dur}">{}</res></item></DIDL-Lite>"#,
        m.token,
        xml_escape(&m.title),
        xml_escape(&m.artist),
        xml_escape(&m.artist),
        xml_escape(&m.album),
        xml_escape(url)
    )
}

struct Session {
    agent: ureq::Agent,
    c: Controls,
    /// What the renderer says it plays ("http-get:*:audio/flac:*,…"); empty when it didn't say.
    sink: String,
    media: Option<Media>,
    /// The renderer played the current media (so a stop afterwards is its end).
    started: bool,
    /// We asked it to pause or stop: a state change after that isn't the end.
    paused: bool,
    tried_fallback: bool,
    seek_pending: Option<f64>,
    last_pos: f64,
}

impl Session {
    fn avt(&self, action: &str, args: &str) -> Result<String, String> {
        soap(&self.agent, &self.c.avt, AVT, action, &format!("<InstanceID>0</InstanceID>{args}"))
    }

    fn plays(&self, mime: &str) -> bool {
        self.sink.is_empty() || self.sink.contains("*:*:*") || self.sink.split(',').any(|p| p.split(':').nth(2).is_some_and(|m| m.eq_ignore_ascii_case(mime) || m == "*"))
    }

    fn load(&mut self, m: &Media, report: &dyn Fn(Update)) {
        let (url, mime) = match &m.fallback {
            Some((u, t)) if !self.plays(&m.mime) => (u.clone(), t.clone()),
            _ => (m.url.clone(), m.mime.clone()),
        };
        self.tried_fallback = url != m.url;
        self.start_url(m, &url, &mime, report);
    }

    fn start_url(&mut self, m: &Media, url: &str, mime: &str, report: &dyn Fn(Update)) {
        self.media = Some(m.clone());
        self.started = false;
        self.paused = !m.play;
        self.last_pos = m.start;
        self.seek_pending = (m.start > 1.0).then_some(m.start);
        let _ = self.avt("Stop", "");
        let meta = xml_escape(&didl(m, url, mime));
        let r = self.avt("SetAVTransportURI", &format!("<CurrentURI>{}</CurrentURI><CurrentURIMetaData>{meta}</CurrentURIMetaData>", xml_escape(url)));
        let r = r.and_then(|_| if m.play { self.avt("Play", "<Speed>1</Speed>") } else { Ok(String::new()) });
        if let Err(e) = r {
            self.fail(e, report);
        }
    }

    /// The renderer couldn't play the song: try the MP3 every renderer plays, then give up.
    fn fail(&mut self, message: String, report: &dyn Fn(Update)) {
        let Some(m) = self.media.clone() else { return };
        if !self.tried_fallback
            && let Some((u, t)) = m.fallback.clone()
        {
            self.tried_fallback = true;
            self.start_url(&m, &u, &t, report);
            return;
        }
        self.media = None;
        report(Update::Failed { token: m.token, message });
    }

    fn poll(&mut self, report: &dyn Fn(Update)) {
        let Some(m) = self.media.clone() else { return };
        let state = self.avt("GetTransportInfo", "").ok().and_then(|x| tag(&x, "CurrentTransportState").map(str::to_string)).unwrap_or_default();
        let pos = self.avt("GetPositionInfo", "").ok();
        let rel = pos.as_deref().and_then(|x| tag(x, "RelTime")).map(parse_hms);
        let dur = pos.as_deref().and_then(|x| tag(x, "TrackDuration")).map(parse_hms).filter(|d| *d > 0.0).unwrap_or(m.duration);
        let playing = state == "PLAYING";
        if playing {
            self.started = true;
            if let Some(at) = self.seek_pending.take() {
                let _ = self.avt("Seek", &format!("<Unit>REL_TIME</Unit><Target>{}</Target>", hms(at)));
                return;
            }
        }
        if let Some(p) = rel {
            self.last_pos = p;
        }
        match state.as_str() {
            "STOPPED" | "NO_MEDIA_PRESENT" if self.started && !self.paused => {
                self.media = None;
                report(Update::Ended { token: m.token });
            }
            _ => report(Update::Position { token: m.token, position: self.last_pos, duration: dur, playing, buffering: state == "TRANSITIONING" }),
        }
    }
}

pub fn run(dev: &Device, rx: Receiver<Cmd>, report: &dyn Fn(Update)) {
    let agent = crate::subsonic::agent(Duration::from_secs(6));
    let xml = match agent.get(&dev.location).call().map_err(|e| e.to_string()).and_then(|mut r| r.body_mut().read_to_string().map_err(|e| e.to_string())) {
        Ok(x) => x,
        Err(e) => return report(Update::Lost(format!("{} doesn't answer: {e}", dev.name))),
    };
    let c = controls(&xml, &dev.location);
    let sink = if c.cm.is_empty() { String::new() } else { soap(&agent, &c.cm, CM, "GetProtocolInfo", "").ok().and_then(|x| tag(&x, "Sink").map(unescape)).unwrap_or_default() };
    let mut s = Session { agent, c, sink, media: None, started: false, paused: false, tried_fallback: false, seek_pending: None, last_pos: 0.0 };
    report(Update::Connected);
    let mut next_poll = Instant::now();
    let mut misses = 0;
    loop {
        match rx.recv_timeout(next_poll.saturating_duration_since(Instant::now())) {
            Ok(Cmd::Load(m)) => s.load(&m, report),
            Ok(Cmd::Play) => {
                s.paused = false;
                if let Err(e) = s.avt("Play", "<Speed>1</Speed>") {
                    s.fail(e, report);
                }
            }
            Ok(Cmd::Pause) => {
                s.paused = true;
                let _ = s.avt("Pause", "");
            }
            Ok(Cmd::Seek(t)) => {
                s.last_pos = t;
                let _ = s.avt("Seek", &format!("<Unit>REL_TIME</Unit><Target>{}</Target>", hms(t)));
            }
            Ok(Cmd::Volume(v)) => {
                if !s.c.rc.is_empty() {
                    let _ = soap(&s.agent, &s.c.rc, RC, "SetVolume", &format!("<InstanceID>0</InstanceID><Channel>Master</Channel><DesiredVolume>{}</DesiredVolume>", (v.clamp(0.0, 1.0) * 100.0).round() as u32));
                }
            }
            Ok(Cmd::Stop) | Err(RecvTimeoutError::Disconnected) => {
                s.paused = true;
                let _ = s.avt("Stop", "");
                return;
            }
            Err(RecvTimeoutError::Timeout) => {
                next_poll = Instant::now() + Duration::from_secs(1);
                if s.media.is_some() {
                    if s.avt("GetTransportInfo", "").is_err() {
                        misses += 1;
                        if misses >= 5 {
                            return report(Update::Lost(format!("Lost the connection to {}", dev.name)));
                        }
                        continue;
                    }
                    misses = 0;
                    s.poll(report);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DESC: &str = r#"<?xml version="1.0"?><root xmlns="urn:schemas-upnp-org:device-1-0"><device><friendlyName>Living Room &amp; Kitchen</friendlyName><modelName>Speaker 1</modelName><UDN>uuid:1234</UDN><serviceList>
<service><serviceType>urn:schemas-upnp-org:service:RenderingControl:1</serviceType><controlURL>/rc/control</controlURL></service>
<service><serviceType>urn:schemas-upnp-org:service:AVTransport:1</serviceType><controlURL>/avt/control</controlURL></service>
</serviceList></device></root>"#;

    #[test]
    fn reads_a_description() {
        let c = controls(DESC, "http://192.168.1.20:49152/description.xml");
        assert_eq!(c.avt, "http://192.168.1.20:49152/avt/control");
        assert_eq!(c.rc, "http://192.168.1.20:49152/rc/control");
        assert_eq!(unescape(tag(DESC, "friendlyName").unwrap()), "Living Room & Kitchen");
        assert_eq!(parse_hms("0:03:25"), 205.0);
        assert_eq!(hms(3725.0), "1:02:05");
    }

    /// A pretend renderer on a local port: answers SOAP calls the way a real one does and
    /// records what it was asked.
    #[test]
    fn drives_a_renderer() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let calls = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = calls.clone();
        std::thread::spawn(move || {
            let mut state = "STOPPED".to_string();
            let mut polls = 0;
            for stream in listener.incoming().flatten() {
                let mut r = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let mut len = 0;
                let mut action = String::new();
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let lower = h.to_ascii_lowercase();
                    if let Some(v) = lower.strip_prefix("content-length:") {
                        len = v.trim().parse().unwrap();
                    }
                    if lower.starts_with("soapaction:") {
                        action = h.split('#').nth(1).unwrap_or("").trim().trim_matches('"').to_string();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let body = String::from_utf8_lossy(&body).to_string();
                let reply = if line.starts_with("GET") {
                    DESC.replace("<serviceList>", "<serviceList><service><serviceType>urn:schemas-upnp-org:service:ConnectionManager:1</serviceType><controlURL>/cm</controlURL></service>")
                } else {
                    log.lock().unwrap().push(if action == "SetAVTransportURI" { format!("{action} {}", tag(&body, "CurrentURI").unwrap_or("")) } else { action.clone() });
                    match action.as_str() {
                        "GetProtocolInfo" => "<s:Envelope><s:Body><u:GetProtocolInfoResponse><Source></Source><Sink>http-get:*:audio/mpeg:*,http-get:*:audio/flac:*</Sink></u:GetProtocolInfoResponse></s:Body></s:Envelope>".to_string(),
                        "Play" => {
                            state = "PLAYING".into();
                            String::new()
                        }
                        "GetTransportInfo" => {
                            polls += 1;
                            if polls > 3 {
                                state = "STOPPED".into();
                            }
                            format!("<s:Envelope><s:Body><u:R><CurrentTransportState>{state}</CurrentTransportState></u:R></s:Body></s:Envelope>")
                        }
                        "GetPositionInfo" => "<s:Envelope><s:Body><u:R><RelTime>0:00:12</RelTime><TrackDuration>0:03:00</TrackDuration></u:R></s:Body></s:Envelope>".to_string(),
                        _ => String::new(),
                    }
                };
                let mut out = stream;
                let _ = write!(out, "HTTP/1.1 200 OK\r\nContent-Type: text/xml\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len());
            }
        });
        let dev = Device { id: "upnp:t".into(), name: "Test".into(), kind: Kind::Upnp, host: "127.0.0.1".parse().unwrap(), port, model: String::new(), location: format!("http://127.0.0.1:{port}/description.xml"), needs_pairing: false, airplay2: None };
        let (tx, rx) = std::sync::mpsc::channel();
        let remote = super::super::Remote::connect(dev, move |u| drop(tx.send(u)));
        assert_eq!(rx.recv_timeout(Duration::from_secs(5)).unwrap(), Update::Connected);
        let media = Media {
            token: 7,
            url: "http://server/rest/stream?id=1&format=raw".into(),
            mime: "audio/x-ape".into(),
            fallback: Some(("http://server/rest/stream?id=1&format=mp3".into(), "audio/mpeg".into())),
            title: "Song".into(),
            artist: "A & B".into(),
            album: "Album".into(),
            art_url: String::new(),
            duration: 180.0,
            start: 0.0,
            play: true,
        };
        remote.send(Cmd::Load(Box::new(media)));
        let mut saw_position = false;
        loop {
            match rx.recv_timeout(Duration::from_secs(8)).expect("updates") {
                Update::Position { token: 7, position, playing: true, .. } => {
                    assert_eq!(position, 12.0);
                    saw_position = true;
                }
                Update::Ended { token: 7 } => break,
                Update::Position { .. } => {}
                other => panic!("{other:?}"),
            }
        }
        assert!(saw_position);
        let calls = calls.lock().unwrap().clone();
        // An APE file the renderer doesn't list goes as the MP3.
        assert!(calls.contains(&"SetAVTransportURI http://server/rest/stream?id=1&amp;format=mp3".to_string()), "{calls:?}");
        assert!(calls.contains(&"Play".to_string()));
    }
}
