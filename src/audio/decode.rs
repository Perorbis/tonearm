//! One song decoded to interleaved `f32` at its own sample rate and channel count. Integer
//! samples up to 24 bits convert to `f32` exactly, so nothing is lost before the output.
//! Encoder delay and padding are trimmed (gapless), and seeks land on the exact sample.

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, CODEC_TYPE_OPUS, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo, Track};
use symphonia::core::io::{MediaSource, MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;
use symphonia::core::units::Time;

enum Codec {
    Symphonia { decoder: Box<dyn symphonia::core::codecs::Decoder>, buf: Option<SampleBuffer<f32>> },
    Opus(Opus),
}

/// The format of what a decoder produces.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub rate: u32,
    pub channels: usize,
    /// Bits per sample the file stores, when it says (lossless files do).
    pub bits: Option<u32>,
}

pub struct TrackDecoder {
    reader: Box<dyn FormatReader>,
    codec: Codec,
    track_id: u32,
    pub format: Format,
    /// Frames in the song, when the container says.
    pub frames: Option<u64>,
    time_base: Option<symphonia::core::units::TimeBase>,
    /// Frames still to drop after a seek, to land on the exact sample.
    skip: u64,
    /// The frame the next decoded sample belongs to.
    pub position: u64,
}

impl TrackDecoder {
    /// `ext` is the file's suffix ("flac", "mp3", …), a hint for the probe.
    pub fn open(source: Box<dyn MediaSource>, ext: &str) -> Result<Self, String> {
        let mss = MediaSourceStream::new(source, MediaSourceStreamOptions { buffer_len: 256 << 10 });
        let mut hint = Hint::new();
        if !ext.is_empty() {
            hint.with_extension(ext);
        }
        let opts = FormatOptions { enable_gapless: true, ..Default::default() };
        let probed = symphonia::default::get_probe()
            .format(&hint, mss, &opts, &MetadataOptions { limit_visual_bytes: symphonia::core::meta::Limit::Maximum(0), ..Default::default() })
            .map_err(|e| describe(&e))?;
        let reader = probed.format;
        let track: &Track = reader
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL && (t.codec_params.sample_rate.is_some() || t.codec_params.codec == CODEC_TYPE_OPUS))
            .ok_or("This file has no audio track")?;
        let params = track.codec_params.clone();
        let track_id = track.id;
        let (codec, format) = if params.codec == CODEC_TYPE_OPUS {
            let opus = Opus::new(params.extra_data.as_deref().unwrap_or_default())?;
            let f = Format { rate: 48_000, channels: opus.channels, bits: None };
            (Codec::Opus(opus), f)
        } else {
            let decoder = symphonia::default::get_codecs()
                .make(&params, &DecoderOptions::default())
                .map_err(|e| format!("Unsupported audio format ({})", describe(&e)))?;
            let rate = params.sample_rate.ok_or("The file doesn't say its sample rate")?;
            let channels = params.channels.map(|c| c.count()).unwrap_or(2);
            let f = Format { rate, channels, bits: params.bits_per_sample.or(params.bits_per_coded_sample) };
            (Codec::Symphonia { decoder, buf: None }, f)
        };
        let frames = params.n_frames;
        Ok(TrackDecoder { reader, codec, track_id, format, frames, time_base: params.time_base, skip: 0, position: 0 })
    }

    pub fn duration_secs(&self) -> Option<f64> {
        self.frames.map(|f| f as f64 / self.format.rate as f64)
    }

    /// Appends the next packet's samples to `out`. False at the end of the song.
    pub fn next(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(p) => p,
                Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(false),
                Err(SymError::ResetRequired) => return Ok(false),
                Err(e) => return Err(describe(&e)),
            };
            if packet.track_id() != self.track_id {
                continue;
            }
            let ch = self.format.channels;
            let start = out.len();
            match &mut self.codec {
                Codec::Symphonia { decoder, buf } => {
                    let decoded = match decoder.decode(&packet) {
                        Ok(d) => d,
                        // A damaged packet is skipped, as players do.
                        Err(SymError::DecodeError(_)) => continue,
                        Err(e) => return Err(describe(&e)),
                    };
                    let spec = *decoded.spec();
                    let frames = decoded.frames();
                    if buf.as_ref().is_none_or(|b| b.capacity() < decoded.capacity() * spec.channels.count()) {
                        *buf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
                    }
                    let Some(b) = buf.as_mut() else { continue };
                    b.copy_interleaved_ref(decoded);
                    let samples = &b.samples()[..frames * spec.channels.count()];
                    let trim_start = (packet.trim_start as usize).min(frames);
                    let trim_end = (packet.trim_end as usize).min(frames - trim_start);
                    out.extend_from_slice(&samples[trim_start * ch..(frames - trim_end) * ch]);
                }
                Codec::Opus(o) => o.decode(&packet.data, out)?,
            }
            let mut got = ((out.len() - start) / ch.max(1)) as u64;
            if self.skip > 0 {
                let drop = self.skip.min(got);
                out.drain(start..start + drop as usize * ch);
                self.skip -= drop;
                got -= drop;
            }
            self.position += got;
            if got > 0 {
                return Ok(true);
            }
        }
    }

    /// Moves to `secs`; returns the frame the next sample belongs to.
    pub fn seek(&mut self, secs: f64) -> Result<u64, String> {
        let secs = secs.max(0.0);
        let to = SeekTo::Time { time: Time::from(secs), track_id: Some(self.track_id) };
        match self.reader.seek(SeekMode::Accurate, to) {
            Ok(seeked) => {
                let frames_at = |ts: u64| match self.time_base {
                    Some(tb) => {
                        let t = tb.calc_time(ts);
                        ((t.seconds as f64 + t.frac) * self.format.rate as f64).round() as u64
                    }
                    None => ts,
                };
                let actual = frames_at(seeked.actual_ts);
                let required = frames_at(seeked.required_ts);
                self.skip = required.saturating_sub(actual);
                // The first sample handed out after the skip is the required one.
                self.position = required.max(actual);
                match &mut self.codec {
                    Codec::Symphonia { decoder, .. } => decoder.reset(),
                    Codec::Opus(o) => o.reset(),
                }
                Ok(required.max(actual))
            }
            Err(e) => Err(format!("Can't seek here ({})", describe(&e))),
        }
    }
}

