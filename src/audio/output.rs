//! The sound card: a cpal stream fed from a lock-free ring of interleaved `f32`.
//!
//! The stream opens at the song's own sample rate when the device has it. On macOS cpal then
//! switches the device's clock to that rate, so a 96 kHz file reaches the DAC as 96 kHz with
//! no resampling (bit-perfect at full volume). Elsewhere it opens at the device's rate and the
//! engine resamples.
//!
//! The audio callback never locks or allocates. Samples carry an implicit index (`written` on
//! the producer side, `consumed` on the callback side); a flush says "everything before index
//! N is stale" and the callback skips those, so a seek or a skip never waits on the callback.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample};

#[derive(Debug, Default)]
pub struct OutShared {
    pub consumed: AtomicU64,
    pub discard_until: AtomicU64,
    /// Linear gain as `f32` bits.
    pub gain: AtomicU32,
    pub failed: AtomicBool,
    pub underruns: AtomicU64,
    /// The headphone EQ the callback runs.
    pub eq: super::eq::EqShared,
}

impl OutShared {
    pub fn set_gain(&self, g: f32) {
        self.gain.store(g.to_bits(), Ordering::Relaxed);
    }
}

enum Stream {
    Device(cpal::Stream),
    /// Windows exclusive mode (WASAPI), past the mixer.
    #[cfg(target_os = "windows")]
    Exclusive(super::wasapi::Exclusive),
    /// An AirPlay speaker on the network.
    AirPlay(super::raop::AirPlay),
    /// A pretend device that consumes samples on a thread at `speed`× real time: for tests and
    /// machines without sound (`TONEARM_VIRTUAL_OUTPUT=<speed>`).
    Virtual { running: Arc<AtomicBool>, _stop: StopOnDrop },
}

struct StopOnDrop(Arc<AtomicBool>);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
        // The thread sees it within one period and ends.
    }
}

pub struct Output {
    stream: Stream,
    pub rate: u32,
    pub channels: usize,
    pub device: String,
    producer: rtrb::Producer<f32>,
    pub written: u64,
    pub shared: Arc<OutShared>,
    pub playing: bool,
    default_device: bool,
    /// How many times faster than real time the device plays (1 for real devices).
    pub speed: f64,
    /// The device name this output was opened for when it isn't a sound card's
    /// ("airplay://…").
    target: Option<String>,
    /// Windows: the system default this output was opened on while following the default, so a
    /// change of default (headphones to speakers) can move it there.
    default_id: Option<cpal::DeviceId>,
}

pub fn device_name(d: &cpal::Device) -> String {
    d.description().map(|d| d.name().to_string()).unwrap_or_else(|_| "Unknown device".into())
}

/// The system default output's id (Windows only: elsewhere `None`).
fn current_default_id(host: &cpal::Host) -> Option<cpal::DeviceId> {
    if cfg!(target_os = "windows") { host.default_output_device()?.id().ok() } else { None }
}

/// The system default output. On Windows this is the concrete device behind the default, not
/// cpal's virtual default: opening that goes through `ActivateAudioInterfaceAsync`, which fails
/// with "Cannot change thread mode after it is set" (RPC_E_CHANGED_MODE) for the rest of the run
/// once cpal's default-device listener has put Windows' thread-pool threads into a
/// single-threaded apartment, typically after switching outputs (RustAudio/cpal#1402). A stream
/// on a concrete device has no such listener; Tonearm follows a new default itself
/// ([`Output::default_moved`]).
fn default_output(host: &cpal::Host) -> Option<cpal::Device> {
    current_default_id(host).and_then(|id| host.device_by_id(&id)).or_else(|| host.default_output_device())
}

/// Output devices by name, the default first.
pub fn devices() -> Vec<String> {
    let host = cpal::default_host();
    let default = host.default_output_device().map(|d| device_name(&d));
    let mut out: Vec<String> = default.iter().cloned().collect();
    if let Ok(list) = host.output_devices() {
        for d in list {
            let n = device_name(&d);
            if !out.contains(&n) {
                out.push(n);
            }
        }
    }
    out
}

