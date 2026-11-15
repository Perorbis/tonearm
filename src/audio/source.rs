//! A song streamed from the server into a temporary file (or, when asked, into memory),
//! readable (and seekable) while it downloads. On disk, a 200 MB hi-res FLAC costs a few
//! kilobytes of RAM; in memory, it never touches the disk. A seek past what has arrived
//! restarts the download there with an HTTP range request, then the gaps are filled in
//! afterwards.

use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

use symphonia::core::io::MediaSource;

/// A jump further than this from the download's position restarts it there.
const JUMP: u64 = 1 << 20;
const CHUNK: usize = 64 << 10;

/// Byte ranges of the file that have arrived, sorted and merged.
#[derive(Debug, Default, Clone)]
struct Ranges(Vec<(u64, u64)>);

impl Ranges {
    fn insert(&mut self, start: u64, end: u64) {
        if start >= end {
            return;
        }
        let v = &mut self.0;
        let i = v.partition_point(|r| r.1 < start);
        let mut s = start;
        let mut e = end;
        let mut j = i;
        while j < v.len() && v[j].0 <= e {
            s = s.min(v[j].0);
            e = e.max(v[j].1);
            j += 1;
        }
        v.splice(i..j, [(s, e)]);
    }
    /// The end of the arrived range holding `pos`.
    fn end_from(&self, pos: u64) -> Option<u64> {
        let i = self.0.partition_point(|r| r.1 <= pos);
        self.0.get(i).filter(|r| r.0 <= pos).map(|r| r.1)
    }
    /// The first byte at or after `from` that hasn't arrived, wrapping to 0.
    fn first_gap(&self, from: u64, len: u64) -> Option<u64> {
        let at = |p: u64| -> Option<u64> {
            let mut p = p;
            loop {
                if p >= len {
                    return None;
                }
                match self.end_from(p) {
                    Some(e) => p = e,
                    None => return Some(p),
                }
            }
        };
        at(from).or_else(|| at(0))
    }
    fn covered(&self) -> u64 {
        self.0.iter().map(|r| r.1 - r.0).sum()
    }
}

#[derive(Debug, Default)]
struct Dl {
    len: Option<u64>,
    content_type: String,
    ranges: Ranges,
    /// Where the reader waits, when that hasn't arrived.
    want: Option<u64>,
    error: Option<String>,
    complete: bool,
}

#[derive(Debug, Default)]
struct Shared {
    dl: Mutex<Dl>,
    changed: Condvar,
    cancelled: AtomicBool,
    /// Set to break a reader out of a wait (the engine wants its thread back).
    interrupt: AtomicBool,
    read_pos: AtomicU64,
}

