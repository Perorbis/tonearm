//! Casting, the app's side: the speaker picker, and steering what plays to a speaker.
//!
//! The queue stays here. For Chromecast and UPnP the engine stops and the speaker fetches each
//! song from the server; its reports come back as the engine's events would (started, a tick a
//! second, ended, failed), so playback, scrobbles, history and the sleep timer don't need to
//! know. For AirPlay the engine plays on, into the speaker.

use rune::{TextEdit, Tx};

use super::App;
use crate::audio::{Event, Status};
use crate::i18n::{tr, trf};
use crate::cast::{Cmd, Device, Discovery, Kind, Media, Remote, Update};

pub struct Casting {
    pub device: Device,
    /// The session with a Chromecast or UPnP renderer; `None` for AirPlay.
    pub remote: Option<Remote>,
    pub connected: bool,
    /// What the speaker last said.
    pub status: Status,
}

#[derive(Default)]
pub struct CastPicker {
    pub open: bool,
    pub devices: Vec<Device>,
    pub discovery: Option<Discovery>,
    /// Still listening for answers until then (app clock).
    pub searching_until: f64,
    /// AirPlay speakers that turned Tonearm away for pairing this run, though they didn't say
    /// so when found: shown as needing it from then on.
    pub refused: std::collections::HashSet<String>,
    /// An AirPlay 2 speaker waiting for the code it shows (or its password).
    pub pairing: Option<Pairing>,
    /// What's typed for it (here, not in `Pairing`, so the field always has a place to edit).
    pub pairing_code: TextEdit,
}

/// Pairing with an AirPlay 2 speaker that asked for a code.
pub struct Pairing {
    pub device: Device,
    /// It asked for its password rather than showing a code.
    pub password: bool,
    /// The code is on its way to the speaker.
    pub busy: bool,
    pub error: Option<String>,
    /// Play on once paired (it was playing when the speaker asked).
    pub resume: bool,
}

/// The MIME type of a song file by its suffix, when the server didn't say.
fn mime_of(suffix: &str, content_type: &str) -> String {
    if !content_type.is_empty() {
        return content_type.to_string();
    }
    match suffix.to_ascii_lowercase().as_str() {
        "flac" => "audio/flac",
        "mp3" => "audio/mpeg",
        "m4a" | "mp4" | "aac" | "alac" => "audio/mp4",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "wav" => "audio/wav",
        "aiff" | "aif" => "audio/aiff",
        _ => "application/octet-stream",
    }
    .to_string()
}

/// Formats Google's Default Media Receiver plays; others go as MP3.
fn chromecast_plays(suffix: &str) -> bool {
    matches!(suffix.to_ascii_lowercase().as_str(), "flac" | "mp3" | "m4a" | "mp4" | "aac" | "ogg" | "oga" | "opus" | "wav" | "webm")
}

impl App {
    pub fn casting_remote(&self) -> bool {
        self.cast.as_ref().is_some_and(|c| c.remote.is_some())
    }

    /// The speaker's name while casting.
    pub fn cast_name(&self) -> Option<&str> {
        self.cast.as_ref().map(|c| c.device.name.as_str())
    }

    /// Opens or closes the speaker picker; opening looks for speakers.
    pub fn open_cast_menu(&mut self, _tx: &mut Tx) {
        if self.cast_picker.open {
            self.close_cast_picker();
        } else {
            self.cast_picker.open = true;
            self.search_speakers();
        }
    }

    pub fn close_cast_picker(&mut self) {
        self.cast_picker.open = false;
        self.cast_picker.pairing = None;
        // Nothing listens on the network while the picker is closed.
        self.cast_picker.discovery = None;
    }

    pub fn search_speakers(&mut self) {
        self.cast_picker.searching_until = self.clock + 6.0;
        let bus = self.bus.clone();
        let found = move |d: Device| bus.send(Box::new(move |s: &mut App| s.speaker_found(d)));
        match &self.cast_picker.discovery {
            Some(d) => d.search_again(found),
            None => self.cast_picker.discovery = Some(crate::cast::discover(found)),
        }
    }

