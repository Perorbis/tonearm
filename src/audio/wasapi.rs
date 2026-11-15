//! Windows exclusive mode: the device opened for Tonearm alone, at the song's own sample rate
//! and in an integer format the DAC takes directly, bypassing the Windows mixer, so a 96 kHz
//! file reaches the DAC as 96 kHz untouched (as macOS does in shared mode).
//!
//! An event-driven WASAPI render thread pulls from the same lock-free ring the shared-mode
//! callback does. If the device refuses (another app holds it, or exclusive use is disabled in
//! its properties), opening fails and the caller falls back to shared mode.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::thread::JoinHandle;

use windows::Win32::Devices::Properties::DEVPKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::{
    AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED, AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, DEVICE_STATE_ACTIVE, IAudioClient, IAudioRenderClient,
    IMMDevice, IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE, WAVEFORMATEXTENSIBLE_0, eConsole, eRender,
};
use windows::Win32::Media::KernelStreaming::{KSDATAFORMAT_SUBTYPE_PCM, WAVE_FORMAT_EXTENSIBLE};
use windows::Win32::Media::Multimedia::KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
use windows::Win32::System::Com::{CLSCTX_ALL, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, STGM_READ};
use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;

use super::output::{Feeder, OutShared};

/// How samples are laid out in the device's buffer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Sample {
    /// 24 bits in a 32-bit container, as most USB DACs take them.
    I24in32,
    I32,
    I24Packed,
    I16,
    F32,
}

impl Sample {
    fn bytes(self) -> usize {
        match self {
            Sample::I16 => 2,
            Sample::I24Packed => 3,
            _ => 4,
        }
    }
    fn bits(self) -> (u16, u16) {
        match self {
            Sample::I24in32 => (32, 24),
            Sample::I32 | Sample::F32 => (32, 32),
            Sample::I24Packed => (24, 24),
            Sample::I16 => (16, 16),
        }
    }
}

fn wave_format(rate: u32, channels: u16, s: Sample) -> WAVEFORMATEXTENSIBLE {
    let (container, valid) = s.bits();
    let block = channels * container / 8;
    WAVEFORMATEXTENSIBLE {
        Format: WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_EXTENSIBLE as u16,
            nChannels: channels,
            nSamplesPerSec: rate,
            nAvgBytesPerSec: rate * block as u32,
            nBlockAlign: block,
            wBitsPerSample: container,
            cbSize: (std::mem::size_of::<WAVEFORMATEXTENSIBLE>() - std::mem::size_of::<WAVEFORMATEX>()) as u16,
        },
        Samples: WAVEFORMATEXTENSIBLE_0 { wValidBitsPerSample: valid },
        dwChannelMask: if channels == 1 { 0x4 } else if channels == 2 { 0x3 } else { 0 },
        SubFormat: if s == Sample::F32 { KSDATAFORMAT_SUBTYPE_IEEE_FLOAT } else { KSDATAFORMAT_SUBTYPE_PCM },
    }
}

/// The exclusive stream: a render thread, playing or writing silence.
pub struct Exclusive {
    pub rate: u32,
    pub channels: usize,
    pub name: String,
    running: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Exclusive {
    pub fn set_running(&self, on: bool) {
        self.running.store(on, Ordering::Release);
    }
}

impl Drop for Exclusive {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the event was created by this module and is closed once.
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// The device's name as cpal reports it, so the settings' device picker matches.
unsafe fn friendly_name(device: &IMMDevice) -> Option<String> {
    unsafe {
        let store: IPropertyStore = device.OpenPropertyStore(STGM_READ).ok()?;
        let value = store.GetValue(&DEVPKEY_Device_FriendlyName as *const _ as *const _).ok()?;
        let inner = &value.Anonymous.Anonymous;
        if inner.vt != VT_LPWSTR {
            return None;
        }
        let ptr = *(&inner.Anonymous as *const _ as *const *const u16);
        if ptr.is_null() {
            return None;
        }
        let mut len = 0;
        while len < 4096 && *ptr.add(len) != 0 {
            len += 1;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len)))
    }
}

