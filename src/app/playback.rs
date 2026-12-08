//! Playing the queue: the engine, gapless preloads, radio, scrobbles and the system controls.

use super::App;
use crate::audio::{Event, TrackRequest};
use crate::config::ReplayGainMode;
use crate::i18n::{tr, trf};
use crate::media::NowPlaying;
use crate::queue::Repeat;
use crate::subsonic::{Client, Song};

/// The bar's height in the player and in Now Playing.
pub const BAR_H: f32 = 4.0;
pub const BIG_BAR_H: f32 = 5.0;

/// A song counts as listened after half of it, or four minutes.
fn scrobble_after(duration: f64) -> f64 {
    (duration / 2.0).clamp(1.0, 240.0)
}

impl App {
    fn request(&mut self, item_id: u64, song: &Song) -> Option<TrackRequest> {
        let client = self.client.as_ref()?;
        self.player.next_play += 1;
        let token = self.player.next_play;
        self.player.plays.insert(token, item_id);
        if self.player.plays.len() > 64 {
            let keep = token.saturating_sub(32);
            self.player.plays.retain(|t, _| *t >= keep);
        }
        let (url, ext) = self.stream_for(client, song);
        let local = url.starts_with("file://");
        match self.effective_transcode().filter(|_| !local) {
            Some(tc) => {
                self.player.transcodes.insert(token, tc);
            }
            None => {
                self.player.transcodes.remove(&token);
            }
        }
        self.player.transcodes.retain(|t, _| *t + 64 > token);
        Some(TrackRequest {
            token,
            url,
            // A file this player can't decode plays as a transcode (one already is).
            fallback_url: (self.effective_transcode().is_none() && !local).then(|| client.transcode_url(&song.id, "mp3", 320)),
            ext,
            gain: self.replay_gain(song),
            duration: song.duration as f64,
            crossfade: false,
        })
    }

    /// The stream for a song and the decoder's format hint: the original file, or the
    /// transcode the settings ask for.
    fn stream_for(&self, client: &Client, song: &Song) -> (String, String) {
        if let Some((path, ext)) = self.offline.file(&song.id) {
            return (format!("file://{}", path.display()), ext);
        }
        match self.effective_transcode() {
            Some(tc) => (client.transcode_url(&song.id, tc.format.param(), tc.bit_rate), tc.format.param().to_string()),
            None => (client.stream_url(&song.id), song.suffix.clone()),
        }
    }

    /// The connection became metered or unmetered: songs from the next one on stream in the
    /// matching quality.
    pub fn set_metered(&mut self, metered: bool) {
        if self.metered == metered {
            self.quiet = true;
            return;
        }
        let before = self.effective_transcode();
        self.metered = metered;
        let now = self.effective_transcode();
        if before != now && self.client.is_some() {
            self.preload_next();
            self.toast(match (metered, now) {
                (true, Some(tc)) => trf("Mobile internet: streaming {format} to save data", &[("format", &tc.label())]),
                (false, None) => tr("Back on an unmetered connection: streaming originals").to_string(),
                (_, Some(tc)) => trf("Streaming {format}", &[("format", &tc.label())]),
                (_, None) => tr("Streaming originals").to_string(),
            });
        }
    }

    /// The transcode streams use now: the metered one on mobile internet, else the usual one.
    pub fn effective_transcode(&self) -> Option<crate::config::Transcode> {
        if self.metered { self.settings.metered.or(self.settings.transcode) } else { self.settings.transcode }
    }

    /// Changes the stream quality: songs from the next one on use it; the downloads ahead start
    /// over in the new format.
    pub fn set_transcode(&mut self, tc: Option<crate::config::Transcode>) {
        if self.settings.transcode == tc {
            return;
        }
        self.settings.transcode = tc;
        self.save_settings();
        self.preload_next();
    }

    fn replay_gain(&self, song: &Song) -> f32 {
        let rg = &song.replay_gain;
        let (gain, peak) = match self.settings.replay_gain {
            ReplayGainMode::Off => return 1.0,
            ReplayGainMode::Track => (rg.track_gain.or(rg.album_gain), rg.track_peak.or(rg.album_peak)),
            ReplayGainMode::Album => (rg.album_gain.or(rg.track_gain), rg.album_peak.or(rg.track_peak)),
        };
        let g = gain.map_or(1.0, |db| 10f32.powf(db / 20.0));
        // Never louder than the peak allows.
        match peak.filter(|p| *p > 0.0) {
            Some(p) => g.min(1.0 / p),
            None => g.min(1.0),
        }
    }

