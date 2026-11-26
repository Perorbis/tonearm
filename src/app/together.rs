//! Listening together through Tonearm Sync: one computer leads a session and the others,
//! joining with its code, play what it plays, where it plays it. Followers on the same library
//! (the same Navidrome server and account) play the song by its id; on another server, Tonearm
//! looks the song up by its title and artist.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use rune::{TextEdit, Tx};

use super::App;
use crate::cloud::{self, Member, Session, TogetherSong, TogetherState};
use crate::i18n::{tr, trf};
use crate::subsonic::Song;

/// Seconds between sends while nothing changes, so followers who drift come back in step and
/// the session stays open.
const KEEP_ALIVE: f64 = 30.0;
/// A follower further than this from the leader (seconds) seeks to it.
const DRIFT: f64 = 2.5;

pub struct Together {
    pub code: String,
    /// This computer leads.
    pub host: bool,
    /// The one leading (for a follower).
    pub leader: String,
    pub members: Vec<Member>,
    stop: Arc<AtomicBool>,
    /// The leader's sends.
    tx: Option<mpsc::Sender<TogetherState>>,
    sent: Option<TogetherState>,
    sent_at: f64,
    /// The follower's last state taken in.
    rev: u64,
    /// A song being looked up to follow (its id on the leader's side).
    finding: Option<String>,
}

impl Drop for Together {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl App {
    /// What plays here, for the followers.
    fn together_state(&self) -> TogetherState {
        let library = self.settings.tag();
        TogetherState {
            song: self.queue.current_item().map(|i| TogetherSong {
                id: i.song.id.clone(),
                title: i.song.title.clone(),
                artist: i.song.artist_line().to_string(),
                album: i.song.album.clone(),
                duration: i.song.duration,
                library: library.clone(),
            }),
            position: (self.position_now() * 10.0).round() / 10.0,
            playing: self.player.status.playing,
        }
    }

    /// Starts a session this computer leads.
    pub fn start_together(&mut self) {
        if self.cloud.together.is_some() || self.cloud.together_busy {
            return;
        }
        self.cloud.together_busy = true;
        self.cloud.together_error = None;
        let sync = self.settings.stats_sync.clone();
        self.in_background(
            move || cloud::start_together(&cloud::api(&sync)?, &sync.device_name, &sync.device),
            |s: &mut App, r: Result<String, String>| {
                s.cloud.together_busy = false;
                match r {
                    Ok(code) => {
                        s.begin_together(code, true, String::new());
                        s.toast(tr("Session started: share its code"));
                    }
                    Err(e) => s.cloud.together_error = Some(e),
                }
            },
        );
    }

    /// Joins the session whose code was typed.
    pub fn join_together(&mut self) {
        let code = cloud::format_code(&self.cloud.together_code.text);
        if code.len() != 7 {
            self.cloud.together_error = Some(tr("A session's code has six letters and numbers.").into());
            return;
        }
        if self.cloud.together.is_some() || self.cloud.together_busy {
            return;
        }
        self.cloud.together_busy = true;
        self.cloud.together_error = None;
        let sync = self.settings.stats_sync.clone();
        let c = code.clone();
        self.in_background(
            move || cloud::join_together(&cloud::api(&sync)?, &c, &sync.device_name, &sync.device),
            move |s: &mut App, r: Result<String, String>| {
                s.cloud.together_busy = false;
                match r {
                    Ok(leader) => {
                        s.cloud.together_code = TextEdit::new("");
                        s.toast(trf("Listening with {name}", &[("name", &leader)]));
                        s.begin_together(code, false, leader);
                    }
                    Err(e) => s.cloud.together_error = Some(e),
                }
            },
        );
    }

