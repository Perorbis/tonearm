//! From a song's format to the output's: ReplayGain (when on), resampling (only when the
//! device can't run at the song's rate) and channel layout. With matching rates, unity gain
//! and the same channels, samples pass through untouched.

use rubato::{FftFixedIn, Resampler};

const CHUNK: usize = 1024;

struct Resample {
    inner: FftFixedIn<f32>,
    /// Planar input waiting for a full chunk.
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
}

pub struct Converter {
    in_ch: usize,
    out_ch: usize,
    gain: f32,
    resample: Option<Resample>,
    planar_out: Vec<f32>,
}

impl Converter {
    pub fn out_channels(&self) -> usize {
        self.out_ch
    }

    pub fn new(in_rate: u32, in_ch: usize, out_rate: u32, out_ch: usize, gain: f32) -> Converter {
        let in_ch = in_ch.max(1);
        let resample = (in_rate != out_rate)
            .then(|| FftFixedIn::<f32>::new(in_rate as usize, out_rate as usize, CHUNK, 2, in_ch).ok())
            .flatten()
            .map(|inner| {
                let max = inner.output_frames_max();
                Resample { inner, input: vec![Vec::with_capacity(CHUNK); in_ch], output: vec![vec![0.0; max]; in_ch] }
            });
        Converter { in_ch, out_ch: out_ch.max(1), gain, resample, planar_out: Vec::new() }
    }

    pub fn is_resampling(&self) -> bool {
        self.resample.is_some()
    }

    /// Converts interleaved `input`, appending to `out`.
    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.gain != 1.0 {
            // ReplayGain: scaled copies, never in place on the decoder's buffer.
            let scaled: Vec<f32> = input.iter().map(|s| s * self.gain).collect();
            return self.process_scaled(&scaled, out);
        }
        self.process_scaled(input, out)
    }

    fn process_scaled(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let in_ch = self.in_ch;
        let out_ch = self.out_ch;
        let Some(r) = self.resample.as_mut() else {
            map_channels(input, in_ch, out_ch, out);
            return;
        };
        let mut frames = input.chunks_exact(in_ch);
        loop {
            let need = r.inner.input_frames_next();
            let have = r.input[0].len();
            let take = need - have;
            let mut taken = 0;
            for frame in frames.by_ref().take(take) {
                for (c, s) in frame.iter().enumerate() {
                    r.input[c].push(*s);
                }
                taken += 1;
            }
            if have + taken < need {
                return;
            }
            if let Ok((_, produced)) = r.inner.process_into_buffer(&r.input, &mut r.output, None) {
                interleave(&r.output, produced, &mut self.planar_out);
                map_channels(&self.planar_out, in_ch, out_ch, out);
            }
            for ch in &mut r.input {
                ch.clear();
            }
        }
    }

    /// The resampler's tail at the end of a song.
    pub fn finish(&mut self, out: &mut Vec<f32>) {
        let in_ch = self.in_ch;
        let out_ch = self.out_ch;
        if let Some(r) = self.resample.as_mut() {
            if r.input[0].is_empty() {
                return;
            }
            let input = std::mem::take(&mut r.input);
            if let Ok((_, produced)) = r.inner.process_partial_into_buffer(Some(&input), &mut r.output, None) {
                interleave(&r.output, produced, &mut self.planar_out);
                map_channels(&self.planar_out, in_ch, out_ch, out);
            }
            r.input = vec![Vec::with_capacity(CHUNK); in_ch];
            r.inner.reset();
        }
    }

    pub fn reset(&mut self) {
        if let Some(r) = self.resample.as_mut() {
            r.inner.reset();
            for ch in &mut r.input {
                ch.clear();
            }
        }
    }
}

fn interleave(planar: &[Vec<f32>], frames: usize, out: &mut Vec<f32>) {
    out.clear();
    out.reserve(frames * planar.len());
    for i in 0..frames {
        for ch in planar {
            out.push(ch[i]);
        }
    }
}

/// Interleaved `in_ch` channels to `out_ch`: mono to both speakers, surround folded to stereo,
/// extra output channels silent.
fn map_channels(input: &[f32], in_ch: usize, out_ch: usize, out: &mut Vec<f32>) {
    if in_ch == out_ch {
        out.extend_from_slice(input);
        return;
    }
    out.reserve(input.len() / in_ch * out_ch);
    const H: f32 = std::f32::consts::FRAC_1_SQRT_2;
    for f in input.chunks_exact(in_ch) {
        match (in_ch, out_ch) {
            (1, _) => {
                out.push(f[0]);
                out.push(f[0]);
                out.extend(std::iter::repeat_n(0.0, out_ch.saturating_sub(2)));
            }
            // 5.1 / 7.1 (FL FR FC LFE BL BR …) folded to stereo.
            (6 | 8, 2) => {
                let (l, r) = (f[0] + H * f[2] + H * f[4], f[1] + H * f[2] + H * f[5]);
                let k = 1.0 / (1.0 + 2.0 * H);
                out.push(l * k);
                out.push(r * k);
            }
            _ => {
                for c in 0..out_ch {
                    out.push(if c < in_ch { f[c] } else { 0.0 });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_through_untouched() {
        let mut c = Converter::new(96_000, 2, 96_000, 2, 1.0);
        let input: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.37).sin()).collect();
        let mut out = Vec::new();
        c.process(&input, &mut out);
        assert_eq!(out, input, "same rate, unity gain and channels: bit for bit");
        assert!(!c.is_resampling());
    }

    #[test]
    fn mono_reaches_both_speakers() {
        let mut out = Vec::new();
        map_channels(&[0.5, -0.5], 1, 2, &mut out);
        assert_eq!(out, vec![0.5, 0.5, -0.5, -0.5]);
    }

    #[test]
    fn resamples_to_the_device_rate() {
        let mut c = Converter::new(96_000, 2, 48_000, 2, 1.0);
        let input: Vec<f32> = (0..96_000 * 2).map(|i| ((i / 2) as f32 * 0.01).sin() * 0.5).collect();
        let mut out = Vec::new();
        c.process(&input, &mut out);
        c.finish(&mut out);
        let frames = out.len() / 2;
        assert!((47_000..=49_100).contains(&frames), "about a second at 48 kHz: {frames}");
    }
}
