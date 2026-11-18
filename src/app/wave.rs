//! The bars that mark the song playing in a list. While it plays they dance: `poll` gives each
//! bar a new height a few times a second and the renderer springs it there, so no view runs for
//! it. Paused, they settle into the shape of the static icon.

use rune::Live;

/// The bars, as the icon draws them.
pub const BARS: usize = 5;
/// The box the bars stand in, in points.
pub const SIZE: f32 = 15.0;
/// The icon's 24-point grid, scaled into `SIZE`.
const UNIT: f32 = SIZE / 24.0;
pub const BAR_W: f32 = 2.1 * UNIT;
/// Each bar's centre across, and its height at rest (the icon's strokes with their round caps).
const X: [f32; BARS] = [4.0 * UNIT, 8.0 * UNIT, 12.0 * UNIT, 16.0 * UNIT, 20.0 * UNIT];
const REST: [f32; BARS] = [6.1 * UNIT, 13.1 * UNIT, 8.1 * UNIT, 17.1 * UNIT, 6.1 * UNIT];
/// The shortest and tallest a dancing bar gets.
const LOW: f32 = 3.0 * UNIT;
const HIGH: f32 = 21.0 * UNIT;
/// Seconds between new heights while playing; the spring that carries a bar to its new height
/// takes a little longer, so the bars never quite stop.
pub const STEP: f64 = 0.15;
/// The spring a bar moves on.
pub const SPRING: rune::Spring = rune::Spring::new(0.22, 0.0);

pub struct Wave {
    pub bars: [Live<[f32; 4]>; BARS],
    seed: u32,
    /// When the bars get their next heights, while they dance.
    next: Option<f64>,
}

impl Default for Wave {
    fn default() -> Self {
        Wave { bars: std::array::from_fn(|i| Live::new(rect(i, REST[i]))), seed: 0x9E37_79B9, next: None }
    }
}

/// Bar `i` at height `h`, centred in the box: [x, y, width, height].
pub fn rect(i: usize, h: f32) -> [f32; 4] {
    let h = h.clamp(BAR_W, SIZE);
    [X[i] - BAR_W / 2.0, (SIZE - h) / 2.0, BAR_W, h]
}

/// Bar `i` at rest.
pub fn rest(i: usize) -> [f32; 4] {
    rect(i, REST[i])
}

impl Wave {
    /// Moves the bars on: new heights when they're due while `dancing`, the resting shape
    /// otherwise. Returns when to come back, while they dance.
    pub fn tick(&mut self, dancing: bool, now: f64) -> Option<f64> {
        if !dancing {
            if self.next.take().is_some() {
                for (i, bar) in self.bars.iter().enumerate() {
                    bar.set(rest(i));
                }
            }
            return None;
        }
        if let Some(due) = self.next
            && now < due
        {
            return Some(due);
        }
        for i in 0..BARS {
            let h = LOW + (HIGH - LOW) * self.random();
            self.bars[i].set(rect(i, h));
        }
        let due = now + STEP;
        self.next = Some(due);
        Some(due)
    }

    /// 0..1, from a small xorshift: the bars only need to look lively.
    fn random(&mut self) -> f32 {
        let mut x = self.seed;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.seed = x;
        (x >> 8) as f32 / (1u32 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dances_while_playing_and_rests_when_stopped() {
        let mut w = Wave::default();
        let at_rest: Vec<[f32; 4]> = w.bars.iter().map(Live::get).collect();
        assert_eq!(w.tick(false, 0.0), None, "nothing to do at rest");

        assert_eq!(w.tick(true, 1.0), Some(1.0 + STEP));
        let first: Vec<[f32; 4]> = w.bars.iter().map(Live::get).collect();
        assert_ne!(first, at_rest);
        // Not due yet: the same heights, and the same time to come back.
        assert_eq!(w.tick(true, 1.05), Some(1.0 + STEP));
        assert_eq!(w.bars.iter().map(Live::get).collect::<Vec<_>>(), first);
        assert_eq!(w.tick(true, 1.0 + STEP), Some(1.0 + STEP + STEP));

        assert_eq!(w.tick(false, 2.0), None);
        assert_eq!(w.bars.iter().map(Live::get).collect::<Vec<_>>(), at_rest);
    }

    #[test]
    fn bars_stay_centred_in_the_box() {
        let mut w = Wave::default();
        for n in 0..200 {
            w.tick(true, n as f64);
            for bar in &w.bars {
                let [x, y, bw, h] = bar.get();
                assert!(x >= 0.0 && x + bw <= SIZE);
                assert!((LOW..=HIGH).contains(&h), "height {h}");
                assert!((y + h / 2.0 - SIZE / 2.0).abs() < 1e-4);
            }
        }
    }
}