    /// The slider position as a gain: a cubic curve, close to how loudness is heard.
    pub fn apply_gain(&mut self) {
        let v = if self.player.muted { 0.0 } else { self.player.volume };
        // A Chromecast or UPnP speaker takes the slider's position as its own volume.
        if !self.cast_cmd(crate::cast::Cmd::Volume(v)) {
            self.engine.set_gain(v * v * v);
        }
    }

    pub fn set_volume(&mut self, v: f32, save: bool) {
        self.player.volume = v.clamp(0.0, 1.0);
        self.player.muted = false;
        self.apply_gain();
        if save {
            self.settings.volume = self.player.volume;
            self.settings.muted = false;
            self.save_settings();
        }
    }

    pub fn toggle_mute(&mut self) {
        self.player.muted = !self.player.muted;
        self.apply_gain();
        self.settings.muted = self.player.muted;
        self.save_settings();
    }

    /// Plays `songs` from `start`, as a new queue.
    pub fn play_songs(&mut self, songs: Vec<Song>, start: usize, source: impl Into<String>, shuffle: bool) {
        if songs.is_empty() {
            return;
        }
        let start = if shuffle && start == 0 { (self.clock_seed() as usize) % songs.len() } else { start };
        self.queue.set(songs, start, source, shuffle);
        self.play_current(0.0, true);
        self.queue_changed();
    }

    fn clock_seed(&self) -> u64 {
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(7, |d| d.subsec_nanos() as u64)
    }

    pub fn play_next(&mut self, songs: Vec<Song>) {
        let n = songs.len();
        let was_empty = self.queue.is_empty();
        self.queue.play_next(songs);
        if was_empty {
            self.play_current(0.0, true);
        } else {
            self.preload_next();
        }
        self.toast(if n == 1 { tr("Added to the front of the queue").to_string() } else { trf("Added {n} songs to the front of the queue", &[("n", &n)]) });
        self.queue_changed();
    }

    pub fn add_to_queue(&mut self, songs: Vec<Song>) {
        let n = songs.len();
        let was_empty = self.queue.is_empty();
        self.queue.append(songs);
        if was_empty {
            self.play_current(0.0, true);
        } else {
            self.preload_next();
        }
        self.toast(if n == 1 { tr("Added to the end of the queue").to_string() } else { trf("Added {n} songs to the end of the queue", &[("n", &n)]) });
        self.queue_changed();
    }

    /// Plays the queue entry at `index`.
    pub fn play_index(&mut self, index: usize) {
        if index < self.queue.len() {
            self.queue.current = Some(index);
            self.play_current(0.0, true);
            self.queue_changed();
        }
    }

    /// Loads the current entry at `at` seconds, playing or paused.
    pub fn play_current(&mut self, at: f64, play: bool) {
        let Some(item) = self.queue.current_item().cloned() else {
            self.out_stop();
            return;
        };
        let Some(req) = self.request(item.id, &item.song) else { return };
        self.player.loading = true;
        self.player.scrobbled = false;
        self.player.recorded = false;
        self.player.position = at;
        self.player.status.playing = play;
        self.player.status.position = at;
        self.player.status.duration = item.song.duration as f64;
        self.player.elapsed.set(fmt_time(at));
        self.restart_bars(at, item.song.duration as f64, false);
        if self.casting_remote() {
            self.cast_load(req.token, &item.song, at, play);
        } else {
            self.engine.load(req, at, play);
        }
        self.preload_next();
        self.lyrics_for_current();
    }

    /// A resumed queue: ready at its saved place, not playing.
    pub fn cue_current(&mut self, at: f64) {
        self.play_current(at, false);
    }