    fn speaker_found(&mut self, mut d: Device) {
        d.needs_pairing |= self.cast_picker.refused.contains(&d.id);
        let list = &mut self.cast_picker.devices;
        match list.iter_mut().find(|x| x.id == d.id) {
            Some(x) => *x = d,
            None => list.push(d),
        }
        list.sort_by(|a, b| (a.kind as u8, a.name.to_lowercase()).cmp(&(b.kind as u8, b.name.to_lowercase())));
        if !self.cast_picker.open {
            self.quiet = true;
        }
    }

    /// Plays on `d` from here on, where the song is now.
    pub fn cast_to(&mut self, d: Device) {
        self.close_cast_picker();
        if !d.playable() {
            self.toast(trf("{name} asks for a password or pairing that Tonearm can't do", &[("name", &d.name)]));
            return;
        }
        if self.cast.as_ref().is_some_and(|c| c.device.id == d.id) {
            return;
        }
        self.stop_cast(false);
        let at = self.position_now();
        let playing = self.player.status.playing;
        let name = d.name.clone();
        if d.kind == Kind::AirPlay {
            self.engine.set_device(Some(d.airplay_output()));
            self.cast = Some(Casting { device: d, remote: None, connected: true, status: Status::default() });
            self.toast(trf("Playing on {name}", &[("name", &name)]));
            return;
        }
        self.engine.stop();
        let bus = self.bus.clone();
        let remote = Remote::connect(d.clone(), move |u| bus.send(Box::new(move |s: &mut App| s.on_cast(u))));
        self.cast = Some(Casting { device: d, remote: Some(remote), connected: false, status: Status::default() });
        self.toast(trf("Connecting to {name}…", &[("name", &name)]));
        if self.queue.current_item().is_some() {
            self.play_current(at, playing);
        }
    }

    /// The AirPlay 2 speaker being cast to asked for a code (`password`: its password): asks
    /// for it in the speaker picker.
    pub fn ask_pairing_code(&mut self, d: Device, password: bool, resume: bool) {
        // It isn't playing there yet after all.
        let playing = trf("Playing on {name}", &[("name", &d.name)]);
        self.toasts.retain(|t| t.text != playing);
        self.cast_picker.open = true;
        self.cast_picker.pairing_code = TextEdit::new("");
        self.cast_picker.pairing = Some(Pairing { device: d, password, busy: false, error: None, resume });
    }

    /// Sends the code typed in the picker to the speaker; casts to it once paired.
    pub fn submit_pairing_code(&mut self, tx: &mut Tx) {
        let code = self.cast_picker.pairing_code.text.trim().to_string();
        let Some(p) = &mut self.cast_picker.pairing else { return };
        if code.is_empty() || p.busy {
            return;
        }
        p.busy = true;
        p.error = None;
        let target = p.device.airplay_output();
        let target = target.strip_prefix("airplay://").unwrap_or(&target).to_string();
        let bus = self.bus.clone();
        let id = p.device.id.clone();
        let _ = std::thread::Builder::new().name("tonearm-airplay-pair".into()).spawn(move || {
            let result = crate::audio::raop::pair(&target, &code);
            bus.send(Box::new(move |s: &mut App| s.pairing_done(&id, result)));
        });
        tx.blur();
    }

    fn pairing_done(&mut self, id: &str, result: Result<(), String>) {
        let Some(p) = self.cast_picker.pairing.as_mut().filter(|p| p.device.id == id) else { return };
        p.busy = false;
        match result {
            Ok(()) => {
                let Some(p) = self.cast_picker.pairing.take() else { return };
                self.toast(trf("Paired with {name}", &[("name", &p.device.name)]));
                self.cast_to(p.device);
                if p.resume {
                    self.resume();
                }
            }
            Err(e) if e == crate::audio::raop::WRONG_PIN => {
                self.cast_picker.pairing_code = TextEdit::new("");
                let Some(p) = self.cast_picker.pairing.as_mut() else { return };
                p.error = Some(if p.password { tr("That password didn't work.") } else { tr("That code didn't work. Try again, or ask for a new one.") }.to_string());
            }
            Err(e) => p.error = Some(e.trim_start_matches("AirPlay:").trim().to_string()),
        }
    }

    /// Asks the speaker for a new code (casting again makes it show one).
    pub fn new_pairing_code(&mut self) {
        let Some(p) = self.cast_picker.pairing.take() else { return };
        let resume = p.resume;
        self.cast_to(p.device);
        if resume {
            self.resume();
        }
    }