    fn begin_together(&mut self, code: String, host: bool, leader: String) {
        let sync = self.settings.stats_sync.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let mut tx = None;
        if host {
            let (stx, rx) = mpsc::channel::<TogetherState>();
            tx = Some(stx);
            let (sync, stop, code) = (sync.clone(), stop.clone(), code.clone());
            let _ = std::thread::Builder::new().name("tonearm-together-send".into()).spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let Ok(mut st) = rx.recv() else { break };
                    while let Ok(newer) = rx.try_recv() {
                        st = newer;
                    }
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if let Ok(api) = cloud::api(&sync) {
                        let _ = cloud::send_together(&api, &code, &sync.device, &st);
                    }
                }
            });
        }
        // Everyone waits for news: the followers for what to play, everyone for who's there.
        {
            let (stop, bus, code) = (stop.clone(), self.bus.clone(), code.clone());
            let _ = std::thread::Builder::new().name("tonearm-together-wait".into()).spawn(move || {
                let mut after = 0;
                let mut failed = 0;
                while !stop.load(Ordering::Relaxed) {
                    let Ok(api) = cloud::api(&sync) else { return };
                    match cloud::poll_together(&api, &code, &sync.device, after) {
                        Ok(session) => {
                            failed = 0;
                            after = after.max(session.rev);
                            let ended = session.ended;
                            let got = Instant::now();
                            if !stop.load(Ordering::Relaxed) {
                                bus.send(Box::new(move |s: &mut App| s.on_together(session, got)));
                            }
                            if ended {
                                return;
                            }
                        }
                        Err(cloud::Error::NotFound) => {
                            let session = Session { ended: true, ..Default::default() };
                            bus.send(Box::new(move |s: &mut App| s.on_together(session, Instant::now())));
                            return;
                        }
                        Err(_) => {
                            // A follower away too long (asleep, offline) has dropped out: it joins again.
                            failed += 1;
                            if !host && failed >= 2 {
                                let _ = cloud::join_together(&api, &code, &sync.device_name, &sync.device);
                            }
                            std::thread::sleep(Duration::from_secs(5));
                        }
                    }
                }
            });
        }
        self.cloud.together = Some(Together { code, host, leader, members: Vec::new(), stop, tx, sent: None, sent_at: f64::NEG_INFINITY, rev: 0, finding: None });
    }

    /// Leaves the session, or ends it for everyone when this computer leads.
    pub fn leave_together(&mut self) {
        let Some(t) = self.cloud.together.take() else { return };
        let sync = self.settings.stats_sync.clone();
        let (code, host) = (t.code.clone(), t.host);
        drop(t);
        let _ = std::thread::Builder::new().name("tonearm-together-leave".into()).spawn(move || {
            if let Ok(api) = cloud::api(&sync) {
                let _ = cloud::leave_together(&api, &code, &sync.device, host);
            }
        });
    }

    /// From `poll`: the leader sends what plays when it changes, or now and then.
    pub(super) fn together_poll(&mut self, now: f64, tx: &mut Tx) {
        if self.cloud.together.as_ref().is_none_or(|t| !t.host) {
            return;
        }
        let st = self.together_state();
        let Some(t) = self.cloud.together.as_mut() else { return };
        let changed = t.sent.as_ref().is_none_or(|a| {
            let expected = a.position + if a.playing { now - t.sent_at } else { 0.0 };
            a.song != st.song || a.playing != st.playing || (st.position - expected).abs() > DRIFT
        });
        if changed || now - t.sent_at >= KEEP_ALIVE {
            if let Some(sender) = &t.tx {
                let _ = sender.send(st.clone());
            }
            t.sent = Some(st);
            t.sent_at = now;
        }
        tx.wake_at(t.sent_at + KEEP_ALIVE);
    }

    fn on_together(&mut self, session: Session, got: Instant) {
        let Some(t) = self.cloud.together.as_mut() else { return };
        if session.ended {
            let host = t.host;
            self.cloud.together = None;
            if !host {
                self.toast(tr("The session ended"));
            }
            return;
        }
        let joined: Vec<String> = session.members.iter().filter(|m| !t.members.iter().any(|o| o.device == m.device) && !m.host).map(|m| m.name.clone()).collect();
        t.members = session.members.clone();
        if t.host {
            for name in joined {
                self.toast(trf("{name} is listening with you", &[("name", &name)]));
            }
            return;
        }
        if session.rev <= t.rev {
            return;
        }
        t.rev = session.rev;
        self.follow(session, got);
    }

    /// Plays what the leader plays, where it plays it.
    fn follow(&mut self, session: Session, got: Instant) {
        let Some(state) = session.state.clone() else { return };
        let target = move || session.position_now() + got.elapsed().as_secs_f64();
        let Some(song) = state.song.clone() else {
            if self.player.status.playing {
                self.pause();
            }
            return;
        };
        let here = self.queue.current_item().map(|i| i.song.clone());
        let same = here.as_ref().is_some_and(|h| if song.library == self.settings.tag() { h.id == song.id } else { h.title.eq_ignore_ascii_case(&song.title) && h.artist_line().eq_ignore_ascii_case(&song.artist) });
        if same {
            if (self.position_now() - target()).abs() > DRIFT {
                self.seek_to(target());
            }
            match (state.playing, self.player.status.playing) {
                (true, false) => self.resume(),
                (false, true) => self.pause(),
                _ => {}
            }
            return;
        }
        if let Some(t) = self.cloud.together.as_mut() {
            if t.finding.as_deref() == Some(&song.id) {
                return;
            }
            t.finding = Some(song.id.clone());
        }
        let same_library = song.library == self.settings.tag();
        let wanted = song.clone();
        self.fetch(
            move |c| if same_library { c.song(&wanted.id).map(Some) } else { c.search(&format!("{} {}", wanted.artist, wanted.title), 0, 0, 20).map(|r| best_match(&r.songs, &wanted)) },
            move |s: &mut App, r: Result<Option<Song>, String>| {
                let Some(t) = s.cloud.together.as_mut() else { return };
                if t.finding.as_deref() != Some(&song.id) {
                    return;
                }
                t.finding = None;
                match r {
                    Ok(Some(found)) => {
                        s.play_songs(vec![found], 0, tr("Listen Together"), false);
                        let at = target();
                        if at > 1.0 {
                            s.seek_to(at);
                        }
                        if !state.playing {
                            s.pause();
                        }
                    }
                    Ok(None) => s.toast(trf("{title} by {artist} isn't on your server", &[("title", &song.title), ("artist", &song.artist)])),
                    Err(e) => s.toast(trf("Couldn't follow the session: {e}", &[("e", &e)])),
                }
            },
        );
    }
}