impl Output {
    /// Opens `device` (the default when `None` or gone) for `channels` channels, at `rate` when
    /// `match_rate` and the device can, else at its own rate.
    /// With `exclusive` (Windows), the device is Tonearm's alone, at the song's rate; when it
    /// refuses, shared mode it is.
    pub fn open(device: Option<&str>, rate: u32, channels: usize, match_rate: bool, gain: f32, exclusive: bool) -> Result<Output, String> {
        if let Some(target) = device.and_then(|d| d.strip_prefix("airplay://")) {
            return Self::open_airplay(target, gain);
        }
        if let Some(speed) = std::env::var("TONEARM_VIRTUAL_OUTPUT").ok().and_then(|v| v.parse::<f64>().ok()) {
            return Ok(Self::open_virtual(rate, channels.max(2), gain, speed));
        }
        #[cfg(target_os = "windows")]
        if exclusive {
            match Self::open_exclusive(device, rate, channels, gain) {
                Ok(o) => return Ok(o),
                Err(e) => eprintln!("tonearm: exclusive mode unavailable ({e}); using shared mode"),
            }
        }
        let _ = exclusive;
        let host = cpal::default_host();
        let chosen = device.and_then(|want| host.output_devices().ok()?.find(|d| device_name(d) == want));
        let default_id = if chosen.is_none() { current_default_id(&host) } else { None };
        let dev = chosen.or_else(|| default_output(&host)).ok_or("No sound output device")?;
        let default = dev.default_output_config().map_err(|e| e.to_string())?;
        let configs: Vec<_> = dev.supported_output_configs().map(|c| c.collect()).unwrap_or_default();
        let want_ch = channels.max(2) as u16;
        let ch_ok = |c: &cpal::SupportedStreamConfigRange| c.channels() == want_ch;
        let out_ch = if configs.iter().any(ch_ok) { want_ch } else { default.channels() };
        let fits = |c: &cpal::SupportedStreamConfigRange, r: u32| c.channels() == out_ch && c.min_sample_rate() <= r && r <= c.max_sample_rate();
        let out_rate = if match_rate && configs.iter().any(|c| fits(c, rate)) { rate } else { default.sample_rate() };
        let format = if configs.iter().any(|c| fits(c, out_rate) && c.sample_format() == SampleFormat::F32) {
            SampleFormat::F32
        } else {
            configs.iter().find(|c| fits(c, out_rate)).map(|c| c.sample_format()).unwrap_or(default.sample_format())
        };
        let config = cpal::StreamConfig { channels: out_ch, sample_rate: out_rate, buffer_size: cpal::BufferSize::Default };
        // About 0.75 s of audio: rides out a busy machine without holding much memory.
        let capacity = (out_rate as usize * out_ch as usize * 3 / 4).max(8192);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
        let shared = Arc::new(OutShared::default());
        shared.set_gain(gain);
        let feeder = Feeder::new(consumer, shared.clone(), out_rate, out_ch as usize);
        let stream = Stream::Device(match format {
            SampleFormat::I16 => build::<i16>(&dev, &config, feeder, shared.clone()),
            SampleFormat::I32 => build::<i32>(&dev, &config, feeder, shared.clone()),
            SampleFormat::U16 => build::<u16>(&dev, &config, feeder, shared.clone()),
            _ => build::<f32>(&dev, &config, feeder, shared.clone()),
        }?);
        let name = device_name(&dev);
        let default_device = device.is_none_or(|want| want != name);
        Ok(Output { stream, rate: out_rate, channels: out_ch as usize, device: name, producer, written: 0, shared, playing: false, default_device, speed: 1.0, target: None, default_id })
    }

    #[cfg(target_os = "windows")]
    fn open_exclusive(device: Option<&str>, rate: u32, channels: usize, gain: f32) -> Result<Output, String> {
        let ch = channels.max(2);
        let capacity = (rate.max(48_000) as usize * ch * 3 / 4).max(8192);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
        let shared = Arc::new(OutShared::default());
        shared.set_gain(gain);
        let fs = shared.clone();
        let ex = super::wasapi::open(device, rate, ch, shared.clone(), move |r, c| Feeder::new(consumer, fs, r, c))?;
        let (out_rate, out_ch, name) = (ex.rate, ex.channels, ex.name.clone());
        let default_device = device.is_none_or(|want| want != name);
        let default_id = if default_device { current_default_id(&cpal::default_host()) } else { None };
        Ok(Output { stream: Stream::Exclusive(ex), rate: out_rate, channels: out_ch, device: format!("{name} (exclusive)"), producer, written: 0, shared, playing: false, default_device, speed: 1.0, target: None, default_id })
    }