impl Shared {
    fn lock(&self) -> std::sync::MutexGuard<'_, Dl> {
        self.dl.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Bytes streamed into memory right now, across every download (for the statistics).
static MEMORY_BYTES: AtomicU64 = AtomicU64::new(0);
/// Bytes received from the server since launch.
static RECEIVED_BYTES: AtomicU64 = AtomicU64::new(0);

/// Deletes song files a previous run left behind (it quit before it could), sparing any this
/// run may have started already.
pub fn clean_leftovers(dir: &Path) {
    let started = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    let Ok(read) = std::fs::read_dir(dir) else { return };
    for e in read.flatten() {
        if e.metadata().is_ok_and(|m| m.is_file() && m.modified().is_ok_and(|t| t < started)) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Song bytes held in memory now.
pub fn memory_bytes() -> u64 {
    MEMORY_BYTES.load(Ordering::Relaxed)
}

/// Song bytes downloaded since launch.
pub fn received_bytes() -> u64 {
    RECEIVED_BYTES.load(Ordering::Relaxed)
}

/// Where a download's bytes go: a temporary file, deleted once the reader and the downloader
/// are both done with it, or a buffer in memory, freed then.
#[derive(Debug)]
enum Store {
    Disk { reader: File, writer: File, path: PathBuf },
    /// A song kept offline: read in place, never written or deleted.
    Local(File),
    Memory(RwLock<Vec<u8>>),
}

impl Store {
    fn read_at(&self, buf: &mut [u8], at: u64) -> io::Result<usize> {
        match self {
            Store::Disk { reader, .. } | Store::Local(reader) => read_at(reader, buf, at),
            Store::Memory(m) => {
                let data = m.read().unwrap_or_else(std::sync::PoisonError::into_inner);
                let at = at as usize;
                if at >= data.len() {
                    return Ok(0);
                }
                let n = buf.len().min(data.len() - at);
                buf[..n].copy_from_slice(&data[at..at + n]);
                Ok(n)
            }
        }
    }

    fn write_at(&self, buf: &[u8], at: u64) -> io::Result<()> {
        match self {
            Store::Disk { writer, .. } => write_all_at(writer, buf, at),
            Store::Local(_) => Ok(()),
            Store::Memory(m) => {
                let mut data = m.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                let at = at as usize;
                let end = at + buf.len();
                if data.len() < end {
                    let before = data.capacity();
                    data.resize(end, 0);
                    MEMORY_BYTES.fetch_add((data.capacity() - before) as u64, Ordering::Relaxed);
                }
                data[at..end].copy_from_slice(buf);
                Ok(())
            }
        }
    }

    /// Room for the whole file up front, so a known length doesn't grow the buffer in steps.
    fn reserve(&self, len: u64) {
        if let Store::Memory(m) = self {
            // A length the server made up (or a huge file) grows as it arrives instead.
            if len > 0 && len < (4u64 << 30) {
                let mut data = m.write().unwrap_or_else(std::sync::PoisonError::into_inner);
                let before = data.capacity();
                let more = (len as usize).saturating_sub(data.len());
                data.reserve_exact(more);
                MEMORY_BYTES.fetch_add((data.capacity() - before) as u64, Ordering::Relaxed);
            }
        }
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        match self {
            Store::Disk { path, .. } => {
                let _ = std::fs::remove_file(path);
            }
            Store::Local(_) => {}
            Store::Memory(m) => {
                let cap = m.get_mut().map_or(0, |d| d.capacity());
                MEMORY_BYTES.fetch_sub(cap as u64, Ordering::Relaxed);
            }
        }
    }
}

/// The engine's view of a download: how much is ready, and a way to stop it.
#[derive(Clone, Debug)]
pub struct Download {
    shared: Arc<Shared>,
}

impl Download {
    /// True when `bytes` past the reader's position have arrived (or the file is complete), so a
    /// decode won't block on the network.
    pub fn ready_ahead(&self, bytes: u64) -> bool {
        let pos = self.shared.read_pos.load(Ordering::Relaxed);
        let dl = self.shared.lock();
        if dl.complete || dl.error.is_some() {
            return true;
        }
        let Some(len) = dl.len else { return false };
        let want = (pos + bytes).min(len);
        dl.ranges.end_from(pos).is_some_and(|e| e >= want)
    }
    pub fn progress(&self) -> f32 {
        let dl = self.shared.lock();
        match dl.len {
            Some(len) if len > 0 => dl.ranges.covered() as f32 / len as f32,
            _ => 0.0,
        }
    }
    /// Bytes that have arrived.
    #[cfg(test)]
    pub fn downloaded(&self) -> u64 {
        self.shared.lock().ranges.covered()
    }
    /// Complete, or stopped by an error: nothing more will arrive.
    pub fn is_done(&self) -> bool {
        let dl = self.shared.lock();
        dl.complete || dl.error.is_some()
    }
    pub fn interrupt(&self) {
        self.shared.interrupt.store(true, Ordering::Release);
        self.shared.changed.notify_all();
    }
    pub fn clear_interrupt(&self) {
        self.shared.interrupt.store(false, Ordering::Release);
    }
    pub fn cancel(&self) {
        self.shared.cancelled.store(true, Ordering::Release);
        self.interrupt();
    }
}

/// The reading end, handed to the decoder.
#[derive(Debug)]
pub struct HttpSource {
    store: Arc<Store>,
    pos: u64,
    len: u64,
    shared: Arc<Shared>,
}

impl HttpSource {
    /// Starts downloading `url` (into a file in `dir`, or into memory when `dir` is `None`) and
    /// waits for the server's answer (up to `timeout`).
    pub fn open(agent: ureq::Agent, url: String, dir: Option<&Path>, timeout: Duration) -> io::Result<(HttpSource, Download)> {
        let store = match dir {
            Some(dir) => {
                std::fs::create_dir_all(dir)?;
                let path = dir.join(format!("{:016x}.part", unique()));
                let writer = OpenOptions::new().create(true).truncate(true).read(true).write(true).open(&path)?;
                let reader = File::open(&path)?;
                Store::Disk { reader, writer, path }
            }
            None => Store::Memory(RwLock::new(Vec::new())),
        };
        let store = Arc::new(store);
        let shared = Arc::new(Shared::default());
        {
            let shared = shared.clone();
            let store = store.clone();
            std::thread::Builder::new().name("tonearm-download".into()).spawn(move || {
                download(&agent, &url, &store, &shared);
                drop(store);
            })?;
        }
        let deadline = std::time::Instant::now() + timeout;
        let mut dl = shared.lock();
        let len = loop {
            if let Some(e) = &dl.error {
                return Err(io::Error::other(e.clone()));
            }
            if let Some(len) = dl.len {
                break len;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                drop(dl);
                shared.cancelled.store(true, Ordering::Release);
                return Err(io::Error::new(io::ErrorKind::TimedOut, "the server didn't answer"));
            }
            dl = shared.changed.wait_timeout(dl, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
        };
        drop(dl);
        let download = Download { shared: shared.clone() };
        Ok((HttpSource { store, pos: 0, len, shared }, download))
    }
}

impl HttpSource {
    /// A song already on disk (an offline download), as a finished download.
    pub fn local(path: &Path) -> io::Result<(HttpSource, Download)> {
        let f = File::open(path)?;
        let len = f.metadata()?.len();
        let shared = Arc::new(Shared::default());
        {
            let mut dl = shared.lock();
            dl.len = Some(len);
            dl.ranges.insert(0, len);
            dl.complete = true;
        }
        let download = Download { shared: shared.clone() };
        Ok((HttpSource { store: Arc::new(Store::Local(f)), pos: 0, len, shared }, download))
    }

    /// `url` is an offline file (`file://…`) or a stream from the server.
    pub fn open_any(agent: ureq::Agent, url: &str, dir: Option<&Path>, timeout: Duration) -> io::Result<(HttpSource, Download)> {
        match url.strip_prefix("file://") {
            Some(path) => HttpSource::local(Path::new(path)),
            None => HttpSource::open(agent, url.to_string(), dir, timeout),
        }
    }
}

impl Drop for HttpSource {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Ordering::Release);
        self.shared.changed.notify_all();
    }
}

fn unique() -> u64 {
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos() as u64;
    t ^ (u64::from(std::process::id()) << 32) ^ N.fetch_add(1, Ordering::Relaxed).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

#[cfg(unix)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::unix::fs::FileExt::read_at(f, buf, at)
}
#[cfg(windows)]
fn read_at(f: &File, buf: &mut [u8], at: u64) -> io::Result<usize> {
    std::os::windows::fs::FileExt::seek_read(f, buf, at)
}
#[cfg(unix)]
fn write_all_at(f: &File, buf: &[u8], at: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(f, buf, at)
}
#[cfg(windows)]
fn write_all_at(f: &File, mut buf: &[u8], mut at: u64) -> io::Result<()> {
    while !buf.is_empty() {
        let n = std::os::windows::fs::FileExt::seek_write(f, buf, at)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        at += n as u64;
    }
    Ok(())
}

impl Read for HttpSource {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.pos >= self.len {
            return Ok(0);
        }
        let mut dl = self.shared.lock();
        loop {
            if dl.len.is_some_and(|len| self.pos >= len) {
                return Ok(0);
            }
            if let Some(end) = dl.ranges.end_from(self.pos) {
                drop(dl);
                let n = (buf.len() as u64).min(end - self.pos) as usize;
                let n = self.store.read_at(&mut buf[..n], self.pos)?;
                self.pos += n as u64;
                self.shared.read_pos.store(self.pos, Ordering::Relaxed);
                return Ok(n);
            }
            if let Some(e) = &dl.error {
                return Err(io::Error::other(e.clone()));
            }
            if self.shared.interrupt.load(Ordering::Acquire) {
                return Err(io::Error::new(io::ErrorKind::Interrupted, "interrupted"));
            }
            if dl.want != Some(self.pos) {
                dl.want = Some(self.pos);
                self.shared.changed.notify_all();
            }
            dl = self.shared.changed.wait_timeout(dl, Duration::from_millis(100)).unwrap_or_else(|e| e.into_inner()).0;
        }
    }
}

impl Seek for HttpSource {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(p) => p as i128,
            SeekFrom::End(d) => self.len as i128 + d as i128,
            SeekFrom::Current(d) => self.pos as i128 + d as i128,
        };
        if pos < 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "seek before the start"));
        }
        self.pos = pos as u64;
        self.shared.read_pos.store(self.pos, Ordering::Relaxed);
        Ok(self.pos)
    }
}