unsafe fn find_device(enumerator: &IMMDeviceEnumerator, want: Option<&str>) -> windows::core::Result<IMMDevice> {
    unsafe {
        if let Some(want) = want {
            let all = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE)?;
            for i in 0..all.GetCount()? {
                let d = all.Item(i)?;
                if friendly_name(&d).as_deref() == Some(want) {
                    return Ok(d);
                }
            }
        }
        enumerator.GetDefaultAudioEndpoint(eRender, eConsole)
    }
}

/// Everything the render loop needs, made on its thread (COM objects stay where they're made).
struct Opened {
    client: IAudioClient,
    render: IAudioRenderClient,
    event: Handle,
    frames: u32,
    rate: u32,
    channels: u16,
    sample: Sample,
    name: String,
}

unsafe fn init(device_name: Option<&str>, rate: u32, channels: usize) -> Result<Opened, String> {
    unsafe {
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
        let device = find_device(&enumerator, device_name).map_err(|e| e.to_string())?;
        let name = friendly_name(&device).unwrap_or_else(|| "Output device".into());
        let channels = channels.clamp(1, 8) as u16;
        let probe: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
        // The song's rate first; the engine resamples to another only when the DAC lacks it.
        let mut rates = vec![rate];
        rates.extend([96_000, 48_000, 44_100, 192_000, 88_200, 176_400].into_iter().filter(|r| *r != rate));
        let samples = [Sample::I24in32, Sample::I32, Sample::I24Packed, Sample::I16, Sample::F32];
        let mut chosen = None;
        'search: for ch in [channels, 2] {
            for r in &rates {
                for s in samples {
                    let wf = wave_format(*r, ch, s);
                    if probe.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wf as *const _ as *const WAVEFORMATEX, None).is_ok() {
                        chosen = Some((*r, ch, s, wf));
                        break 'search;
                    }
                }
            }
        }
        drop(probe);
        let Some((rate, channels, sample, wf)) = chosen else { return Err("the device takes no exclusive format Tonearm can send".into()) };
        let fmt = &wf as *const _ as *const WAVEFORMATEX;
        let mut client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
        let mut period = 0i64;
        let mut min_period = 0i64;
        client.GetDevicePeriod(Some(&mut period), Some(&mut min_period)).map_err(|e| e.to_string())?;
        let mut result = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, fmt, None);
        if let Err(e) = &result
            && e.code() == AUDCLNT_E_BUFFER_SIZE_NOT_ALIGNED {
                // The documented dance: take the aligned size, make a new client with it.
                let frames = client.GetBufferSize().map_err(|e| e.to_string())?;
                period = (10_000_000.0 * frames as f64 / rate as f64 + 0.5) as i64;
                client = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
                result = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, fmt, None);
            }
        result.map_err(|e| format!("exclusive mode refused: {e}"))?;
        let event = Handle(CreateEventW(None, false, false, None).map_err(|e| e.to_string())?);
        client.SetEventHandle(event.0).map_err(|e| e.to_string())?;
        let frames = client.GetBufferSize().map_err(|e| e.to_string())?;
        let render: IAudioRenderClient = client.GetService().map_err(|e| e.to_string())?;
        Ok(Opened { client, render, event, frames, rate, channels, sample, name })
    }
}

fn write(sample: Sample, src: &[f32], dst: &mut [u8]) {
    match sample {
        Sample::F32 => {
            for (s, d) in src.iter().zip(dst.chunks_exact_mut(4)) {
                d.copy_from_slice(&s.to_le_bytes());
            }
        }
        Sample::I16 => {
            for (s, d) in src.iter().zip(dst.chunks_exact_mut(2)) {
                d.copy_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
            }
        }
        Sample::I24in32 | Sample::I24Packed => {
            let step = sample.bytes();
            for (s, d) in src.iter().zip(dst.chunks_exact_mut(step)) {
                // 24-bit sources come back exactly: they reached f32 as n / 2^23.
                let v = ((*s as f64).clamp(-1.0, 1.0) * 8_388_608.0).round().clamp(-8_388_608.0, 8_388_607.0) as i32;
                let b = if sample == Sample::I24in32 { (v << 8).to_le_bytes() } else { v.to_le_bytes() };
                if step == 4 { d.copy_from_slice(&b) } else { d.copy_from_slice(&b[..3]) }
            }
        }
        Sample::I32 => {
            for (s, d) in src.iter().zip(dst.chunks_exact_mut(4)) {
                let v = ((*s as f64).clamp(-1.0, 1.0) * 2_147_483_648.0).round().clamp(-2_147_483_648.0, 2_147_483_647.0) as i32;
                d.copy_from_slice(&v.to_le_bytes());
            }
        }
    }
}

