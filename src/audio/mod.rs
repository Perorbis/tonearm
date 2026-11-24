//! The playback engine: one thread that downloads, decodes and feeds the sound card.
//!
//! - **Original quality.** Songs stream untranscoded (`format=raw`) and decode losslessly to
//!   `f32`. The output opens at the song's own rate where the device can (macOS switches the
//!   device clock), so nothing is resampled; at 100% volume with ReplayGain off the samples
//!   reach the device unchanged.
//! - **Gapless.** The UI names the next song ahead of time; when the current one ends its first
//!   sample follows the last one in the same ring, at the same rate.
//! - **Little memory.** Downloads go to a temporary file (or, when asked, to memory), the ring
//!   holds ¾ s of audio, and the thread sleeps when there's nothing to do.
//! - **Ahead of time.** Once the current song has downloaded, the next few (as many as the app
//!   lines up) download one after another, so skipping to them starts at once.

pub mod convert;
pub mod decode;
pub mod eq;
pub mod hap;
pub mod output;
pub mod raop;
pub mod source;
#[cfg(target_os = "windows")]
pub mod wasapi;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use convert::Converter;
use decode::{Format, TrackDecoder};
use output::Output;
use source::{Download, HttpSource};

/// One song for the engine: where to fetch it and how to treat it.
#[derive(Clone, Debug, PartialEq)]
pub struct TrackRequest {
    /// The UI's id for this play of the song (the same song twice in a queue gets two).
    pub token: u64,
    pub url: String,
    /// A transcoded stream for files the decoder can't read.
    pub fallback_url: Option<String>,
    /// The file's suffix, a hint for the probe.
    pub ext: String,
    /// ReplayGain as a linear factor (1.0 for none).
    pub gain: f32,
    /// Seconds, from the server, until the decoder knows better.
    pub duration: f64,
    /// The song before may fade into this one (when crossfading is on); false keeps the join
    /// gapless, as within an album.
    pub crossfade: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// `token` is now what plays (after a load, or gaplessly after the one before).
    Started { token: u64 },
    /// `token` played to its end and nothing was lined up after it.
    Ended { token: u64 },
    /// `token` couldn't play.
    Failed { token: u64, message: String },
    /// A whole second went by: a cheap tick for the time label.
    Second { token: u64, position: f64 },
}

/// What plays and how, for the UI to draw.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub token: Option<u64>,
    pub position: f64,
    pub duration: f64,
    pub playing: bool,
    /// Waiting on the network.
    pub buffering: bool,
    pub source: Option<Format>,
    pub output_rate: u32,
    pub output_channels: usize,
    pub device: String,
    pub resampling: bool,
    /// How much of the current song has downloaded.
    pub downloaded: f32,
    pub error: Option<String>,
    /// Times the device found the ring empty while playing (a stutter).
    pub underruns: u64,
}

impl Status {
    /// Untouched from file to device: same rate and channels, unity gain, no resampling.
    pub fn bit_perfect(&self, volume: f32, replay_gain: bool) -> bool {
        self.source.is_some_and(|f| f.rate == self.output_rate && (f.channels == self.output_channels || f.channels == 1))
            && !self.resampling
            && volume >= 0.999
            && !replay_gain
    }
}

enum Cmd {
    Load { req: TrackRequest, start: f64, play: bool },
    Preload(Vec<TrackRequest>),
    Memory(bool),
    Play,
    Pause,
    Seek(f64),
    Stop,
    Volume(f32),
    Device(Option<String>),
    MatchRate(bool),
    Eq(crate::config::EqSettings),
    Crossfade(f64),
    Exclusive(bool),
}

pub struct Engine {
    tx: Sender<Cmd>,
    status: Arc<Mutex<Status>>,
    /// The downloads in flight, so a load can break a wait on the network at once.
    current_dl: Arc<Mutex<Option<Download>>>,
}

impl Engine {
    pub fn new(cache_dir: PathBuf, on_event: impl Fn(Event) + Send + 'static) -> Engine {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let current_dl = Arc::new(Mutex::new(None));
        let worker = Worker::new(rx, status.clone(), current_dl.clone(), cache_dir, Box::new(on_event));
        // A roomy stack: setting up a decoder (Opus above all) builds large values on it, which
        // overflowed the default 2 MB in debug builds.
        let spawned = std::thread::Builder::new().name("tonearm-audio".into()).stack_size(16 << 20).spawn(move || worker.run());
        if let Err(e) = spawned {
            eprintln!("tonearm: can't start the audio thread: {e}");
        }
        Engine { tx, status, current_dl }
    }

    fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }

    fn break_wait(&self) {
        if let Some(dl) = self.current_dl.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            dl.interrupt();
        }
    }

    /// Plays `req` from `start` seconds (paused when `!play`), dropping whatever played.
    pub fn load(&self, req: TrackRequest, start: f64, play: bool) {
        self.break_wait();
        self.send(Cmd::Load { req, start, play });
    }
    /// The songs after the current one: the first follows it gaplessly, the rest download
    /// ahead of time. Empty for none.
    pub fn preload(&self, reqs: Vec<TrackRequest>) {
        self.send(Cmd::Preload(reqs));
    }
    /// Stream songs into memory (true) or into temporary files (false), from the next download on.
    pub fn set_memory(&self, on: bool) {
        self.send(Cmd::Memory(on));
    }
    pub fn play(&self) {
        self.send(Cmd::Play);
    }
    pub fn pause(&self) {
        self.send(Cmd::Pause);
    }
    pub fn seek(&self, secs: f64) {
        self.break_wait();
        self.send(Cmd::Seek(secs));
    }
    pub fn stop(&self) {
        self.break_wait();
        self.send(Cmd::Stop);
    }
    /// Linear gain, 0..=1.
    pub fn set_gain(&self, gain: f32) {
        self.send(Cmd::Volume(gain.clamp(0.0, 1.0)));
    }
    pub fn set_device(&self, name: Option<String>) {
        self.send(Cmd::Device(name));
    }
    /// Switch the device to each song's rate (true), or resample to the device's (false).
    pub fn set_match_rate(&self, on: bool) {
        self.send(Cmd::MatchRate(on));
    }
    /// The headphone EQ, heard at once.
    pub fn set_eq(&self, eq: crate::config::EqSettings) {
        self.send(Cmd::Eq(eq));
    }
    /// Seconds songs overlap by where the app allows it (0: gapless).
    pub fn set_crossfade(&self, secs: f64) {
        self.send(Cmd::Crossfade(secs));
    }
    /// Windows: the device in exclusive mode, at each song's rate.
    pub fn set_exclusive(&self, on: bool) {
        self.send(Cmd::Exclusive(on));
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.break_wait();
        let _ = self.tx.send(Cmd::Stop);
    }
}

/// A song being decoded.
struct Decoding {
    req: TrackRequest,
    dec: TrackDecoder,
    dl: Download,
    conv: Converter,
}

/// The next song fading in over the end of the current one.
struct Xfade {
    next: Decoding,
    /// The next song's samples, converted, not mixed in yet.
    buf: Vec<f32>,
    /// Frames of the fade done, and in all.
    done: u64,
    total: u64,
    /// The next song's decoder reached its end (a song shorter than the fade).
    ended: bool,
}

/// A song in the ring: from sample `at` of the output on, starting at the song's `start` s.
#[derive(Clone)]
struct Segment {
    req: TrackRequest,
    at: u64,
    start: f64,
    duration: f64,
    format: Format,
    dl: Download,
    resampling: bool,
}

/// What the ring is waiting for before the next song can begin.
enum Switch {
    None,
    /// The next song needs another output rate: once the ring drains, reopen and go on.
    Reopen(Decoding),
}

struct Worker {
    rx: Receiver<Cmd>,
    status: Arc<Mutex<Status>>,
    current_dl: Arc<Mutex<Option<Download>>>,
    cache_dir: PathBuf,
    on_event: Box<dyn Fn(Event) + Send>,
    agent: ureq::Agent,
    output: Option<Output>,
    decoding: Option<Decoding>,
    segments: VecDeque<Segment>,
    pending: Vec<f32>,
    pending_at: usize,
    scratch: Vec<f32>,
    xscratch: Vec<f32>,
    /// A crossfade into this token was tried and can't be (another rate): join gaplessly.
    xfade_skip: Option<u64>,
    /// The next song's decoder, opened for a crossfade that couldn't be.
    opened: Option<(u64, TrackDecoder, Download)>,
    preload: Option<(TrackRequest, Option<(HttpSource, Download)>)>,
    /// Songs after the preloaded one, downloading ahead of time one after another.
    ahead: Vec<(TrackRequest, Option<(HttpSource, Download)>)>,
    /// Prefetches that failed to start, not tried again until the list changes.
    prefetch_failed: Vec<String>,
    /// Downloads go to memory instead of temporary files.
    memory: bool,
    switch: Switch,
    playing: bool,
    gain: f32,
    device: Option<String>,
    match_rate: bool,
    eq: crate::config::EqSettings,
    /// Seconds songs overlap by, when the request allows it.
    crossfade: f64,
    exclusive: bool,
    /// The next song fading in over the end of this one.
    xfade: Option<Xfade>,
    started: Option<u64>,
    ended_sent: Option<u64>,
    /// The song that played out last, for the status after the end.
    last_segment: Option<Segment>,
    last_second: i64,
    error: Option<String>,
    /// When `recover_output` last asked whether the system default moved.
    default_checked: Instant,
}