    /// Lines up what follows the current song: the next one gaplessly, and as many after it as
    /// the settings download ahead.
    pub fn preload_next(&mut self) {
        let mut reqs = Vec::new();
        // A speaker fetching songs itself needs nothing downloaded here.
        if self.casting_remote() {
            self.engine.preload(reqs);
            return;
        }
        let Some(next) = self.queue.next_index() else {
            self.engine.preload(reqs);
            return;
        };
        if let Some(item) = self.queue.items().get(next).cloned()
            && let Some(mut req) = self.request(item.id, &item.song)
        {
            // Crossfade between songs, never within an album: its tracks are meant to flow.
            let album = self.queue.current_item().map(|i| i.song.album_id.clone()).unwrap_or_default();
            req.crossfade = self.settings.crossfade > 0 && (album.is_empty() || album != item.song.album_id);
            reqs.push(req);
        }
        let ahead = self.settings.prefetch.clamp(1, 50) as usize - 1;
        if ahead > 0 && self.queue.repeat != crate::queue::Repeat::One {
            let len = self.queue.len();
            let current = self.queue.current_item().map(|i| i.song.id.clone());
            let mut seen: std::collections::HashSet<String> = reqs.iter().map(|r| r.url.clone()).collect();
            let wrap = self.queue.repeat == crate::queue::Repeat::All;
            let mut i = next;
            for _ in 0..len {
                if reqs.len() > ahead {
                    break;
                }
                i += 1;
                if i >= len {
                    if !wrap {
                        break;
                    }
                    i = 0;
                }
                let Some(item) = self.queue.items().get(i) else { break };
                if current.as_deref() == Some(item.song.id.as_str()) {
                    continue;
                }
                if let Some(req) = self.prefetch_request(&item.song)
                    && seen.insert(req.url.clone())
                {
                    reqs.push(req);
                }
            }
        }
        self.engine.preload(reqs);
    }

    /// A song to download ahead of time: no play of its own (token 0), matched by its URL
    /// when it plays.
    fn prefetch_request(&self, song: &Song) -> Option<TrackRequest> {
        let client = self.client.as_ref()?;
        let (url, ext) = self.stream_for(client, song);
        Some(TrackRequest {
            token: 0,
            url,
            fallback_url: None,
            ext,
            gain: self.replay_gain(song),
            duration: song.duration as f64,
            crossfade: false,
        })
    }

    pub fn toggle_play(&mut self) {
        if self.player.status.playing { self.pause() } else { self.resume() }
    }

    pub fn pause(&mut self) {
        if !self.cast_cmd(crate::cast::Cmd::Pause) {
            self.engine.pause();
        }
        self.player.status.playing = false;
        let (pos, dur) = (self.player.position, self.player.status.duration);
        self.restart_bars(pos, dur, false);
        self.update_media();
    }

    pub fn resume(&mut self) {
        if self.queue.current_item().is_none() {
            return;
        }
        if self.player.status.token.is_none() || self.player.status.error.is_some() {
            // Nothing loaded (the queue ended, or a song failed): start over here.
            let at = if self.player.position + 1.0 >= self.player.status.duration { 0.0 } else { self.player.position };
            self.play_current(at, true);
            return;
        }
        if !self.cast_cmd(crate::cast::Cmd::Play) {
            self.engine.play();
        }
        self.player.status.playing = true;
        let (pos, dur) = (self.player.position, self.player.status.duration);
        self.restart_bars(pos, dur, true);
        self.update_media();
    }

    pub fn next(&mut self) {
        match self.queue.skip_index() {
            Some(i) => {
                self.queue.current = Some(i);
                self.play_current(0.0, true);
                self.queue_changed();
            }
            None if self.queue.radio_seed.is_some() => self.extend_radio(true),
            None => {}
        }
    }

    /// Back to the start of the song, or to the one before when near its start.
    pub fn previous(&mut self) {
        if self.player.position > 4.0 {
            self.seek_to(0.0);
            return;
        }
        if let Some(i) = self.queue.prev_index() {
            self.queue.current = Some(i);
            self.play_current(0.0, true);
            self.queue_changed();
        } else {
            self.seek_to(0.0);
        }
    }

    pub fn seek_to(&mut self, secs: f64) {
        let dur = self.player.status.duration;
        let secs = secs.clamp(0.0, (dur - 0.25).max(0.0));
        if self.player.status.token.is_none() {
            self.play_current(secs, false);
            return;
        }
        if !self.cast_cmd(crate::cast::Cmd::Seek(secs)) {
            self.engine.seek(secs);
        }
        self.player.position = secs;
        self.player.status.position = secs;
        self.player.elapsed.set(fmt_time(secs));
        let playing = self.player.status.playing;
        self.restart_bars(secs, dur, playing);
        self.update_media();
    }

    pub fn toggle_shuffle(&mut self) {
        self.queue.toggle_shuffle();
        self.preload_next();
        self.queue_changed();
    }