    fn open_airplay(target: &str, gain: f32) -> Result<Output, String> {
        let rate = super::raop::RATE;
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new((rate as usize * 2 * 3 / 4).max(8192));
        let shared = Arc::new(OutShared::default());
        shared.set_gain(gain);
        let fs = shared.clone();
        let ap = super::raop::open(target, shared.clone(), move |r, c| Feeder::new(consumer, fs, r, c).for_network())?;
        let device = format!("AirPlay · {}", ap.name);
        Ok(Output { stream: Stream::AirPlay(ap), rate, channels: 2, device, producer, written: 0, shared, playing: false, default_device: false, speed: 1.0, target: Some(format!("airplay://{target}")), default_id: None })
    }

    fn open_virtual(rate: u32, channels: usize, gain: f32, speed: f64) -> Output {
        let capacity = (rate as usize * channels * 3 / 4).max(8192);
        let (producer, consumer) = rtrb::RingBuffer::<f32>::new(capacity);
        let shared = Arc::new(OutShared::default());
        shared.set_gain(gain);
        let running = Arc::new(AtomicBool::new(false));
        let alive = Arc::new(AtomicBool::new(true));
        let mut feeder = Feeder::new(consumer, shared.clone(), rate, channels);
        let (r, a) = (running.clone(), alive.clone());
        let period = Duration::from_millis(10);
        let per_tick = ((rate as f64 * speed * period.as_secs_f64()) as usize).max(1) * channels;
        std::thread::spawn(move || {
            let mut buf = vec![0f32; per_tick];
            while a.load(Ordering::Acquire) {
                std::thread::sleep(period);
                if r.load(Ordering::Acquire) {
                    feeder.fill(&mut buf);
                }
            }
        });
        Output {
            stream: Stream::Virtual { running, _stop: StopOnDrop(alive) },
            rate,
            channels,
            device: "Virtual output".into(),
            producer,
            written: 0,
            shared,
            playing: false,
            default_device: true,
            speed,
            target: None,
            default_id: None,
        }
    }

    pub fn free(&self) -> usize {
        self.producer.slots()
    }

    pub fn capacity(&self) -> usize {
        self.producer.buffer().capacity()
    }

    /// Pushes as much of `samples` (in this output's channel layout) as fits; returns how many.
    pub fn push(&mut self, samples: &[f32]) -> usize {
        let n = samples.len().min(self.producer.slots());
        if n == 0 {
            return 0;
        }
        if let Ok(mut chunk) = self.producer.write_chunk(n) {
            let (a, b) = chunk.as_mut_slices();
            a.copy_from_slice(&samples[..a.len()]);
            b.copy_from_slice(&samples[a.len()..n]);
            chunk.commit_all();
        }
        self.written += n as u64;
        n
    }

    /// Everything pushed so far is stale: the callback skips it.
    pub fn flush(&mut self) {
        self.shared.discard_until.store(self.written, Ordering::Release);
    }

    pub fn consumed(&self) -> u64 {
        self.shared.consumed.load(Ordering::Acquire)
    }

    /// Samples pushed but not yet played.
    pub fn buffered(&self) -> u64 {
        self.written.saturating_sub(self.consumed().max(self.shared.discard_until.load(Ordering::Acquire)))
    }

    pub fn play(&mut self) {
        if !self.playing {
            self.playing = match &self.stream {
                Stream::Device(s) => s.play().is_ok(),
                #[cfg(target_os = "windows")]
                Stream::Exclusive(x) => {
                    x.set_running(true);
                    true
                }
                Stream::AirPlay(a) => {
                    a.set_running(true);
                    true
                }
                Stream::Virtual { running, .. } => {
                    running.store(true, Ordering::Release);
                    true
                }
            };
        }
    }

    pub fn pause(&mut self) {
        if self.playing {
            match &self.stream {
                Stream::Device(s) => drop(s.pause()),
                #[cfg(target_os = "windows")]
                Stream::Exclusive(x) => x.set_running(false),
                Stream::AirPlay(a) => a.set_running(false),
                Stream::Virtual { running, .. } => running.store(false, Ordering::Release),
            }
            self.playing = false;
        }
    }

