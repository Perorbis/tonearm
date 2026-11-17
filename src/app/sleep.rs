//! The sleep timer: stops the music after a while, at the end of the song or of the album,
//! fading out over the last seconds of a timed stop.

use super::App;
use crate::config::SleepAt;
use crate::i18n::{tr, trf};

/// Seconds a timed stop fades out over.
const FADE: f64 = 10.0;

impl App {
    /// Sets the timer (`None` turns it off).
    pub fn set_sleep(&mut self, at: Option<SleepAt>) {
        let was_fading = self.sleep_fading;
        self.sleep = at;
        self.sleep_fading = false;
        self.sleep_from = self.queue.current_item().map(|i| (i.id, i.song.album_id.clone()));
        if was_fading {
            self.apply_gain();
        }
        match at {
            None => self.toast(tr("Sleep timer off")),
            Some(SleepAt::Time(t)) => {
                let min = ((t - self.clock) / 60.0).round() as u64;
                let when = if min >= 60 && min % 60 == 0 {
                    trf("{hours} h", &[("hours", &(min / 60))])
                } else {
                    trf("{minutes} min", &[("minutes", &min)])
                };
                self.toast(trf("Sleep timer: stopping in {when}", &[("when", &when)]));
            }
            Some(SleepAt::EndOfSong) => self.toast(tr("Sleep timer: stopping after this song")),
            Some(SleepAt::EndOfAlbum) => self.toast(tr("Sleep timer: stopping after this album")),
        }
    }

    /// "23 min", "End of song": what the player bar shows while the timer runs.
    pub fn sleep_label(&self) -> Option<String> {
        Some(match self.sleep? {
            SleepAt::Time(t) => {
                let left = (t - self.clock).max(0.0);
                if left < 60.0 {
                    trf("{seconds}s", &[("seconds", &(left.ceil() as u64))])
                } else {
                    trf("{minutes} min", &[("minutes", &((left / 60.0).ceil() as u64))])
                }
            }
            SleepAt::EndOfSong => tr("End of song").into(),
            SleepAt::EndOfAlbum => tr("End of album").into(),
        })
    }

    /// From `poll`: fades the last seconds of a timed stop, and stops. Returns when to look
    /// again (seconds from now).
    pub fn sleep_tick(&mut self) -> Option<f64> {
        let Some(SleepAt::Time(t)) = self.sleep else { return None };
        let left = t - self.clock;
        if left <= 0.0 {
            self.stop_for_sleep();
            return None;
        }
        if left <= FADE && self.player.status.playing {
            self.sleep_fading = true;
            let v = if self.player.muted { 0.0 } else { self.player.volume };
            let k = (left / FADE) as f32;
            if !self.cast_cmd(crate::cast::Cmd::Volume(v * k)) {
                self.engine.set_gain(v * v * v * k * k);
            }
            return Some(0.1);
        }
        // The label counts minutes, then seconds.
        Some(if left > 60.0 { (left - FADE).min(left % 60.0 + 0.05).max(0.5) } else { 1.0_f64.min(left - FADE).max(0.1) })
    }

    /// A song started: the end of a song or an album may be what the timer waits for.
    pub fn sleep_on_started(&mut self) {
        let Some(at) = self.sleep else { return };
        let Some((id, album)) = self.sleep_from.clone() else { return };
        let Some(now) = self.queue.current_item() else { return };
        let done = match at {
            SleepAt::EndOfSong => now.id != id,
            SleepAt::EndOfAlbum => now.song.album_id != album,
            SleepAt::Time(_) => false,
        };
        if done {
            self.stop_for_sleep();
            self.seek_to(0.0);
        }
    }

    fn stop_for_sleep(&mut self) {
        self.sleep = None;
        self.pause();
        if self.sleep_fading {
            self.sleep_fading = false;
            self.apply_gain();
        }
        self.toast(tr("Sleep timer: stopped"));
    }
}
