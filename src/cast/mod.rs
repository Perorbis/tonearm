//! Casting: finding speakers on the network and playing to them.
//!
//! - **Chromecast** and **UPnP/DLNA** renderers fetch songs from the server themselves; Tonearm
//!   tells them what to play and follows along ([`Remote`]). The app's queue, radio, scrobbles
//!   and history carry on as when playing here.
//! - **AirPlay** speakers get the audio from Tonearm: the engine plays as usual into an AirPlay
//!   output ([`crate::audio::raop`]) instead of the sound card, so gapless, crossfade and the
//!   EQ still apply.
//!
//! Discovery runs only while the cast panel is open: mDNS for Chromecast (`_googlecast._tcp`)
//! and AirPlay (`_raop._tcp`), SSDP for UPnP media renderers.

pub mod chromecast;
pub mod upnp;

use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::time::Duration;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    AirPlay,
    Chromecast,
    Upnp,
}

impl Kind {
    pub fn label(self) -> &'static str {
        match self {
            Kind::AirPlay => "AirPlay",
            Kind::Chromecast => "Chromecast",
            Kind::Upnp => "UPnP / DLNA",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Unique across kinds: the kind and the device's own id.
    pub id: String,
    pub name: String,
    pub kind: Kind,
    pub host: IpAddr,
    pub port: u16,
    /// The model, when the device says.
    pub model: String,
    /// UPnP: the device description's URL.
    pub location: String,
    /// AirPlay: AirPlay 1 won't do (the speaker asks for a password, a PIN or pairing).
    pub needs_pairing: bool,
    /// AirPlay: the speaker takes AirPlay 2 (with HomeKit pairing); its device id, which the
    /// keys Tonearm keeps after pairing with a code go by.
    pub airplay2: Option<String>,
}

impl Device {
    /// The engine's output name for an AirPlay speaker: AirPlay 2 when it takes it, AirPlay 1
    /// first when that works too (see `audio::raop`).
    pub fn airplay_output(&self) -> String {
        let how = match &self.airplay2 {
            None => String::new(),
            Some(id) if self.needs_pairing => format!(";ap2={id}"),
            Some(id) => format!(";ap2={id};ap1"),
        };
        format!("airplay://{}{how}/{}", SocketAddr::new(self.host, self.port), self.name)
    }

    /// Whether Tonearm can play on it.
    pub fn playable(&self) -> bool {
        !self.needs_pairing || self.airplay2.is_some()
    }
}

/// Finding speakers; stops when dropped.
pub struct Discovery {
    stop: Arc<AtomicBool>,
    mdns: Option<mdns_sd::ServiceDaemon>,
}

impl Drop for Discovery {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(d) = self.mdns.take() {
            let _ = d.shutdown();
        }
    }
}

impl Discovery {
    /// Asks UPnP renderers to answer again (mDNS keeps listening by itself).
    pub fn search_again(&self, found: impl Fn(Device) + Send + Sync + 'static) {
        let stop = self.stop.clone();
        let _ = std::thread::Builder::new().name("tonearm-ssdp".into()).spawn(move || upnp::search(&stop, &found));
    }
}

/// Starts looking; `found` gets each speaker as it answers (again when it changes).
pub fn discover(found: impl Fn(Device) + Send + Sync + 'static) -> Discovery {
    let found = Arc::new(found);
    let stop = Arc::new(AtomicBool::new(false));
    let mdns = mdns_sd::ServiceDaemon::new().ok();
    if let Some(d) = &mdns {
        for (ty, kind) in [("_googlecast._tcp.local.", Kind::Chromecast), ("_raop._tcp.local.", Kind::AirPlay)] {
            let Ok(rx) = d.browse(ty) else { continue };
            let (found, stop) = (found.clone(), stop.clone());
            let _ = std::thread::Builder::new().name("tonearm-mdns".into()).spawn(move || {
                while !stop.load(Ordering::Acquire) {
                    match rx.recv_timeout(Duration::from_millis(500)) {
                        Ok(mdns_sd::ServiceEvent::ServiceResolved(info)) => {
                            if let Some(dev) = from_mdns(&info, kind) {
                                found(dev);
                            }
                        }
                        Ok(_) => {}
                        Err(mdns_sd::RecvTimeoutError::Timeout) => {}
                        Err(_) => return,
                    }
                }
            });
        }
    }
    {
        let (found, stop) = (found.clone(), stop.clone());
        let _ = std::thread::Builder::new().name("tonearm-ssdp".into()).spawn(move || upnp::search(&stop, &*found));
    }
    Discovery { stop, mdns }
}