    /// True when this output is on `device` (`None`: the system default).
    pub fn device_matches(&self, device: Option<&str>) -> bool {
        match (device, &self.target) {
            (Some(d), Some(t)) => d == t,
            (_, Some(_)) => false,
            (None, None) => self.default_device,
            (Some(d), None) => d == self.device.trim_end_matches(" (exclusive)"),
        }
    }

    /// Windows: this output follows the system default, and the default is now another device.
    pub fn default_moved(&self) -> bool {
        let Some(opened) = &self.default_id else { return false };
        current_default_id(&cpal::default_host()).is_some_and(|now| &now != opened)
    }

    pub fn failed(&self) -> bool {
        self.shared.failed.load(Ordering::Acquire)
    }
}

/// The callback's side of the ring. Never locks or allocates.
pub(super) struct Feeder {
    consumer: rtrb::Consumer<f32>,
    shared: Arc<OutShared>,
    consumed: u64,
    gain: f32,
    channels: usize,
    eq: super::eq::EqState,
    /// A network speaker: it takes the volume itself and reports what it has played.
    network: bool,
}

impl Feeder {
    pub(super) fn new(consumer: rtrb::Consumer<f32>, shared: Arc<OutShared>, rate: u32, channels: usize) -> Feeder {
        let gain = f32::from_bits(shared.gain.load(Ordering::Relaxed));
        Feeder { consumer, shared, consumed: 0, gain, channels: channels.max(1), eq: super::eq::EqState::new(rate, channels), network: false }
    }

    /// For a network speaker: samples at unity gain, and `consumed` left to the sender.
    pub(super) fn for_network(mut self) -> Feeder {
        self.network = true;
        self.gain = 1.0;
        self
    }

    /// The ring index of the next sample this takes.
    pub(super) fn index(&self) -> u64 {
        self.consumed
    }

    pub(super) fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T]) {
        self.eq.sync(&self.shared.eq);
        // Skip what a flush made stale.
        let stale = self.shared.discard_until.load(Ordering::Acquire);
        if self.consumed < stale {
            let n = ((stale - self.consumed) as usize).min(self.consumer.slots());
            if let Ok(chunk) = self.consumer.read_chunk(n) {
                chunk.commit_all();
            }
            self.consumed += n as u64;
        }
        let target = if self.network { 1.0 } else { f32::from_bits(self.shared.gain.load(Ordering::Relaxed)) };
        let n = if self.consumed < stale { 0 } else { data.len().min(self.consumer.slots()) };
        let mut i = 0;
        if n > 0
            && let Ok(chunk) = self.consumer.read_chunk(n) {
                let (a, b) = chunk.as_slices();
                // Gain changes ramp over one callback so volume moves don't click; exactly 1.0
                // passes samples through untouched.
                let step = (target - self.gain) / n as f32;
                let mut g = self.gain;
                let eq = self.eq.active();
                let base = self.consumed as usize;
                for s in a.iter().chain(b.iter()) {
                    let x = if eq { self.eq.process(*s, (base + i) % self.channels) } else { *s };
                    let v = if g == 1.0 && step == 0.0 { x } else { x * g };
                    data[i] = T::from_sample(v);
                    g += step;
                    i += 1;
                }
                chunk.commit_all();
            }
        self.gain = target;
        if i < data.len() {
            if self.consumed >= stale && i > 0 {
                self.shared.underruns.fetch_add(1, Ordering::Relaxed);
            }
            for d in &mut data[i..] {
                *d = T::EQUILIBRIUM;
            }
        }
        self.consumed += i as u64;
        if !self.network {
            self.shared.consumed.store(self.consumed, Ordering::Release);
        }
    }
}

fn build<T>(dev: &cpal::Device, config: &cpal::StreamConfig, mut feeder: Feeder, shared: Arc<OutShared>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    dev.build_output_stream::<T, _, _>(
        *config,
        move |data: &mut [T], _| feeder.fill(data),
        move |e| {
            eprintln!("tonearm: audio output error: {e}");
            shared.failed.store(true, Ordering::Release);
        },
        None,
    )
    .map_err(|e| e.to_string())
}