impl MediaSource for HttpSource {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        (self.len != u64::MAX).then_some(self.len)
    }
}

/// What a response said about the file.
fn total_len(resp: &ureq::http::Response<ureq::Body>) -> Option<u64> {
    let h = resp.headers();
    if let Some(cr) = h.get("content-range").and_then(|v| v.to_str().ok())
        && let Some(total) = cr.rsplit('/').next().and_then(|t| t.trim().parse().ok()) {
            return Some(total);
        }
    if resp.status() == 200 {
        return h.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.trim().parse().ok());
    }
    None
}

fn download(agent: &ureq::Agent, url: &str, store: &Store, shared: &Shared) {
    let mut pos = 0u64;
    let mut failures = 0;
    let mut buf = vec![0u8; CHUNK];
    let fail = |msg: String| {
        let mut dl = shared.lock();
        dl.error = Some(msg);
        shared.changed.notify_all();
    };
    loop {
        if shared.cancelled.load(Ordering::Acquire) {
            return;
        }
        // Where to fetch from: where the reader waits, else onward from here, else the first gap.
        {
            let mut dl = shared.lock();
            if let Some(len) = dl.len {
                if let Some(w) = dl.want.take().filter(|w| dl.ranges.end_from(*w).is_none()) {
                    pos = w;
                }
                match dl.ranges.first_gap(pos, len) {
                    Some(gap) => pos = gap,
                    None => {
                        dl.complete = true;
                        shared.changed.notify_all();
                        return;
                    }
                }
            }
        }
        let mut req = agent.get(url);
        if pos > 0 {
            req = req.header("Range", format!("bytes={pos}-"));
        }
        let mut resp = match req.call() {
            Ok(r) => r,
            Err(e) => {
                failures += 1;
                if failures > 4 {
                    return fail(e.to_string());
                }
                std::thread::sleep(Duration::from_millis(400 * failures));
                continue;
            }
        };
        let status = resp.status().as_u16();
        let ty = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if !(200..300).contains(&status) || ty.contains("json") || ty.contains("xml") {
            return fail(if status == 404 || ty.contains("json") { "The server couldn't find this song".into() } else { format!("HTTP {status}") });
        }
        // A server that ignores ranges answers 200 with the whole file: start again from 0.
        if status == 200 {
            pos = 0;
        }
        {
            let mut dl = shared.lock();
            if dl.len.is_none() {
                let len = total_len(&resp).unwrap_or(u64::MAX);
                store.reserve(len);
                dl.len = Some(len);
                dl.content_type = ty;
                shared.changed.notify_all();
            }
        }
        let mut reader = resp.body_mut().as_reader();
        loop {
            if shared.cancelled.load(Ordering::Acquire) {
                return;
            }
            let n = match reader.read(&mut buf) {
                Ok(0) => {
                    // The end of the file, or of what a length-less answer had.
                    let mut dl = shared.lock();
                    if dl.len == Some(u64::MAX) {
                        dl.len = Some(pos);
                    }
                    break;
                }
                Ok(n) => n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    failures += 1;
                    if failures > 4 {
                        return fail(e.to_string());
                    }
                    std::thread::sleep(Duration::from_millis(400 * failures));
                    break;
                }
            };
            if let Err(e) = store.write_at(&buf[..n], pos) {
                return fail(format!("can't write the stream to disk: {e}"));
            }
            RECEIVED_BYTES.fetch_add(n as u64, Ordering::Relaxed);
            failures = 0;
            let mut dl = shared.lock();
            dl.ranges.insert(pos, pos + n as u64);
            pos += n as u64;
            shared.changed.notify_all();
            // Jump when the reader waits far from here, and stop where earlier bytes begin.
            let jump = dl.want.is_some_and(|w| dl.ranges.end_from(w).is_none() && (w < pos || w > pos + JUMP));
            let ran_into = dl.ranges.end_from(pos).is_some();
            if jump || ran_into {
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serves `body` to each connection, honouring `Range: bytes=N-`.
    fn serve(body: Vec<u8>) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut reader = BufReader::new(stream.try_clone().unwrap());
                    let mut from = 0usize;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some(r) = line.to_ascii_lowercase().strip_prefix("range: bytes=") {
                            from = r.trim().trim_end_matches('-').parse().unwrap_or(0);
                        }
                    }
                    let mut out = stream;
                    let part = &body[from.min(body.len())..];
                    let head = if from > 0 {
                        format!("HTTP/1.1 206 Partial Content\r\nContent-Type: audio/flac\r\nContent-Length: {}\r\nContent-Range: bytes {from}-{}/{}\r\n\r\n", part.len(), body.len() - 1, body.len())
                    } else {
                        format!("HTTP/1.1 200 OK\r\nContent-Type: audio/flac\r\nContent-Length: {}\r\n\r\n", body.len())
                    };
                    let _ = out.write_all(head.as_bytes());
                    let _ = out.write_all(part);
                });
            }
        });
        format!("http://{addr}/song")
    }

    #[test]
    fn streams_into_memory_and_frees_it() {
        let body: Vec<u8> = (0..3_000_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let url = serve(body.clone());
        let agent = crate::subsonic::agent(Duration::from_secs(10));
        let before = memory_bytes();
        let (mut src, dl) = HttpSource::open(agent, url, None, Duration::from_secs(10)).unwrap();
        // A seek past what arrived, then the whole file in order.
        src.seek(SeekFrom::Start(2_500_000)).unwrap();
        let mut tail = vec![0u8; 1000];
        src.read_exact(&mut tail).unwrap();
        assert_eq!(tail, body[2_500_000..2_501_000]);
        src.seek(SeekFrom::Start(0)).unwrap();
        let mut all = Vec::new();
        src.read_to_end(&mut all).unwrap();
        assert_eq!(all.len(), body.len());
        assert!(all == body);
        assert!(memory_bytes() >= before + body.len() as u64);
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !dl.is_done() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        drop(src);
        drop(dl);
        // The downloader lets go of the buffer once it sees the reader gone.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while memory_bytes() > before && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(memory_bytes(), before);
    }

    #[test]
    fn ranges_merge_and_find_gaps() {
        let mut r = Ranges::default();
        r.insert(10, 20);
        r.insert(30, 40);
        r.insert(20, 25);
        assert_eq!(r.0, vec![(10, 25), (30, 40)]);
        r.insert(0, 31);
        assert_eq!(r.0, vec![(0, 40)]);
        assert_eq!(r.end_from(5), Some(40));
        assert_eq!(r.end_from(40), None);
        assert_eq!(r.first_gap(0, 100), Some(40));
        r.insert(40, 100);
        assert_eq!(r.first_gap(0, 100), None);
        let mut r = Ranges::default();
        r.insert(50, 100);
        assert_eq!(r.first_gap(60, 100), Some(0));
    }
}