    pub fn cycle_repeat(&mut self) {
        self.queue.repeat = self.queue.repeat.next();
        self.preload_next();
    }

    /// Moves a queued entry to right after what plays.
    pub fn move_up_next(&mut self, id: u64) {
        let to = self.queue.current.map_or(0, |c| c + 1);
        let from = self.queue.index_of(id);
        if from.is_none() || Some(id) == self.queue.current_item().map(|i| i.id) {
            return;
        }
        let to = if from.is_some_and(|f| f < to) { to - 1 } else { to };
        self.queue.move_to(id, to);
        self.preload_next();
        self.queue_changed();
    }

    /// Moves a queued entry to the end of the queue.
    pub fn move_to_end(&mut self, id: u64) {
        if self.queue.index_of(id).is_none() || Some(id) == self.queue.current_item().map(|i| i.id) {
            return;
        }
        let last = self.queue.len().saturating_sub(1);
        self.queue.move_to(id, last);
        self.preload_next();
        self.queue_changed();
    }

    pub fn remove_from_queue(&mut self, id: u64) {
        let was_current = self.queue.current_item().map(|i| i.id) == Some(id);
        self.queue.remove(id);
        if was_current {
            if self.queue.current_item().is_some() {
                let playing = self.player.status.playing;
                self.play_current(0.0, playing);
            } else {
                self.out_stop();
                self.player.status = Default::default();
            }
        } else {
            self.preload_next();
        }
        self.queue_changed();
    }

    pub fn clear_queue(&mut self) {
        self.queue.clear_upcoming();
        self.preload_next();
        self.queue_changed();
    }

    /// Plays songs like `seed`: the server's similar songs, else the artist's and the genre's.
    pub fn start_radio(&mut self, seed: Song) {
        let title = seed.title.clone();
        self.toast(trf("Starting radio from {title}", &[("title", &title)]));
        let s0 = seed.clone();
        self.fetch(move |c| radio_songs(c, &s0, 60), move |s, r| match r {
            Ok(mut songs) => {
                songs.retain(|x| x.id != seed.id);
                songs.insert(0, seed.clone());
                s.play_songs(songs, 0, trf("Radio · {title}", &[("title", &title)]), false);
                s.queue.radio_seed = Some(seed);
            }
            Err(e) => s.toast(trf("Couldn't start the radio: {e}", &[("e", &e)])),
        });
    }

    /// Radio from an artist: their top songs mixed with similar ones.
    pub fn artist_radio(&mut self, artist_id: &str, name: &str) {
        let (id, name) = (artist_id.to_string(), name.to_string());
        let label = trf("Radio · {name}", &[("name", &name)]);
        self.fetch(
            move |c| {
                let mut songs = c.similar_songs(&id, 60).unwrap_or_default();
                if songs.len() < 10 {
                    songs.extend(c.top_songs(&name, 20).unwrap_or_default());
                    let artist = c.artist(&id)?;
                    for album in artist.albums.iter().take(6) {
                        songs.extend(c.album(&album.id).map(|a| a.songs).unwrap_or_default());
                    }
                }
                Ok(songs)
            },
            move |s, r| match r {
                Ok(mut songs) if !songs.is_empty() => {
                    dedupe(&mut songs);
                    let seed = songs[0].clone();
                    s.play_songs(songs, 0, label, true);
                    s.queue.radio_seed = Some(seed);
                }
                Ok(_) => s.toast(tr("Nothing found for this radio")),
                Err(e) => s.toast(trf("Couldn't start the radio: {e}", &[("e", &e)])),
            },
        );
    }

    /// The radio is running out: add more songs like the seed.
    fn extend_radio(&mut self, play_when_done: bool) {
        let Some(seed) = self.queue.radio_seed.clone() else { return };
        let last = self.queue.items().last().map(|i| i.song.clone()).unwrap_or(seed);
        self.fetch(move |c| radio_songs(c, &last, 40), move |s, r| {
            if let Ok(mut songs) = r {
                let have: std::collections::HashSet<String> = s.queue.items().iter().map(|i| i.song.id.clone()).collect();
                songs.retain(|x| !have.contains(&x.id));
                if songs.is_empty() {
                    return;
                }
                let at_end = s.queue.next_index().is_none();
                s.queue.append(songs);
                if play_when_done && at_end {
                    s.next();
                } else {
                    s.preload_next();
                }
                s.queue_changed();
            }
        });
    }