impl Worker {
    fn new(
        rx: Receiver<Cmd>,
        status: Arc<Mutex<Status>>,
        current_dl: Arc<Mutex<Option<Download>>>,
        cache_dir: PathBuf,
        on_event: Box<dyn Fn(Event) + Send>,
    ) -> Worker {
        Worker {
            rx,
            status,
            current_dl,
            cache_dir,
            on_event,
            agent: crate::subsonic::agent(Duration::from_secs(30)),
            output: None,
            decoding: None,
            segments: VecDeque::new(),
            pending: Vec::new(),
            pending_at: 0,
            scratch: Vec::with_capacity(1 << 15),
            xscratch: Vec::with_capacity(1 << 15),
            xfade_skip: None,
            opened: None,
            preload: None,
            ahead: Vec::new(),
            prefetch_failed: Vec::new(),
            memory: false,
            switch: Switch::None,
            playing: false,
            gain: 1.0,
            device: None,
            match_rate: true,
            eq: Default::default(),
            crossfade: 0.0,
            exclusive: false,
            xfade: None,
            started: None,
            ended_sent: None,
            last_segment: None,
            last_second: -1,
            error: None,
            default_checked: Instant::now(),
        }
    }

    fn run(mut self) {
        loop {
            let timeout = self.timeout();
            let first = match timeout {
                None => self.rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
                Some(t) => self.rx.recv_timeout(t),
            };
            // Whatever wait a command broke is over: reads may block again.
            for dl in self.decoding.iter().map(|d| &d.dl).chain(self.segments.iter().map(|s| &s.dl)) {
                dl.clear_interrupt();
            }
            match first {
                Ok(cmd) => self.handle(cmd),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            while let Ok(cmd) = self.rx.try_recv() {
                self.handle(cmd);
            }
            self.recover_output();
            self.prefetch_next();
            self.fill();
            self.track_segments();
            self.publish();
        }
    }

    /// How long to sleep before looking again: forever when idle.
    fn timeout(&self) -> Option<Duration> {
        let active = self.playing && (self.decoding.is_some() || !self.segments.is_empty() || matches!(self.switch, Switch::Reopen(_)));
        if !active {
            return None;
        }
        // Wake well before the ring runs dry.
        let Some(out) = &self.output else { return Some(Duration::from_millis(20)) };
        let free = out.free() as f32 / out.capacity().max(1) as f32;
        let ms = if free > 0.5 { 2.0 } else { 40.0 / out.speed.max(1.0) };
        Some(Duration::from_secs_f64(ms / 1000.0))
    }

    fn emit(&self, e: Event) {
        (self.on_event)(e);
    }

    fn set_current_dl(&self, dl: Option<Download>) {
        *self.current_dl.lock().unwrap_or_else(|e| e.into_inner()) = dl;
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Load { req, start, play } => {
                self.playing = play;
                self.start(req, start);
            }
            Cmd::Preload(reqs) => self.set_preload(reqs),
            Cmd::Memory(on) => self.memory = on,
            Cmd::Play => {
                self.playing = true;
                if let Some(o) = &mut self.output {
                    o.play();
                }
            }
            Cmd::Pause => {
                self.playing = false;
                if let Some(o) = &mut self.output {
                    o.pause();
                }
            }
            Cmd::Seek(secs) => self.seek(secs),
            Cmd::Stop => {
                self.playing = false;
                self.drop_all();
                if let Some(o) = &mut self.output {
                    o.flush();
                    o.pause();
                }
                self.started = None;
            }
            Cmd::Volume(g) => {
                self.gain = g;
                if let Some(o) = &self.output {
                    o.shared.set_gain(g);
                }
            }
            Cmd::Device(name) => {
                if self.device != name {
                    self.device = name;
                    self.reopen_here();
                }
            }
            Cmd::Eq(eq) => {
                if let Some(o) = &self.output {
                    o.shared.eq.set(&eq);
                }
                self.eq = eq;
            }
            Cmd::Crossfade(secs) => self.crossfade = secs.max(0.0),
            Cmd::Exclusive(on) => {
                if self.exclusive != on {
                    self.exclusive = on;
                    self.reopen_here();
                }
            }
            Cmd::MatchRate(on) => {
                if self.match_rate != on {
                    self.match_rate = on;
                    self.reopen_here();
                }
            }
        }
    }