/// Opens `device_name` (the default when `None` or gone) in exclusive mode, at `rate` when the
/// DAC has it, and starts feeding it from `feeder`. Returns the rate and channels it took; the
/// feeder must then be made for those (the caller makes it through `make_feeder`).
pub(super) fn open(device_name: Option<&str>, rate: u32, channels: usize, shared: Arc<OutShared>, make_feeder: impl FnOnce(u32, usize) -> Feeder + Send + 'static) -> Result<Exclusive, String> {
    let (tx, rx) = mpsc::channel::<Result<(u32, usize, String), String>>();
    let running = Arc::new(AtomicBool::new(false));
    let stop = Arc::new(AtomicBool::new(false));
    let (r, st) = (running.clone(), stop.clone());
    let want = device_name.map(str::to_string);
    let thread = std::thread::Builder::new()
        .name("tonearm-exclusive".into())
        .spawn(move || {
            // SAFETY: COM on this thread for its lifetime; every COM object below lives and dies
            // on it; buffers come from the render client and are released before the next wait.
            unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let opened = match init(want.as_deref(), rate, channels) {
                    Ok(o) => o,
                    Err(e) => {
                        let _ = tx.send(Err(e));
                        CoUninitialize();
                        return;
                    }
                };
                let ch = opened.channels as usize;
                let mut feeder = make_feeder(opened.rate, ch);
                let _ = tx.send(Ok((opened.rate, ch, opened.name.clone())));
                let frame_bytes = ch * opened.sample.bytes();
                let mut buf = vec![0f32; opened.frames as usize * ch];
                // Silence first, then start.
                if let Ok(p) = opened.render.GetBuffer(opened.frames) {
                    std::ptr::write_bytes(p, 0, opened.frames as usize * frame_bytes);
                    let _ = opened.render.ReleaseBuffer(opened.frames, 0);
                }
                if opened.client.Start().is_err() {
                    shared.failed.store(true, Ordering::Release);
                }
                while !st.load(Ordering::Acquire) {
                    if WaitForSingleObject(opened.event.0, 2000) != WAIT_OBJECT_0 {
                        continue;
                    }
                    let Ok(p) = opened.render.GetBuffer(opened.frames) else {
                        shared.failed.store(true, Ordering::Release);
                        break;
                    };
                    let dst = std::slice::from_raw_parts_mut(p, opened.frames as usize * frame_bytes);
                    if r.load(Ordering::Acquire) {
                        feeder.fill(&mut buf[..]);
                        write(opened.sample, &buf, dst);
                    } else {
                        dst.fill(0);
                    }
                    if opened.render.ReleaseBuffer(opened.frames, 0).is_err() {
                        shared.failed.store(true, Ordering::Release);
                        break;
                    }
                }
                let _ = opened.client.Stop();
                drop(opened);
                CoUninitialize();
            }
        })
        .map_err(|e| e.to_string())?;
    match rx.recv() {
        Ok(Ok((rate, channels, name))) => Ok(Exclusive { rate, channels, name, running, stop, thread: Some(thread) }),
        Ok(Err(e)) => {
            let _ = thread.join();
            Err(e)
        }
        Err(_) => Err("the exclusive-mode thread stopped".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_24_bit_samples_exactly() {
        let src = [8_388_607.0 / 8_388_608.0, -1.0, 0.5];
        let mut dst = [0u8; 12];
        write(Sample::I24in32, &src, &mut dst);
        assert_eq!(i32::from_le_bytes(dst[0..4].try_into().unwrap()) >> 8, 8_388_607);
        assert_eq!(i32::from_le_bytes(dst[4..8].try_into().unwrap()) >> 8, -8_388_608);
        assert_eq!(i32::from_le_bytes(dst[8..12].try_into().unwrap()) >> 8, 4_194_304);
    }
}