fn from_mdns(info: &mdns_sd::ResolvedService, kind: Kind) -> Option<Device> {
    let host = info.get_addresses_v4().into_iter().next().map(IpAddr::V4).or_else(|| info.get_addresses().iter().next().map(|a| a.to_ip_addr()))?;
    let instance = mdns_sd::instance_name_unescaped(info.get_fullname());
    let prop = |k: &str| info.get_property_val_str(k).unwrap_or("").to_string();
    match kind {
        Kind::Chromecast => {
            let name = prop("fn");
            let id = prop("id");
            Some(Device {
                id: format!("cc:{}", if id.is_empty() { instance.clone() } else { id }),
                name: if name.is_empty() { instance } else { name },
                kind,
                host,
                port: info.get_port(),
                model: prop("md"),
                location: String::new(),
                needs_pairing: false,
                airplay2: None,
            })
        }
        Kind::AirPlay => {
            // "AABBCCDDEEFF@Kitchen"
            let name = instance.split_once('@').map_or(instance.as_str(), |(_, n)| n).to_string();
            let et: Vec<String> = prop("et").split(',').map(|s| s.trim().to_string()).collect();
            // Unencrypted audio is what Tonearm sends; a password, a PIN or AirPlay 2 pairing
            // ("pw", "sf" bit 3, no "0" in "et") stops it.
            let sf = u64::from_str_radix(prop("sf").trim_start_matches("0x"), 16).unwrap_or(0);
            let needs_pairing = !et.iter().any(|e| e == "0") || prop("pw") == "true" || sf & 0x8 != 0;
            let features = features(&prop("ft"));
            // HomeKit pairing and encryption (Apple's test: any of these), and audio.
            let pairs = features & (1 << 38 | 1 << 43 | 1 << 46 | 1 << 48) != 0 && features & (1 << 9) != 0;
            let mac = instance.split_once('@').map(|(m, _)| m.to_string()).filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_hexdigit()));
            Some(Device {
                id: format!("ap:{instance}"),
                name,
                kind,
                host,
                port: info.get_port(),
                model: prop("am"),
                location: String::new(),
                needs_pairing,
                airplay2: if pairs { Some(mac.unwrap_or_else(|| instance.clone())) } else { None },
            })
        }
        Kind::Upnp => None,
    }
}

/// An AirPlay "ft"/"features" TXT value: "0x445F8A00,0x1C340" (low and high 32 bits).
fn features(ft: &str) -> u64 {
    let mut parts = ft.split(',').map(|p| u32::from_str_radix(p.trim().trim_start_matches("0x").trim_start_matches("0X"), 16).unwrap_or(0));
    let low = parts.next().unwrap_or(0);
    let high = parts.next().unwrap_or(0);
    u64::from(high) << 32 | u64::from(low)
}

/// A song for a renderer that fetches it itself.
#[derive(Clone, Debug, PartialEq)]
pub struct Media {
    /// The app's play token, so updates can say which play they're about.
    pub token: u64,
    pub url: String,
    /// The MIME type of what `url` serves.
    pub mime: String,
    /// A stream every renderer plays (MP3), when the first choice fails.
    pub fallback: Option<(String, String)>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub duration: f64,
    /// Seconds into the song to start at.
    pub start: f64,
    pub play: bool,
}

pub enum Cmd {
    Load(Box<Media>),
    Play,
    Pause,
    Seek(f64),
    /// 0..=1, as the volume slider.
    Volume(f32),
    Stop,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    /// The session is up (the receiver app runs, or the renderer answered).
    Connected,
    /// Where the play `token` is; sent when it changes and about every second while playing.
    Position { token: u64, position: f64, duration: f64, playing: bool, buffering: bool },
    /// `token` played to its end.
    Ended { token: u64 },
    /// `token` couldn't play there.
    Failed { token: u64, message: String },
    /// The connection to the speaker is gone.
    Lost(String),
}