    /// Where downloads go: the cache folder, or memory (`None`).
    fn store_dir(&self) -> Option<PathBuf> {
        (!self.memory).then(|| self.cache_dir.clone())
    }

    /// Lines up the songs after the current one, keeping downloads already under way (by URL,
    /// since the app names each play afresh) and stopping those no longer wanted.
    fn set_preload(&mut self, reqs: Vec<TrackRequest>) {
        let mut opened: Vec<(String, (HttpSource, Download))> =
            self.preload.take().into_iter().chain(self.ahead.drain(..)).filter_map(|(r, src)| src.map(|s| (r.url, s))).collect();
        let mut slots = reqs.into_iter().map(|r| {
            let src = opened.iter().position(|(u, _)| *u == r.url).map(|i| opened.swap_remove(i).1);
            (r, src)
        });
        self.preload = slots.next();
        self.ahead = slots.collect();
        for (_, (_, dl)) in opened {
            dl.cancel();
        }
        self.prefetch_failed.clear();
    }

    /// The download already under way for `req`: the preloaded song's, or one further ahead
    /// (the listener skipped to it).
    fn take_prefetched(&mut self, req: &TrackRequest) -> Option<(HttpSource, Download)> {
        match self.preload.take() {
            Some((r, src)) if r.token == req.token => {
                if src.is_some() {
                    return src;
                }
            }
            other => self.preload = other,
        }
        self.preload.iter_mut().chain(self.ahead.iter_mut()).find(|(r, src)| r.url == req.url && src.is_some()).and_then(|(_, src)| src.take())
    }

    /// Opens a song's stream and decoder, reusing a prefetched download when it's that song.
    fn open(&mut self, req: &TrackRequest) -> Result<(TrackDecoder, Download), String> {
        let (src, dl) = match self.take_prefetched(req) {
            Some(s) => s,
            None => HttpSource::open_any(self.agent.clone(), &req.url, self.store_dir().as_deref(), Duration::from_secs(20)).map_err(|e| e.to_string())?,
        };
        self.set_current_dl(Some(dl.clone()));
        match TrackDecoder::open(Box::new(src), &req.ext) {
            Ok(d) => Ok((d, dl)),
            Err(e) => {
                dl.cancel();
                let Some(fallback) = &req.fallback_url else { return Err(e) };
                eprintln!("tonearm: {e}; playing a transcode instead");
                let (src, dl) = HttpSource::open(self.agent.clone(), fallback.clone(), self.store_dir().as_deref(), Duration::from_secs(30)).map_err(|e| e.to_string())?;
                self.set_current_dl(Some(dl.clone()));
                let d = TrackDecoder::open(Box::new(src), "mp3")?;
                Ok((d, dl))
            }
        }
    }

    fn drop_all(&mut self) {
        if let Some(d) = self.decoding.take() {
            d.dl.cancel();
        }
        if let Some(x) = self.xfade.take() {
            x.next.dl.cancel();
        }
        if let Some((_, _, dl)) = self.opened.take() {
            dl.cancel();
        }
        if let Switch::Reopen(d) = std::mem::replace(&mut self.switch, Switch::None) {
            d.dl.cancel();
        }
        for s in self.segments.drain(..) {
            s.dl.cancel();
        }
        self.pending.clear();
        self.pending_at = 0;
        self.set_current_dl(None);
    }

    /// The output switches to each song's rate: a sound card asked to (or in exclusive mode).
    /// An AirPlay speaker always takes 44.1 kHz.
    fn rate_follows(&self) -> bool {
        let network = self.device.as_deref().is_some_and(|d| d.starts_with("airplay://"));
        !network && (self.match_rate || (self.exclusive && cfg!(target_os = "windows")))
    }

