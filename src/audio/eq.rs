//! The headphone EQ: a parametric EQ (peaks and shelves, as AutoEq's presets describe them)
//! run in the device callback, so a change is heard at once and gapless joins and crossfades
//! stay untouched. Off, samples pass through as they are.
//!
//! The callback never locks or allocates: settings arrive through a version counter and a
//! mutex it only `try_lock`s, into fixed-size filter banks.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::config::{EqFilter, EqSettings, FilterKind};

pub const MAX_FILTERS: usize = 20;
const MAX_CHANNELS: usize = 8;

/// The settings the callback picks up.
#[derive(Debug, Default)]
pub struct EqShared {
    version: AtomicU64,
    settings: Mutex<EqSettings>,
}

impl EqShared {
    pub fn set(&self, s: &EqSettings) {
        *self.settings.lock().unwrap_or_else(|e| e.into_inner()) = s.clone();
        self.version.fetch_add(1, Ordering::Release);
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Coef {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

/// A biquad's coefficients (Robert Bristow-Johnson's cookbook), normalised by a0.
fn coef(f: &EqFilter, rate: f64) -> Coef {
    let freq = (f.freq as f64).clamp(10.0, rate * 0.49);
    let q = (f.q as f64).max(0.05);
    let a = 10f64.powf(f.gain as f64 / 40.0);
    let w0 = 2.0 * std::f64::consts::PI * freq / rate;
    let (sn, cs) = w0.sin_cos();
    let alpha = sn / (2.0 * q);
    let (b0, b1, b2, a0, a1, a2) = match f.kind {
        FilterKind::Peak => (1.0 + alpha * a, -2.0 * cs, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cs, 1.0 - alpha / a),
        FilterKind::LowShelf => {
            let k = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) - (a - 1.0) * cs + k),
                2.0 * a * ((a - 1.0) - (a + 1.0) * cs),
                a * ((a + 1.0) - (a - 1.0) * cs - k),
                (a + 1.0) + (a - 1.0) * cs + k,
                -2.0 * ((a - 1.0) + (a + 1.0) * cs),
                (a + 1.0) + (a - 1.0) * cs - k,
            )
        }
        FilterKind::HighShelf => {
            let k = 2.0 * a.sqrt() * alpha;
            (
                a * ((a + 1.0) + (a - 1.0) * cs + k),
                -2.0 * a * ((a - 1.0) + (a + 1.0) * cs),
                a * ((a + 1.0) + (a - 1.0) * cs - k),
                (a + 1.0) - (a - 1.0) * cs + k,
                2.0 * ((a - 1.0) - (a + 1.0) * cs),
                (a + 1.0) - (a - 1.0) * cs - k,
            )
        }
    };
    Coef { b0: b0 / a0, b1: b1 / a0, b2: b2 / a0, a1: a1 / a0, a2: a2 / a0 }
}

/// The response of `filters` at `freq`, in dB (for drawing the curve).
pub fn response_db(s: &EqSettings, freq: f64, rate: f64) -> f64 {
    let w = 2.0 * std::f64::consts::PI * freq / rate;
    let (c1, s1) = (w.cos(), -w.sin());
    let (c2, s2) = ((2.0 * w).cos(), -(2.0 * w).sin());
    let mut db = s.preamp as f64;
    for f in s.filters.iter().take(MAX_FILTERS) {
        let k = coef(f, rate);
        // H(e^jw) = (b0 + b1 z^-1 + b2 z^-2) / (1 + a1 z^-1 + a2 z^-2)
        let (nr, ni) = (k.b0 + k.b1 * c1 + k.b2 * c2, k.b1 * s1 + k.b2 * s2);
        let (dr, di) = (1.0 + k.a1 * c1 + k.a2 * c2, k.a1 * s1 + k.a2 * s2);
        db += 10.0 * ((nr * nr + ni * ni) / (dr * dr + di * di)).log10();
    }
    db
}

/// The callback's filter bank.
pub struct EqState {
    rate: f64,
    channels: usize,
    version: u64,
    on: bool,
    preamp: f32,
    n: usize,
    coefs: [Coef; MAX_FILTERS],
    /// x1, x2, y1, y2 per filter and channel.
    mem: [[f64; 4]; MAX_FILTERS * MAX_CHANNELS],
}

impl EqState {
    pub fn new(rate: u32, channels: usize) -> EqState {
        EqState { rate: rate as f64, channels: channels.clamp(1, MAX_CHANNELS), version: u64::MAX, on: false, preamp: 1.0, n: 0, coefs: [Coef::default(); MAX_FILTERS], mem: [[0.0; 4]; MAX_FILTERS * MAX_CHANNELS] }
    }

    /// Picks up new settings when there are some and the lock is free.
    pub fn sync(&mut self, shared: &EqShared) {
        let v = shared.version.load(Ordering::Acquire);
        if v == self.version {
            return;
        }
        let Ok(s) = shared.settings.try_lock() else { return };
        self.version = v;
        self.on = s.active();
        self.preamp = 10f32.powf(s.preamp.min(0.0) / 20.0);
        self.n = s.filters.len().min(MAX_FILTERS);
        for (i, f) in s.filters.iter().take(MAX_FILTERS).enumerate() {
            self.coefs[i] = coef(f, self.rate);
        }
        self.mem = [[0.0; 4]; MAX_FILTERS * MAX_CHANNELS];
    }

    pub fn active(&self) -> bool {
        self.on
    }