    pub(super) fn on_engine(&mut self, e: Event) {
        match e {
            Event::Started { token } => {
                self.session.plays += 1;
                let sleep_check = self.sleep.is_some();
                self.player.loading = false;
                self.player.failures = 0;
                self.player.status.error = None;
                self.player.status.token = Some(token);
                if let Some(index) = self.player.plays.get(&token).and_then(|id| self.queue.index_of(*id)) {
                    let moved = self.queue.current != Some(index);
                    self.queue.current = Some(index);
                    if moved {
                        self.queue.revision += 1;
                        self.queue_changed();
                        self.lyrics_for_current();
                    }
                }
                self.player.scrobbled = false;
                self.player.recorded = false;
                let st = self.out_status();
                let at = if st.token == Some(token) { st.position } else { 0.0 };
                self.player.position = at;
                self.start_listen(at);
                self.player.status = st;
                self.player.status.token = Some(token);
                let dur = self.queue.current_item().map_or(self.player.status.duration, |i| {
                    if self.player.status.duration > 0.0 { self.player.status.duration } else { i.song.duration as f64 }
                });
                self.player.status.duration = dur;
                let playing = self.player.status.playing;
                self.player.elapsed.set(fmt_time(at));
                self.restart_bars(at, dur, playing);
                self.preload_next();
                if self.queue.radio_seed.is_some() && self.queue.upcoming().len() < 5 {
                    self.extend_radio(false);
                }
                if let (Some(item), true) = (self.queue.current_item().cloned(), self.settings.scrobble) {
                    let id = item.song.id.clone();
                    self.fire(tr("Now playing"), move |c| c.scrobble(&id, false, None));
                }
                self.update_media();
                if sleep_check {
                    self.sleep_on_started();
                }
            }
            Event::Second { token, position } => {
                // The time label and the bar move without the view; only what else changes asks.
                self.quiet = true;
                if self.player.status.token != Some(token) {
                    return;
                }
                if self.player.status.playing {
                    self.session.listened += 1.0;
                    if let Some(l) = &mut self.listening {
                        l.secs += 1;
                    }
                }
                self.player.position = position;
                self.player.elapsed.set(fmt_time(position));
                // Follow the audio clock, which the app's clock drifts from slowly.
                if self.player.anchor.playing {
                    self.player.anchor.pos = position;
                    self.player.anchor.at = self.clock;
                }
                // A fresh status every second keeps the format, device and buffer readouts true.
                let st = self.out_status();
                if st.token == Some(token) {
                    let changed = st.output_rate != self.player.status.output_rate || st.resampling != self.player.status.resampling || st.device != self.player.status.device;
                    let duration = if st.duration > 0.0 { st.duration } else { self.player.status.duration };
                    self.player.status = crate::audio::Status { duration, ..st };
                    // The bar went still if the song started before its sound did (the engine
                    // said "not playing" then), or learnt its length late: it follows again.
                    let a = self.player.anchor;
                    if a.playing != st.playing || (a.dur - duration).abs() > 0.5 {
                        self.restart_bars(position, duration, st.playing);
                        self.quiet = false;
                    }
                    if changed {
                        self.queue.revision += 1;
                        self.quiet = false;
                    }
                }
                let dur = self.player.status.duration;
                if !self.player.scrobbled && self.settings.scrobble && position >= scrobble_after(dur) {
                    self.player.scrobbled = true;
                    if let Some(item) = self.queue.current_item() {
                        let id = item.song.id.clone();
                        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
                        self.fire(tr("Scrobble"), move |c| c.scrobble(&id, true, Some(at)));
                    }
                }
                if position >= scrobble_after(dur)
                    && let Some(l) = &mut self.listening
                {
                    l.counted = true;
                }
                if !self.player.recorded && self.settings.history && position >= scrobble_after(dur) {
                    self.player.recorded = true;
                    if let Some(song) = self.queue.current_item().map(|i| i.song.clone()) {
                        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
                        self.history.record(&song, at);
                        if self.route == super::Route::History {
                            self.quiet = false;
                        }
                    }
                }
                if (position as u64).is_multiple_of(15) {
                    self.update_media();
                }
            }
            Event::Ended { .. } => {
                self.finish_listen();
                // Songs added after the engine reached the end: carry on with them.
                if let Some(i) = self.queue.next_index().filter(|i| Some(*i) != self.queue.current) {
                    self.queue.current = Some(i);
                    self.play_current(0.0, true);
                    self.queue_changed();
                    return;
                }
                self.player.status.playing = false;
                self.player.status.token = None;
                self.player.position = self.player.status.duration;
                let dur = self.player.status.duration;
                self.restart_bars(dur, dur, false);
                if self.queue.radio_seed.is_some() {
                    self.extend_radio(true);
                }
                self.update_media();
            }
            Event::Failed { token, message } => {
                if !self.player.plays.contains_key(&token) {
                    return;
                }
                // The AirPlay speaker refused (pairing, a password, busy) or went away: back to
                // this computer, where the song was, rather than failing song after song.
                if message.starts_with("AirPlay:") && self.cast.as_ref().is_some_and(|c| c.remote.is_none()) {
                    let name = self.cast_name().unwrap_or_default().to_string();
                    // An AirPlay 2 speaker wants a code (it shows one now) or its password:
                    // ask for it, and cast again once paired.
                    let code = message == crate::audio::raop::NEEDS_PIN;
                    if (code || message == crate::audio::raop::NEEDS_PASSWORD)
                        && let Some(device) = self.cast.as_ref().map(|c| c.device.clone())
                    {
                        let resume = self.player.status.playing;
                        self.player.loading = false;
                        let at = self.player.position;
                        self.stop_cast(false);
                        self.play_current(at, false);
                        self.ask_pairing_code(device, !code, resume);
                        return;
                    }
                    if message == crate::audio::raop::NEEDS_PAIRING
                        && let Some(id) = self.cast.as_ref().map(|c| c.device.id.clone())
                    {
                        for d in self.cast_picker.devices.iter_mut().filter(|d| d.id == id) {
                            d.needs_pairing = true;
                        }
                        self.cast_picker.refused.insert(id);
                    }
                    let reason = message.trim_start_matches("AirPlay:").trim().to_string();
                    self.toast(trf("Couldn't play on {name}: {reason}", &[("name", &name), ("reason", &reason)]));
                    self.player.loading = false;
                    let at = self.player.position;
                    self.stop_cast(false);
                    self.play_current(at, false);
                    return;
                }
                let title = self.queue.current_item().map(|i| i.song.title.clone()).unwrap_or_default();
                self.player.loading = false;
                self.player.status.error = Some(message.clone());
                self.player.status.token = None;
                self.toast(trf("Couldn't play {title}: {message}", &[("title", &title), ("message", &message)]));
                self.player.failures += 1;
                // Move on, unless song after song fails (the server is gone).
                if self.player.failures < 3 && self.queue.skip_index().is_some_and(|i| Some(i) != self.queue.current) {
                    self.next();
                } else {
                    self.player.status.playing = false;
                }
            }
        }
    }

