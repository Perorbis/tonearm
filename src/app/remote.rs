//! Remote control through Tonearm Sync: this computer tells the server what plays, and plays,
//! pauses, skips, seeks and sets the volume as a remote asks (the web remote now, the phone app
//! later). Two threads do the talking: one sends what plays, one waits for commands.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::time::Duration;

use rune::Tx;

use super::App;
use crate::cloud::{self, Command, RemoteSong, RemoteState};

/// Seconds between sends while nothing changes, so the remote sees this computer online (the
/// server forgets it after 60).
const KEEP_ALIVE: f64 = 20.0;
/// Entries of the queue a remote sees.
const UP_NEXT: usize = 20;

pub struct Link {
    stop: Arc<AtomicBool>,
    tx: mpsc::Sender<RemoteState>,
    /// What was sent last, without the clock, and when (app clock).
    sent: Option<RemoteState>,
    sent_at: f64,
}

impl Drop for Link {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl App {
    /// What plays here, for a remote.
    pub fn remote_state(&self) -> RemoteState {
        let song = |s: &crate::subsonic::Song| RemoteSong { id: s.id.clone(), title: s.title.clone(), artist: s.artist_line().to_string(), album: s.album.clone() };
        RemoteState {
            playing: self.player.status.playing,
            position: (self.position_now() * 10.0).round() / 10.0,
            duration: f64::from(self.queue.current_item().map_or(0, |i| i.song.duration)),
            volume: if self.player.muted { 0.0 } else { self.player.volume },
            song: self.queue.current_item().map(|i| song(&i.song)),
            queue: self.queue.upcoming().iter().take(UP_NEXT).map(|i| song(&i.song)).collect(),
            index: self.queue.current,
            at: 0,
        }
    }

    /// Turns remote control on or off here.
    pub fn set_remote(&mut self, on: bool) {
        self.settings.stats_sync.remote = on;
        self.save_settings();
        if on {
            self.start_remote();
        } else {
            self.stop_remote();
        }
    }

    fn start_remote(&mut self) {
        if self.cloud.remote.is_some() || self.sync {
            return;
        }
        let sync = self.settings.stats_sync.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel::<RemoteState>();
        // Sends what plays: each change, and the last again now and then.
        {
            let (sync, stop) = (sync.clone(), stop.clone());
            let _ = std::thread::Builder::new().name("tonearm-remote-send".into()).spawn(move || {
                let mut last: Option<RemoteState> = None;
                while !stop.load(Ordering::Relaxed) {
                    match rx.recv_timeout(Duration::from_secs_f64(KEEP_ALIVE)) {
                        Ok(mut st) => {
                            while let Ok(newer) = rx.try_recv() {
                                st = newer;
                            }
                            last = Some(st);
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                    if let (Some(st), Ok(api)) = (&last, cloud::api(&sync)) {
                        let mut st = st.clone();
                        st.at = cloud::now_ms();
                        if cloud::publish_state(&api, &sync.device, &sync.device_name, &st).is_err() {
                            std::thread::sleep(Duration::from_secs(5));
                        }
                    }
                }
                if let Ok(api) = cloud::api(&sync) {
                    let _ = cloud::leave_remote(&api, &sync.device);
                }
            });
        }
        // Waits for commands.
        {
            let (stop, bus) = (stop.clone(), self.bus.clone());
            let _ = std::thread::Builder::new().name("tonearm-remote-wait".into()).spawn(move || {
                let mut after = 0;
                while !stop.load(Ordering::Relaxed) {
                    let Ok(api) = cloud::api(&sync) else { return };
                    match cloud::commands(&api, &sync.device, after) {
                        Ok(cmds) => {
                            for c in cmds {
                                after = after.max(c.id);
                                if !stop.load(Ordering::Relaxed) {
                                    bus.send(Box::new(move |s: &mut App| s.on_remote_command(c)));
                                }
                            }
                        }
                        // Not known to the server until the first state arrives.
                        Err(cloud::Error::NotFound) => std::thread::sleep(Duration::from_secs(2)),
                        Err(_) => std::thread::sleep(Duration::from_secs(10)),
                    }
                }
            });
        }
        self.cloud.remote = Some(Link { stop, tx, sent: None, sent_at: f64::NEG_INFINITY });
    }

    pub fn stop_remote(&mut self) {
        // Dropping the link stops its threads; the sender says goodbye to the server.
        self.cloud.remote = None;
    }

    /// From `poll`: sends what plays when it changed, or now and then.
    pub(super) fn remote_poll(&mut self, now: f64, tx: &mut Tx) {
        let wanted = self.has_feature(cloud::REMOTE) && self.settings.stats_sync.remote && !self.settings.server.is_empty();
        if wanted != self.cloud.remote.is_some() {
            if wanted {
                self.start_remote();
            } else {
                self.stop_remote();
            }
        }
        if self.cloud.remote.is_none() {
            return;
        }
        let st = self.remote_state();
        let Some(link) = self.cloud.remote.as_mut() else { return };
        // A position that only moved on with the song isn't news.
        let moved = |a: &RemoteState| {
            let expected = a.position + if a.playing { now - link.sent_at } else { 0.0 };
            (st.position - expected).abs() > 2.0
        };
        let changed = link.sent.as_ref().is_none_or(|a| {
            let mut b = st.clone();
            b.position = a.position;
            *a != b || moved(a)
        });
        if changed || now - link.sent_at >= KEEP_ALIVE {
            let _ = link.tx.send(st.clone());
            link.sent = Some(st);
            link.sent_at = now;
        }
        tx.wake_at(link.sent_at + KEEP_ALIVE);
    }

    fn on_remote_command(&mut self, c: Command) {
        let v = c.value.unwrap_or(0.0);
        match c.command.as_str() {
            "play" => self.resume(),
            "pause" => self.pause(),
            "toggle" => self.toggle_play(),
            "next" => self.next(),
            "previous" => self.previous(),
            "seek" => self.seek_to(v.max(0.0)),
            "volume" => self.set_volume(v as f32, true),
            // A position in the whole queue (`queue[i]` of the state is `index + 1 + i`).
            "play_index" if v >= 0.0 => self.play_index(v as usize),
            _ => {}
        }
        // The remote sees the result at once.
        if let Some(link) = self.cloud.remote.as_mut() {
            link.sent = None;
        }
    }
}