    /// The output for `format`: kept when it already runs at the right rate.
    fn ensure_output(&mut self, format: Format) -> Result<(), String> {
        let want_rate = format.rate;
        let follows = self.rate_follows();
        let keep = self.output.as_ref().is_some_and(|o| !o.failed() && (!follows || o.rate == want_rate) && o.channels >= format.channels.min(2) && o.device_matches(self.device.as_deref()));
        if !keep {
            self.output = None;
            let out = Output::open(self.device.as_deref(), want_rate, format.channels, self.match_rate || self.exclusive, self.gain, self.exclusive)?;
            out.shared.eq.set(&self.eq);
            self.output = Some(out);
        }
        Ok(())
    }

    /// Plays `req` from `start`, dropping the ring.
    fn start(&mut self, req: TrackRequest, start: f64) {
        self.drop_all();
        self.error = None;
        self.ended_sent = None;
        if let Some(o) = &mut self.output {
            o.flush();
        }
        let token = req.token;
        let result = self.open(&req).and_then(|(mut dec, dl)| {
            let mut at = 0.0;
            if start > 0.5 {
                at = dec.seek(start).map(|f| f as f64 / dec.format.rate as f64).unwrap_or(0.0);
            }
            self.ensure_output(dec.format)?;
            Ok((dec, dl, at))
        });
        match result {
            Ok((dec, dl, at)) => {
                let Some(out) = self.output.as_mut() else { return };
                let conv = Converter::new(dec.format.rate, dec.format.channels, out.rate, out.channels, req.gain);
                let duration = dec.duration_secs().unwrap_or(req.duration);
                self.segments.push_back(Segment {
                    req: req.clone(),
                    at: out.written,
                    start: at,
                    duration,
                    format: dec.format,
                    dl: dl.clone(),
                    resampling: conv.is_resampling(),
                });
                self.decoding = Some(Decoding { req, dec, dl, conv });
                if self.playing {
                    out.play();
                } else {
                    out.pause();
                }
                self.started = Some(token);
                self.last_second = at as i64;
                self.emit(Event::Started { token });
            }
            Err(message) => {
                self.error = Some(message.clone());
                self.started = None;
                self.emit(Event::Failed { token, message });
            }
        }
    }

    fn seek(&mut self, secs: f64) {
        let Some(front) = self.segments.front().cloned() else { return };
        let same = self.decoding.as_ref().is_some_and(|d| d.req.token == front.req.token);
        if !same || self.segments.len() > 1 {
            // The decoder already moved on to the next song (gapless): start this one again,
            // and line that one up once more.
            if let Some(d) = self.decoding.as_ref().filter(|d| d.req.token != front.req.token) {
                let next = d.req.clone();
                self.start(front.req, secs);
                self.preload = Some((next, None));
            } else {
                self.start(front.req, secs);
            }
            return;
        }
        let Some(d) = self.decoding.as_mut() else { return };
        match d.dec.seek(secs) {
            Ok(frame) => {
                d.conv.reset();
                let at = frame as f64 / d.dec.format.rate as f64;
                self.pending.clear();
                self.pending_at = 0;
                if let Some(o) = &mut self.output {
                    o.flush();
                    if let Some(seg) = self.segments.front_mut() {
                        seg.at = o.written;
                        seg.start = at;
                    }
                }
                self.ended_sent = None;
                self.last_second = at as i64;
            }
            Err(_) => {
                let req = d.req.clone();
                self.start(req, secs);
            }
        }
    }

    /// The device went away or changed, or (Windows) the system default it follows is now
    /// another device: reopen and carry on from where the ear is.
    fn recover_output(&mut self) {
        let Some(out) = &self.output else { return };
        let mut lost = out.failed();
        if !lost && self.default_checked.elapsed() >= Duration::from_secs(1) {
            self.default_checked = Instant::now();
            lost = out.default_moved();
        }
        if lost {
            self.reopen_here();
        }
    }

    fn reopen_here(&mut self) {
        let pos = self.position();
        let was_output = self.output.is_some();
        self.output = None;
        if let Some(front) = self.segments.front().cloned() {
            let next = self.preload.take();
            self.start(front.req, pos);
            if self.preload.is_none() {
                self.preload = next;
            }
        } else if was_output {
            self.output = None;
        }
    }