    /// What plays and how: the engine's state, or the speaker's while casting.
    pub fn out_status(&self) -> crate::audio::Status {
        self.cast_status().unwrap_or_else(|| self.engine.status())
    }

    fn out_stop(&mut self) {
        if !self.cast_cmd(crate::cast::Cmd::Stop) {
            self.engine.stop();
        }
    }

    pub fn restart_bars(&mut self, pos: f64, dur: f64, playing: bool) {
        self.player.anchor = super::Anchor { pos, at: self.clock, dur, playing };
        self.paint_bars();
    }

    /// Moves the bars to where the song is now.
    pub fn paint_bars(&self) {
        let a = self.player.anchor;
        let pos = if a.playing { a.pos + (self.clock - a.at).max(0.0) } else { a.pos };
        let frac = if a.dur > 0.0 { (pos / a.dur) as f32 } else { 0.0 };
        self.player.bar.show(frac);
        self.player.big_bar.show(frac);
    }

    /// Where the song is now, between the engine's once-a-second reports.
    pub fn position_now(&self) -> f64 {
        let a = self.player.anchor;
        if a.playing { a.pos + (self.clock - a.at).max(0.0) } else { a.pos }
    }

    /// The synced lyric line at the current position, and when the next one starts (seconds
    /// from now).
    pub fn lyric_at_now(&self) -> (Option<usize>, Option<f64>) {
        let Some(lyrics) = self.queue.current_item().and_then(|i| self.lyrics.get(&i.song.id)?.ready()?.as_ref()).filter(|l| l.synced) else {
            return (None, None);
        };
        let pos = self.position_now();
        let ms = (pos * 1000.0) as u64;
        let line = lyrics.line.iter().rposition(|l| l.start.is_some_and(|st| st <= ms));
        let next = lyrics.line.iter().filter_map(|l| l.start).find(|st| *st > ms).map(|st| st as f64 / 1000.0 - pos);
        (line, next)
    }