fn describe(e: &SymError) -> String {
    match e {
        SymError::IoError(io) => io.to_string(),
        SymError::DecodeError(d) => format!("damaged audio: {d}"),
        SymError::SeekError(_) => "can't seek in this file".into(),
        SymError::Unsupported(what) => format!("unsupported {what}"),
        SymError::LimitError(what) => format!("too large: {what}"),
        SymError::ResetRequired => "the stream changed format".into(),
    }
}

/// Opus through opuscule, from the Ogg `OpusHead` (RFC 7845).
struct Opus {
    decoder: opuscule::Decoder,
    channels: usize,
    pre_skip: usize,
    skip: usize,
    gain: f32,
    buffer: Vec<f32>,
}

impl Opus {
    fn new(head: &[u8]) -> Result<Self, String> {
        if head.len() < 19 || &head[..8] != b"OpusHead" {
            return Err("Opus track without an OpusHead header".into());
        }
        let channels = head[9] as usize;
        if head[18] != 0 || !(1..=2).contains(&channels) {
            return Err(format!("Opus with {channels} channels isn't supported"));
        }
        let pre_skip = u16::from_le_bytes([head[10], head[11]]) as usize;
        let gain_db = i16::from_le_bytes([head[16], head[17]]) as f32 / 256.0;
        let layout = if channels == 1 { opuscule::Channels::Mono } else { opuscule::Channels::Stereo };
        Ok(Opus {
            decoder: opuscule::Decoder::new(opuscule::SampleRate::Hz48000, layout),
            channels,
            pre_skip,
            skip: pre_skip,
            gain: 10f32.powf(gain_db / 20.0),
            buffer: vec![0.0; 5760 * channels],
        })
    }

    fn reset(&mut self) {
        let layout = if self.channels == 1 { opuscule::Channels::Mono } else { opuscule::Channels::Stereo };
        self.decoder = opuscule::Decoder::new(opuscule::SampleRate::Hz48000, layout);
        // A decoder restarted mid-stream needs a little run-in, as at the start.
        self.skip = self.pre_skip.min(312);
    }

    fn decode(&mut self, packet: &[u8], out: &mut Vec<f32>) -> Result<(), String> {
        let frames = match self.decoder.decode(Some(packet), &mut self.buffer, false) {
            Ok(f) => f,
            Err(opuscule::Error::InvalidPacket) => return Ok(()),
            Err(e) => return Err(format!("Opus: {e}")),
        };
        let start = self.skip.min(frames);
        self.skip -= start;
        let g = self.gain;
        out.extend(self.buffer[start * self.channels..frames * self.channels].iter().map(|s| s * g));
        Ok(())
    }
}