    /// Once the current song has downloaded, downloads the next one, then the ones after it,
    /// one at a time, so the gapless hand-off (and a skip) never waits on the network.
    fn prefetch_next(&mut self) {
        let ready = self.decoding.as_ref().is_some_and(|d| d.dl.is_done());
        if !ready {
            return;
        }
        let dir = self.store_dir();
        let agent = self.agent.clone();
        for (req, slot) in self.preload.iter_mut().chain(self.ahead.iter_mut()) {
            match slot {
                Some((_, dl)) if dl.is_done() => continue,
                Some(_) => return,
                None if self.prefetch_failed.contains(&req.url) => continue,
                None => {
                    match HttpSource::open_any(agent, &req.url, dir.as_deref(), Duration::from_secs(10)) {
                        Ok(opened) => *slot = Some(opened),
                        Err(_) => self.prefetch_failed.push(req.url.clone()),
                    }
                    return;
                }
            }
        }
    }

    /// Decodes until the ring is full, the network is behind, or nothing is left.
    fn fill(&mut self) {
        if !self.playing {
            return;
        }
        loop {
            let Some(out) = self.output.as_mut() else { return };
            if self.pending_at < self.pending.len() {
                let n = out.push(&self.pending[self.pending_at..]);
                self.pending_at += n;
                if self.pending_at < self.pending.len() {
                    return;
                }
            }
            self.pending.clear();
            self.pending_at = 0;
            if let Switch::Reopen(_) = &self.switch {
                if out.buffered() > 0 {
                    return;
                }
                let Switch::Reopen(next) = std::mem::replace(&mut self.switch, Switch::None) else { return };
                self.begin_after_reopen(next);
                continue;
            }
            self.maybe_start_xfade();
            let Some(d) = self.decoding.as_mut() else {
                // A song lined up after the last one finished decoding, while it still plays.
                if self.preload.is_some() && !self.segments.is_empty() && self.ended_sent.is_none() {
                    self.next_song();
                    if self.decoding.is_some() || matches!(self.switch, Switch::Reopen(_)) {
                        continue;
                    }
                }
                return;
            };
            if !d.dl.ready_ahead(192 << 10) {
                return;
            }
            self.scratch.clear();
            match d.dec.next(&mut self.scratch) {
                Ok(true) => {
                    let start = self.pending.len();
                    d.conv.process(&self.scratch, &mut self.pending);
                    if let Some(x) = self.xfade.as_mut() {
                        mix_in(x, &mut self.pending[start..], &mut self.xscratch, d.conv.out_channels());
                    }
                }
                Ok(false) => {
                    d.conv.finish(&mut self.pending);
                    if self.xfade.is_some() {
                        self.finish_xfade();
                    } else {
                        self.next_song();
                    }
                }
                Err(e) if e.contains("interrupted") => return,
                Err(e) => {
                    let token = d.req.token;
                    eprintln!("tonearm: decoding stopped: {e}");
                    if d.dec.position == 0 {
                        // Nothing of it played: say so, and let the queue move on.
                        if let Some(d) = self.decoding.take() {
                            d.dl.cancel();
                        }
                        self.segments.retain(|s| s.req.token != token);
                        self.ended_sent = Some(token);
                        self.error = Some(e.clone());
                        self.emit(Event::Failed { token, message: e });
                        return;
                    }
                    // Play what decoded, then move on as at the end of the song.
                    d.conv.finish(&mut self.pending);
                    if self.xfade.is_some() {
                        self.finish_xfade();
                    } else {
                        self.next_song();
                    }
                }
            }
        }
    }

    /// The decoder reached the end: line up the preloaded song, gaplessly when it can be.
    fn next_song(&mut self) {
        self.decoding = None;
        let Some((req, _)) = self.preload.as_ref().map(|(r, s)| (r.clone(), s.is_some())) else {
            return;
        };
        let token = req.token;
        let opened = match self.opened.take() {
            Some((t, dec, dl)) if t == token => {
                self.preload = None;
                self.set_current_dl(Some(dl.clone()));
                Ok((dec, dl))
            }
            _ => self.open(&req),
        };
        match opened {
            Ok((dec, dl)) => {
                let Some(out) = self.output.as_ref() else { return };
                let same_rate = !self.rate_follows() || out.rate == dec.format.rate;
                if same_rate && out.channels >= dec.format.channels.min(2) {
                    let conv = Converter::new(dec.format.rate, dec.format.channels, out.rate, out.channels, req.gain);
                    let at = out.written + (self.pending.len() - self.pending_at) as u64;
                    let duration = dec.duration_secs().unwrap_or(req.duration);
                    self.segments.push_back(Segment { req: req.clone(), at, start: 0.0, duration, format: dec.format, dl: dl.clone(), resampling: conv.is_resampling() });
                    self.decoding = Some(Decoding { req, dec, dl, conv });
                } else {
                    let conv = Converter::new(dec.format.rate, dec.format.channels, dec.format.rate, dec.format.channels, req.gain);
                    self.switch = Switch::Reopen(Decoding { req, dec, dl, conv });
                }
            }
            Err(message) => self.emit(Event::Failed { token, message }),
        }
    }