    pub(super) fn lyrics_for_current(&mut self) {
        if self.show_lyrics
            && let Some(id) = self.queue.current_item().map(|i| i.song.id.clone()) {
                self.load_lyrics(&id);
            }
    }

    pub fn update_media(&mut self) {
        let Some(item) = self.queue.current_item() else { return };
        let song = &item.song;
        let cover = self.art.disk_path(&song.cover_art, 512).or_else(|| self.art.disk_path(&song.cover_art, 320));
        let np = NowPlaying { title: &song.title, artist: song.artist_line(), album: &song.album, cover, duration: song.duration as f64 };
        let playing = self.player.status.playing;
        let pos = self.player.position;
        if let Some(m) = self.media.as_mut() {
            m.set_now_playing(&np);
            m.set_playback(Some(playing), pos);
        }
    }

    /// Saves the queue to the server a moment after it settles, so other devices can resume it.
    pub fn queue_changed(&mut self) {
        if self.settings.sync_queue {
            self.queue_dirty_at = Some(self.clock + 4.0);
        }
    }

    /// At quit: saves the queue and waits for it, at most a moment.
    pub fn sync_queue_blocking(&mut self) {
        if !self.settings.sync_queue {
            return;
        }
        let Some(client) = self.client.clone() else { return };
        let ids: Vec<String> = self.queue.items().iter().take(1000).map(|i| i.song.id.clone()).collect();
        if ids.is_empty() {
            return;
        }
        let current = self.queue.current_item().map(|i| i.song.id.clone());
        let pos = (self.player.position * 1000.0) as u64;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = client.save_play_queue(&ids, current.as_deref(), pos);
            let _ = tx.send(());
        });
        let _ = rx.recv_timeout(std::time::Duration::from_millis(1500));
    }

    pub fn sync_queue_now(&mut self) {
        let ids: Vec<String> = self.queue.items().iter().take(1000).map(|i| i.song.id.clone()).collect();
        let current = self.queue.current_item().map(|i| i.song.id.clone());
        let pos = (self.player.position * 1000.0) as u64;
        if ids.is_empty() {
            return;
        }
        self.fetch(move |c| c.save_play_queue(&ids, current.as_deref(), pos), |_, _| {});
    }
}

fn dedupe(songs: &mut Vec<Song>) {
    let mut seen = std::collections::HashSet::new();
    songs.retain(|s| seen.insert(s.id.clone()));
}

/// Songs like `seed`, from the server's agents, topped up from the artist and the genre.
fn radio_songs(c: &Client, seed: &Song, n: u32) -> crate::subsonic::Result<Vec<Song>> {
    let mut songs = c.similar_songs(&seed.id, n).unwrap_or_default();
    if songs.len() < (n / 2) as usize && !seed.artist_id.is_empty() {
        songs.extend(c.similar_songs(&seed.artist_id, n).unwrap_or_default());
    }
    if songs.len() < (n / 2) as usize && !seed.genre.is_empty() {
        songs.extend(c.random_songs(n, Some(&seed.genre))?);
    }
    if songs.len() < (n / 4) as usize {
        songs.extend(c.random_songs(n, None)?);
    }
    dedupe(&mut songs);
    // Not the same artist back to back, where there's a choice.
    let mut out: Vec<Song> = Vec::with_capacity(songs.len());
    let mut held: Vec<Song> = Vec::new();
    for s in songs {
        if out.last().is_some_and(|l: &Song| l.artist_id == s.artist_id && !s.artist_id.is_empty()) {
            held.push(s);
        } else {
            out.push(s);
            if let Some(p) = held.iter().position(|h| out.last().is_some_and(|l| l.artist_id != h.artist_id)) {
                out.push(held.remove(p));
            }
        }
    }
    out.extend(held);
    Ok(out)
}

pub fn fmt_time(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, (s / 60) % 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

impl Repeat {
    pub fn label(self) -> &'static str {
        match self {
            Repeat::Off => tr("Repeat off"),
            Repeat::All => tr("Repeat all"),
            Repeat::One => tr("Repeat one"),
        }
    }
}