    /// Back to this computer; `resume` carries on here where the speaker was.
    pub fn stop_cast(&mut self, resume: bool) {
        let Some(c) = self.cast.take() else { return };
        if c.remote.is_none() {
            self.engine.set_device(self.settings.device.clone());
            return;
        }
        let at = self.position_now();
        drop(c);
        self.player.status.token = None;
        if resume && self.queue.current_item().is_some() {
            self.play_current(at, false);
        }
    }

    /// Sends the current song to the speaker (from `play_current`).
    pub fn cast_load(&mut self, token: u64, song: &crate::subsonic::Song, at: f64, play: bool) {
        let Some(client) = self.client.clone() else { return };
        let Some(c) = &self.cast else { return };
        let host = c.device.host;
        let kind = c.device.kind;
        let reach = |u: String| crate::cast::reachable_url(&u, host);
        let mp3 = (reach(client.transcode_url(&song.id, "mp3", 320)), "audio/mpeg".to_string());
        let (url, mime) = match self.effective_transcode() {
            Some(tc) => (reach(client.transcode_url(&song.id, tc.format.param(), tc.bit_rate)), if tc.format == crate::config::Codec::Mp3 { "audio/mpeg".into() } else { "audio/ogg".into() }),
            None if kind == Kind::Chromecast && !chromecast_plays(&song.suffix) => mp3.clone(),
            None => (reach(client.stream_url(&song.id)), mime_of(&song.suffix, &song.content_type)),
        };
        let fallback = (url != mp3.0).then_some(mp3);
        let media = Media {
            token,
            url,
            mime,
            fallback,
            title: song.title.clone(),
            artist: song.artist_line().to_string(),
            album: song.album.clone(),
            art_url: if song.cover_art.is_empty() { String::new() } else { reach(client.cover_url(&song.cover_art, 600)) },
            duration: song.duration as f64,
            start: at,
            play,
        };
        if let Some(c) = &mut self.cast {
            c.status = Status { token: None, position: at, duration: song.duration as f64, playing: play, buffering: true, device: c.device.name.clone(), ..Default::default() };
            if let Some(r) = &c.remote {
                r.send(Cmd::Load(Box::new(media)));
            }
        }
    }

    /// Sends a command to the speaker, when one plays.
    pub fn cast_cmd(&self, cmd: Cmd) -> bool {
        match self.cast.as_ref().and_then(|c| c.remote.as_ref()) {
            Some(r) => {
                r.send(cmd);
                true
            }
            None => false,
        }
    }

    /// The speaker's state, shaped as the engine's.
    pub fn cast_status(&self) -> Option<Status> {
        self.cast.as_ref().filter(|c| c.remote.is_some()).map(|c| c.status.clone())
    }

    fn on_cast(&mut self, u: Update) {
        if !self.casting_remote() {
            return;
        }
        match u {
            Update::Connected => {
                if let Some(c) = &mut self.cast {
                    c.connected = true;
                }
            }
            Update::Position { token, position, duration, playing, buffering } => {
                let Some(c) = &mut self.cast else { return };
                let first = c.status.token != Some(token);
                c.status.token = Some(token);
                c.status.position = position;
                c.status.duration = duration;
                c.status.playing = playing;
                c.status.buffering = buffering;
                if !self.player.plays.contains_key(&token) {
                    return;
                }
                if first {
                    self.on_engine(Event::Started { token });
                    return;
                }
                // Paused or played from the speaker itself (or its remote).
                if playing != self.player.status.playing && !buffering {
                    self.player.status.playing = playing;
                    let dur = self.player.status.duration;
                    self.restart_bars(position, dur, playing);
                    self.update_media();
                    self.quiet = false;
                }
                self.on_engine(Event::Second { token, position });
                // A position that jumped (a seek on the speaker) moves the bar there.
                if (self.position_now() - position).abs() > 2.0 {
                    let dur = self.player.status.duration;
                    self.restart_bars(position, dur, playing);
                }
            }
            Update::Ended { token } => self.on_engine(Event::Ended { token }),
            Update::Failed { token, message } => self.on_engine(Event::Failed { token, message }),
            Update::Lost(message) => {
                let name = self.cast_name().unwrap_or(tr("the speaker")).to_string();
                self.toast(trf("Stopped casting to {name}: {message}", &[("name", &name), ("message", &message)]));
                self.stop_cast(true);
            }
        }
    }
}