    /// Near the end of a song, with crossfading on and the next song allowing it: starts
    /// decoding that one too, to mix in over the current one's last seconds.
    fn maybe_start_xfade(&mut self) {
        if self.crossfade <= 0.0 || self.xfade.is_some() || !matches!(self.switch, Switch::None) {
            return;
        }
        let Some(d) = self.decoding.as_ref() else { return };
        let Some((req, _)) = self.preload.as_ref() else { return };
        if !req.crossfade || self.xfade_skip == Some(req.token) {
            return;
        }
        let Some(dur) = d.dec.duration_secs() else { return };
        let left = dur - d.dec.position as f64 / d.dec.format.rate as f64;
        // Not on a song shorter than the fade, nor when there's barely anything left.
        if left > self.crossfade || left < 0.5 || dur < self.crossfade * 2.0 {
            return;
        }
        let req = req.clone();
        let current_dl = d.dl.clone();
        let Ok((dec, dl)) = self.open(&req) else {
            self.xfade_skip = Some(req.token);
            self.set_current_dl(Some(current_dl));
            return;
        };
        self.set_current_dl(Some(current_dl));
        let Some(out) = self.output.as_ref() else { return };
        // Mixing needs one output rate; a song wanting the device at another joins after a reopen.
        if (self.rate_follows() && out.rate != dec.format.rate) || out.channels < dec.format.channels.min(2) {
            self.xfade_skip = Some(req.token);
            // Opened already: the gapless (or reopening) join takes it from here.
            self.opened = Some((req.token, dec, dl));
            self.preload = Some((req, None));
            return;
        }
        let conv = Converter::new(dec.format.rate, dec.format.channels, out.rate, out.channels, req.gain);
        let at = out.written + (self.pending.len() - self.pending_at) as u64;
        let duration = dec.duration_secs().unwrap_or(req.duration);
        self.segments.push_back(Segment { req: req.clone(), at, start: 0.0, duration, format: dec.format, dl: dl.clone(), resampling: conv.is_resampling() });
        let total = (left * out.rate as f64) as u64;
        self.xfade = Some(Xfade { next: Decoding { req, dec, dl, conv }, buf: Vec::new(), done: 0, total: total.max(1), ended: false });
    }

    /// The fading-out song ended: the one fading in carries on alone.
    fn finish_xfade(&mut self) {
        let Some(x) = self.xfade.take() else { return };
        self.pending.extend_from_slice(&x.buf);
        self.decoding = Some(x.next);
        if x.ended {
            // It ended inside the fade too.
            if let Some(d) = self.decoding.as_mut() {
                d.conv.finish(&mut self.pending);
            }
            self.next_song();
        }
    }

    fn begin_after_reopen(&mut self, next: Decoding) {
        let format = next.dec.format;
        if let Err(message) = self.ensure_output(format) {
            self.emit(Event::Failed { token: next.req.token, message });
            return;
        }
        let Some(out) = self.output.as_mut() else { return };
        let conv = Converter::new(format.rate, format.channels, out.rate, out.channels, next.req.gain);
        let duration = next.dec.duration_secs().unwrap_or(next.req.duration);
        self.segments.clear();
        self.segments.push_back(Segment { req: next.req.clone(), at: out.written, start: 0.0, duration, format, dl: next.dl.clone(), resampling: conv.is_resampling() });
        out.play();
        let token = next.req.token;
        self.set_current_dl(Some(next.dl.clone()));
        self.decoding = Some(Decoding { conv, ..next });
        self.started = Some(token);
        self.last_second = 0;
        self.emit(Event::Started { token });
    }