/// The song in `found` that is `wanted`: the same title and artist, the closest length.
fn best_match(found: &[Song], wanted: &TogetherSong) -> Option<Song> {
    let norm = |s: &str| s.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect::<String>();
    let (title, artist) = (norm(&wanted.title), norm(&wanted.artist));
    found
        .iter()
        .filter(|s| norm(&s.title) == title && (norm(s.artist_line()).contains(&artist) || artist.contains(&norm(s.artist_line()))))
        .min_by_key(|s| (i64::from(s.duration) - i64::from(wanted.duration)).abs())
        .cloned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_same_song_on_another_server() {
        let song = |id: &str, title: &str, artist: &str, d: u32| Song { id: id.into(), title: title.into(), artist: artist.into(), duration: d, ..Default::default() };
        let found = [song("1", "Hey Jude (Live)", "The Beatles", 400), song("2", "Hey Jude", "The Beatles", 431), song("3", "Hey Jude", "Beatles", 240), song("4", "hey jude", "The Beatles", 236)];
        let wanted = TogetherSong { id: "x".into(), title: "Hey Jude".into(), artist: "The Beatles".into(), duration: 237, ..Default::default() };
        assert_eq!(best_match(&found, &wanted).unwrap().id, "4");
        assert!(best_match(&found[..1], &wanted).is_none());
    }
}