/// A speaker playing what Tonearm tells it to, on a thread of its own. Dropping it stops the
/// speaker and ends the session.
pub struct Remote {
    tx: Sender<Cmd>,
}

impl Remote {
    pub fn connect(device: Device, report: impl Fn(Update) + Send + 'static) -> Remote {
        let (tx, rx) = mpsc::channel();
        let dev = device;
        let _ = std::thread::Builder::new().name("tonearm-cast".into()).spawn(move || match dev.kind {
            Kind::Chromecast => chromecast::run(&dev, rx, &report),
            Kind::Upnp => upnp::run(&dev, rx, &report),
            Kind::AirPlay => report(Update::Lost("AirPlay plays through the engine".into())),
        });
        Remote { tx }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
}

impl Drop for Remote {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// The address of this computer that `peer` reaches it at.
pub fn local_ip_toward(peer: IpAddr) -> Option<IpAddr> {
    let sock = UdpSocket::bind(if peer.is_ipv4() { SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0) } else { "[::]:0".parse().ok()? }).ok()?;
    sock.connect(SocketAddr::new(peer, 9)).ok()?;
    sock.local_addr().ok().map(|a| a.ip())
}

/// A server URL a speaker can reach: "localhost" means this computer, which the speaker
/// knows by its network address.
pub fn reachable_url(url: &str, peer: IpAddr) -> String {
    let Some(rest) = url.split_once("://").map(|(_, r)| r) else { return url.to_string() };
    let host_end = rest.find(['/', '?']).unwrap_or(rest.len());
    let authority = &rest[..host_end];
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !h.ends_with(']') || h.starts_with('[') => (h, Some(p)),
        _ => (authority, None),
    };
    let local = matches!(host, "localhost" | "127.0.0.1" | "[::1]") || host.starts_with("127.");
    if !local {
        return url.to_string();
    }
    let Some(ip) = local_ip_toward(peer) else { return url.to_string() };
    let ip = if ip.is_ipv6() { format!("[{ip}]") } else { ip.to_string() };
    let scheme = &url[..url.len() - rest.len()];
    format!("{scheme}{ip}{}{}", port.map(|p| format!(":{p}")).unwrap_or_default(), &rest[host_end..])
}

/// Text for XML.
pub fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_airplay_features() {
        // A HomePod's (as OwnTone lists it): AirPlay 2, HomeKit pairing.
        let f = features("0x4A7FCA00,0x3C356BD0");
        assert!(f & (1 << 9) != 0 && f & (1 << 48) != 0);
        assert_eq!(features("0x444F8A00"), 0x444F8A00);
        assert_eq!(features(""), 0);
    }

    #[test]
    fn airplay_targets_say_how() {
        let mut d = Device { id: "ap:AABBCCDDEEFF@Den".into(), name: "Den".into(), kind: Kind::AirPlay, host: "10.0.0.5".parse().unwrap(), port: 7000, model: String::new(), location: String::new(), needs_pairing: false, airplay2: None };
        assert_eq!(d.airplay_output(), "airplay://10.0.0.5:7000/Den");
        d.airplay2 = Some("AABBCCDDEEFF".into());
        assert_eq!(d.airplay_output(), "airplay://10.0.0.5:7000;ap2=AABBCCDDEEFF;ap1/Den");
        d.needs_pairing = true;
        assert_eq!(d.airplay_output(), "airplay://10.0.0.5:7000;ap2=AABBCCDDEEFF/Den");
        assert!(d.playable());
        d.airplay2 = None;
        assert!(!d.playable());
    }

    #[test]
    fn localhost_becomes_reachable() {
        let peer: IpAddr = "127.0.0.1".parse().unwrap();
        // Toward the loopback, this computer is the loopback: unchanged in form.
        assert!(reachable_url("http://localhost:4533/rest/stream?id=1", peer).starts_with("http://127.0.0.1:4533/rest/stream?id=1"));
        assert_eq!(reachable_url("https://music.example.com/rest/x?a=1", peer), "https://music.example.com/rest/x?a=1");
    }
}