    /// Notices the ear crossing into the next song, and the end of the last one.
    fn track_segments(&mut self) {
        let Some(out) = self.output.as_ref() else { return };
        let consumed = out.consumed().max(out.shared.discard_until.load(std::sync::atomic::Ordering::Acquire).min(out.written));
        while self.segments.len() > 1 && self.segments[1].at <= consumed {
            if let Some(old) = self.segments.pop_front()
                && !self.decoding.as_ref().is_some_and(|d| d.req.token == old.req.token) {
                    old.dl.cancel();
                }
            if let Some(front) = self.segments.front() {
                let token = front.req.token;
                self.started = Some(token);
                self.last_second = 0;
                self.set_current_dl(Some(front.dl.clone()));
                self.emit(Event::Started { token });
            }
        }
        // The last song played out with nothing after it.
        let drained = self.decoding.is_none() && matches!(self.switch, Switch::None) && self.pending_at >= self.pending.len() && out.buffered() == 0;
        if drained && self.playing
            && let Some(seg) = self.segments.pop_front() {
                let token = seg.req.token;
                if self.ended_sent != Some(token) {
                    self.ended_sent = Some(token);
                    self.last_segment = Some(seg);
                    self.playing = false;
                    if let Some(o) = &mut self.output {
                        o.pause();
                    }
                    self.emit(Event::Ended { token });
                }
            }
        if let (Some(front), true) = (self.segments.front(), self.playing) {
            let pos = self.position();
            let sec = pos as i64;
            if sec != self.last_second {
                self.last_second = sec;
                self.emit(Event::Second { token: front.req.token, position: pos });
            }
        }
    }

    /// Seconds into what the ear hears now.
    fn position(&self) -> f64 {
        let (Some(out), Some(seg)) = (self.output.as_ref(), self.segments.front()) else {
            return self.last_segment.as_ref().map_or(0.0, |s| s.duration);
        };
        let consumed = out.consumed().max(out.shared.discard_until.load(std::sync::atomic::Ordering::Acquire).min(out.written));
        let played = consumed.saturating_sub(seg.at) as f64 / (out.rate as f64 * out.channels as f64);
        (seg.start + played).min(seg.duration.max(seg.start))
    }

    fn publish(&self) {
        let seg = self.segments.front().or(self.last_segment.as_ref());
        let st = Status {
            token: seg.map(|s| s.req.token).or(self.started),
            position: self.position(),
            duration: seg.map_or(0.0, |s| s.duration),
            playing: self.playing && seg.is_some(),
            buffering: self.playing && self.decoding.as_ref().is_some_and(|d| !d.dl.ready_ahead(64 << 10)) && self.output.as_ref().is_some_and(|o| o.buffered() == 0),
            source: seg.map(|s| s.format),
            output_rate: self.output.as_ref().map_or(0, |o| o.rate),
            output_channels: self.output.as_ref().map_or(0, |o| o.channels),
            device: self.output.as_ref().map(|o| o.device.clone()).unwrap_or_default(),
            resampling: seg.is_some_and(|s| s.resampling),
            downloaded: seg.map_or(0.0, |s| s.dl.progress()),
            error: self.error.clone(),
            underruns: self.output.as_ref().map_or(0, |o| o.shared.underruns.load(std::sync::atomic::Ordering::Relaxed)),
        };
        let mut s = self.status.lock().unwrap_or_else(|e| e.into_inner());
        if *s != st {
            *s = st;
        }
    }
}

/// Mixes the next song into `out` (the current song's newest samples) along an equal-power
/// curve: the current one fades out as the next one fades in.
fn mix_in(x: &mut Xfade, out: &mut [f32], scratch: &mut Vec<f32>, channels: usize) {
    let channels = channels.max(1);
    while x.buf.len() < out.len() && !x.ended {
        scratch.clear();
        match x.next.dec.next(scratch) {
            Ok(true) => x.next.conv.process(scratch, &mut x.buf),
            Ok(false) | Err(_) => x.ended = true,
        }
    }
    let total = x.total as f32;
    for (i, s) in out.iter_mut().enumerate() {
        let t = ((x.done + (i / channels) as u64) as f32 / total).min(1.0);
        let (fade_in, fade_out) = (t * std::f32::consts::FRAC_PI_2).sin_cos();
        let next = x.buf.get(i).copied().unwrap_or(0.0);
        *s = *s * fade_out + next * fade_in;
    }
    x.done += (out.len() / channels) as u64;
    let used = out.len().min(x.buf.len());
    x.buf.drain(..used);
}