    /// Filters one interleaved sample on `channel`.
    #[inline]
    pub fn process(&mut self, x: f32, channel: usize) -> f32 {
        let ch = channel.min(self.channels - 1);
        let mut v = (x * self.preamp) as f64;
        for i in 0..self.n {
            let c = &self.coefs[i];
            let m = &mut self.mem[i * MAX_CHANNELS + ch];
            let y = c.b0 * v + c.b1 * m[0] + c.b2 * m[1] - c.a1 * m[2] - c.a2 * m[3];
            m[1] = m[0];
            m[0] = v;
            m[3] = m[2];
            m[2] = y;
            v = y;
        }
        v as f32
    }
}

/// Reads AutoEq's "ParametricEQ.txt" (also what Equalizer APO and many apps export):
/// `Preamp: -6.3 dB` and lines like `Filter 1: ON PK Fc 105 Hz Gain 6.5 dB Q 0.70`.
pub fn parse_parametric(text: &str, name: &str) -> Option<EqSettings> {
    let mut out = EqSettings { enabled: true, name: name.to_string(), ..Default::default() };
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if line.trim_start().to_ascii_lowercase().starts_with("preamp") {
            if let Some(v) = words.iter().find_map(|w| w.parse::<f32>().ok()) {
                out.preamp = v;
            }
            continue;
        }
        if !words.first().is_some_and(|w| w.eq_ignore_ascii_case("filter")) || !words.iter().any(|w| w.eq_ignore_ascii_case("on")) {
            continue;
        }
        let kind = if words.iter().any(|w| w.eq_ignore_ascii_case("PK") || w.eq_ignore_ascii_case("PEQ")) {
            FilterKind::Peak
        } else if words.iter().any(|w| w.eq_ignore_ascii_case("LSC") || w.eq_ignore_ascii_case("LS") || w.eq_ignore_ascii_case("LSQ")) {
            FilterKind::LowShelf
        } else if words.iter().any(|w| w.eq_ignore_ascii_case("HSC") || w.eq_ignore_ascii_case("HS") || w.eq_ignore_ascii_case("HSQ")) {
            FilterKind::HighShelf
        } else {
            continue;
        };
        let after = |key: &str| words.iter().position(|w| w.eq_ignore_ascii_case(key)).and_then(|i| words.get(i + 1)).and_then(|v| v.parse::<f32>().ok());
        let (Some(freq), Some(gain)) = (after("Fc"), after("Gain")) else { continue };
        let q = after("Q").unwrap_or(0.707);
        out.filters.push(EqFilter { kind, freq, gain, q });
    }
    (!out.filters.is_empty() || out.preamp != 0.0).then_some(out)
}

/// A few presets for when there's no measurement of your headphones.
pub fn built_in() -> Vec<EqSettings> {
    let p = |name: &str, preamp: f32, filters: &[(FilterKind, f32, f32, f32)]| EqSettings {
        enabled: true,
        name: name.to_string(),
        preamp,
        filters: filters.iter().map(|&(kind, freq, gain, q)| EqFilter { kind, freq, gain, q }).collect(),
    };
    use FilterKind::*;
    vec![
        p("Bass boost", -5.0, &[(LowShelf, 105.0, 5.0, 0.7)]),
        p("Warm", -3.0, &[(LowShelf, 150.0, 3.0, 0.7), (HighShelf, 8000.0, -2.0, 0.7)]),
        p("Bright", -3.5, &[(HighShelf, 6000.0, 3.5, 0.7)]),
        p("Vocal presence", -2.5, &[(Peak, 2500.0, 2.5, 1.0), (LowShelf, 120.0, -1.5, 0.7)]),
        p("Loudness (quiet listening)", -6.0, &[(LowShelf, 90.0, 6.0, 0.7), (HighShelf, 10000.0, 3.0, 0.7)]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_autoeq_presets() {
        let txt = "Preamp: -6.3 dB\nFilter 1: ON LSC Fc 105 Hz Gain 6.5 dB Q 0.70\nFilter 2: ON PK Fc 125 Hz Gain -2.7 dB Q 0.55\nFilter 3: OFF PK Fc 1 Hz Gain 1 dB Q 1\nFilter 6: ON HSC Fc 10000 Hz Gain -3.1 dB Q 0.70\n";
        let eq = parse_parametric(txt, "HD 600").unwrap();
        assert_eq!(eq.preamp, -6.3);
        assert_eq!(eq.filters.len(), 3);
        assert_eq!(eq.filters[0], EqFilter { kind: FilterKind::LowShelf, freq: 105.0, gain: 6.5, q: 0.7 });
        assert_eq!(eq.filters[2].kind, FilterKind::HighShelf);
    }

    #[test]
    fn filters_shape_the_response() {
        let mut eq = EqSettings { enabled: true, preamp: 0.0, ..Default::default() };
        eq.filters.push(EqFilter { kind: FilterKind::Peak, freq: 1000.0, gain: 6.0, q: 1.0 });
        assert!((response_db(&eq, 1000.0, 48000.0) - 6.0).abs() < 0.05);
        assert!(response_db(&eq, 50.0, 48000.0).abs() < 0.2);
        // A 1 kHz sine through the bank comes out about 6 dB (2×) louder.
        let shared = EqShared::default();
        shared.set(&eq);
        let mut st = EqState::new(48000, 1);
        st.sync(&shared);
        let peak = (0..48000).map(|i| st.process((i as f32 * 2.0 * std::f32::consts::PI * 1000.0 / 48000.0).sin() * 0.25, 0).abs()).skip(4000).fold(0f32, f32::max);
        assert!((peak / 0.25 - 2.0).abs() < 0.05, "gain {}", peak / 0.25);
    }
}
