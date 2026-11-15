//! Cover art: fetched at the size it draws at, kept on disk, decoded off the UI thread, and
//! held in memory under a budget of decoded pixels. Each cover also yields its dominant colour,
//! which tints the pages and the player.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};

use rune::{Image, ImageCache, Waker};

use crate::subsonic::Client;

/// Decoded pixels kept in memory, at most, unless the settings say otherwise. Rune keeps a GPU
/// copy of what's on screen too.
pub const DEFAULT_BUDGET_MB: u32 = 40;
/// The covers kept on disk, at most; the least recently used go first.
pub const DISK_BUDGET: u64 = 500 << 20;
const WORKERS: usize = 3;
/// Colours remembered for covers no longer in memory, at most.
const MAX_TINTS: usize = 8192;

/// Covers held for a budget: about six per MB (a 320 px cover is 400 KB), never fewer than 240.
fn max_entries(budget: usize) -> usize {
    ((budget >> 20) * 6).max(240)
}

/// The size that stands for a cover's blurred backdrop: tiny, blurred on the CPU, and drawn
/// scaled up, so a page-wide wash of colour costs 4 KB and no GPU blur.
pub const BACKDROP: u32 = 0;

/// The sizes covers are fetched at, in pixels, so the server's (and our disk's) caches hit.
pub fn bucket(points: f32, scale: f32) -> u32 {
    let px = points * scale.max(1.0);
    for b in [64, 128, 192, 256, 320, 400, 512, 640, 800] {
        if px <= b as f32 * 1.1 {
            return b;
        }
    }
    1000
}

/// A cover's colour, as OKLCH lightness, chroma and hue.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tint {
    pub l: f32,
    pub c: f32,
    pub h: f32,
}

type Key = (String, u32);

struct Entry {
    image: Image,
    bytes: usize,
    used: u64,
}

struct Job {
    key: Key,
    url: String,
    disk: PathBuf,
}

struct Done {
    key: Key,
    result: Result<(u32, u32, Vec<u8>, Tint), String>,
}

pub struct Art {
    cache: RefCell<Option<ImageCache>>,
    entries: RefCell<HashMap<Key, Entry>>,
    /// Each cover's colour by id, kept past eviction (and found without a scan).
    tints: RefCell<HashMap<String, Tint>>,
    /// Decoded bytes in `entries`.
    total: Cell<usize>,
    budget: Cell<usize>,
    inflight: RefCell<HashSet<Key>>,
    failed: RefCell<HashSet<Key>>,
    tick: Cell<u64>,
    jobs: Sender<(Job, Client)>,
    done: Arc<Mutex<Vec<Done>>>,
    waker: Arc<Mutex<Option<Waker>>>,
    dir: PathBuf,
    /// The account's prefix on cover files: servers number their covers alike.
    tag: RefCell<String>,
    sync: bool,
}

impl Art {
    pub fn new(dir: PathBuf) -> Art {
        let (tx, rx) = mpsc::channel::<(Job, Client)>();
        let rx = Arc::new(Mutex::new(rx));
        let done = Arc::new(Mutex::new(Vec::new()));
        let waker: Arc<Mutex<Option<Waker>>> = Arc::new(Mutex::new(None));
        for i in 0..WORKERS {
            let (rx, done, waker) = (rx.clone(), done.clone(), waker.clone());
            let _ = std::thread::Builder::new().name(format!("tonearm-art-{i}")).spawn(move || worker(&rx, &done, &waker));
        }
        let prune = dir.clone();
        let _ = std::thread::Builder::new().name("tonearm-art-prune".into()).spawn(move || prune_disk(&prune, DISK_BUDGET));
        Art {
            cache: RefCell::new(None),
            entries: RefCell::new(HashMap::new()),
            tints: RefCell::new(HashMap::new()),
            total: Cell::new(0),
            budget: Cell::new((DEFAULT_BUDGET_MB as usize) << 20),
            inflight: RefCell::new(HashSet::new()),
            failed: RefCell::new(HashSet::new()),
            tick: Cell::new(0),
            jobs: tx,
            done,
            waker,
            dir,
            tag: RefCell::new(String::new()),
            sync: std::env::var_os("TONEARM_SYNC").is_some(),
        }
    }

    /// The memory budget for decoded covers, in MB; a smaller one evicts at once.
    pub fn set_budget_mb(&self, mb: u32) {
        self.budget.set((mb.max(8) as usize) << 20);
        self.evict();
    }

    pub fn budget_bytes(&self) -> usize {
        self.budget.get()
    }

    pub fn entry_count(&self) -> usize {
        self.entries.borrow().len()
    }

    pub fn set_waker(&self, waker: Waker) {
        *self.cache.borrow_mut() = Some(ImageCache::new(waker.clone()));
        *self.waker.lock().unwrap_or_else(|e| e.into_inner()) = Some(waker);
    }

    /// The cover `id` at `size` px, asking for it when it isn't here yet. Safe to call from a
    /// view: the request goes to a worker and the answer lands in [`Art::land`].
    pub fn get(&self, client: Option<&Client>, id: &str, size: u32) -> Option<Image> {
        if id.is_empty() {
            return None;
        }
        let key = (id.to_string(), size);
        let t = self.tick.get() + 1;
        self.tick.set(t);
        if let Some(e) = self.entries.borrow_mut().get_mut(&key) {
            e.used = t;
            return Some(e.image.clone());
        }
        self.request(client, key.clone());
        // A synchronous load (headless snapshots) has landed it already.
        if let Some(e) = self.entries.borrow().get(&key) {
            return Some(e.image.clone());
        }
        if size == BACKDROP {
            return None;
        }
        // Another size already here stands in while this one loads: the nearest larger, else the largest.
        let entries = self.entries.borrow();
        let sizes = entries.iter().filter(|((i, s), _)| i == id && *s != BACKDROP);
        let larger = sizes.clone().filter(|((_, s), _)| *s >= size).min_by_key(|((_, s), _)| *s);
        larger.or_else(|| sizes.max_by_key(|((_, s), _)| *s)).map(|(_, e)| e.image.clone())
    }

    pub fn tint(&self, id: &str) -> Option<Tint> {
        self.tints.borrow().get(id).copied()
    }

    fn request(&self, client: Option<&Client>, key: Key) {
        let Some(client) = client else { return };
        if self.cache.borrow().is_none() || self.inflight.borrow().contains(&key) || self.failed.borrow().contains(&key) {
            return;
        }
        let safe: String = key.0.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let disk = self.dir.join(format!("{}{safe}@{}.img", self.tag.borrow(), key.1));
        let url = client.cover_url(&key.0, if key.1 == BACKDROP { 64 } else { key.1 });
        let job = Job { key, url, disk };
        if self.sync {
            // Headless snapshots: load in place, so the picture is in this very frame.
            let result = load(&job, client);
            self.done.lock().unwrap_or_else(|e| e.into_inner()).push(Done { key: job.key, result });
            self.land();
            return;
        }
        self.inflight.borrow_mut().insert(job.key.clone());
        let _ = self.jobs.send((job, client.clone()));
    }

    /// Takes what the workers finished; true when a cover arrived.
    pub fn land(&self) -> bool {
        let done = std::mem::take(&mut *self.done.lock().unwrap_or_else(|e| e.into_inner()));
        if done.is_empty() {
            return false;
        }
        let cache = self.cache.borrow();
        let Some(cache) = cache.as_ref() else { return false };
        let mut any = false;
        for d in done {
            self.inflight.borrow_mut().remove(&d.key);
            match d.result {
                Ok((w, h, rgba, tint)) => {
                    let bytes = rgba.len();
                    let image = cache.rgba(w, h, rgba);
                    if self.sync {
                        let _ = image.wait();
                    }
                    let t = self.tick.get();
                    {
                        let mut tints = self.tints.borrow_mut();
                        if tints.len() >= MAX_TINTS && !tints.contains_key(&d.key.0) {
                            tints.clear();
                        }
                        tints.insert(d.key.0.clone(), tint);
                    }
                    if let Some(old) = self.entries.borrow_mut().insert(d.key, Entry { image, bytes, used: t }) {
                        self.total.set(self.total.get() - old.bytes);
                    }
                    self.total.set(self.total.get() + bytes);
                    any = true;
                }
                Err(_) => {
                    self.failed.borrow_mut().insert(d.key);
                }
            }
        }
        self.evict();
        any
    }

    fn evict(&self) {
        let mut entries = self.entries.borrow_mut();
        let budget = self.budget.get();
        let max = max_entries(budget);
        let mut total = self.total.get();
        if (total <= budget && entries.len() <= max) || entries.len() <= 1 {
            return;
        }
        // Least recently used first, in one sort rather than a scan per eviction.
        let mut order: Vec<(u64, Key)> = entries.iter().map(|(k, e)| (e.used, k.clone())).collect();
        order.sort_unstable_by_key(|(used, _)| *used);
        for (_, key) in order {
            if (total <= budget && entries.len() <= max) || entries.len() <= 1 {
                break;
            }
            if let Some(e) = entries.remove(&key) {
                total -= e.bytes;
            }
        }
        self.total.set(total);
    }

    /// The account whose covers these are; a switch drops the ones in memory.
    pub fn set_account(&self, tag: &str) {
        let t = format!("{tag}-");
        if *self.tag.borrow() != t {
            *self.tag.borrow_mut() = t;
            self.clear();
        }
    }

    /// Forgets failures, so covers retry (after reconnecting, say).
    pub fn retry_failed(&self) {
        self.failed.borrow_mut().clear();
    }

    pub fn clear(&self) {
        self.entries.borrow_mut().clear();
        self.tints.borrow_mut().clear();
        self.total.set(0);
        self.inflight.borrow_mut().clear();
        self.failed.borrow_mut().clear();
    }

    pub fn memory_bytes(&self) -> usize {
        self.total.get()
    }

    /// The folder covers are cached in on disk.
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    /// The cover's file on disk, once fetched, for the system's Now Playing.
    pub fn disk_path(&self, id: &str, size: u32) -> Option<PathBuf> {
        let safe: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
        let p = self.dir.join(format!("{}{safe}@{size}.img", self.tag.borrow()));
        p.exists().then_some(p)
    }
}

fn worker(rx: &Mutex<Receiver<(Job, Client)>>, done: &Mutex<Vec<Done>>, waker: &Mutex<Option<Waker>>) {
    loop {
        let next = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
        let Ok((job, client)) = next else { return };
        let result = load(&job, &client);
        done.lock().unwrap_or_else(|e| e.into_inner()).push(Done { key: job.key, result });
        if let Some(w) = waker.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            w();
        }
    }
}

/// Trims the disk cache to `max` bytes, the covers used longest ago first (a cover read from
/// disk is touched, so its time is when it was last shown).
fn prune_disk(dir: &std::path::Path, max: u64) {
    let Ok(read) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = read
        .flatten()
        .filter_map(|e| {
            let m = e.metadata().ok()?;
            m.is_file().then(|| (m.modified().unwrap_or(std::time::UNIX_EPOCH), m.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max {
        return;
    }
    files.sort();
    for (_, len, path) in files {
        if total <= max * 9 / 10 {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

fn load(job: &Job, client: &Client) -> Result<(u32, u32, Vec<u8>, Tint), String> {
    let bytes = match std::fs::read(&job.disk) {
        Ok(b) => {
            // Recently used, for the disk cache's trimming.
            if let Ok(f) = std::fs::File::options().append(true).open(&job.disk) {
                let _ = f.set_modified(std::time::SystemTime::now());
            }
            b
        }
        Err(_) => {
            let b = client.fetch_bytes(&job.url, 16 << 20).map_err(|e| e.to_string())?;
            if let Some(dir) = job.disk.parent() {
                let _ = std::fs::create_dir_all(dir);
                let tmp = job.disk.with_extension("tmp");
                if std::fs::write(&tmp, &b).is_ok() {
                    let _ = std::fs::rename(&tmp, &job.disk);
                }
            }
            b
        }
    };
    let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let size = job.key.1;
    if size == BACKDROP {
        let small = img.resize_exact(32, 32, image::imageops::FilterType::Triangle).to_rgba8();
        let soft = image::imageops::blur(&small, 3.5);
        let tint = dominant(&small);
        return Ok((32, 32, soft.into_raw(), tint));
    }
    let img = if img.width() > size + size / 8 || img.height() > size + size / 8 {
        img.resize(size, size, image::imageops::FilterType::Triangle)
    } else {
        img
    };
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let tint = dominant(&rgba);
    Ok((w, h, rgba.into_raw(), tint))
}

/// The cover's most characteristic colour: an average weighted toward vivid, mid-light pixels.
fn dominant(img: &image::RgbaImage) -> Tint {
    let (w, h) = img.dimensions();
    let step = ((w.max(h) / 32).max(1)) as usize;
    let (mut sl, mut sa, mut sb, mut sw) = (0f32, 0f32, 0f32, 0f32);
    let (mut gl, mut gn) = (0f32, 0f32);
    for y in (0..h).step_by(step) {
        for x in (0..w).step_by(step) {
            let p = img.get_pixel(x, y).0;
            let lin = |v: u8| rune::color::srgb_decode(v as f32 / 255.0);
            let c = rune::Color { r: lin(p[0]), g: lin(p[1]), b: lin(p[2]), a: 1.0 };
            let [l, a, b, _] = c.to_oklab();
            let chroma = (a * a + b * b).sqrt();
            gl += l;
            gn += 1.0;
            let weight = chroma * chroma * (1.0 - (l - 0.6).abs()).max(0.05);
            sl += l * weight;
            sa += a * weight;
            sb += b * weight;
            sw += weight;
        }
    }
    if sw < 1e-6 {
        return Tint { l: if gn > 0.0 { gl / gn } else { 0.5 }, c: 0.0, h: 0.0 };
    }
    let (l, a, b) = (sl / sw, sa / sw, sb / sw);
    Tint { l, c: (a * a + b * b).sqrt(), h: b.atan2(a).to_degrees().rem_euclid(360.0) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn buckets_round_up() {
        assert_eq!(bucket(32.0, 2.0), 64);
        assert_eq!(bucket(168.0, 2.0), 320);
        assert_eq!(bucket(168.0, 1.0), 192);
    }

    #[test]
    fn finds_the_vivid_colour() {
        let mut img = image::RgbaImage::from_pixel(64, 64, image::Rgba([20, 20, 20, 255]));
        for x in 0..20 {
            for y in 0..64 {
                img.put_pixel(x, y, image::Rgba([230, 60, 40, 255]));
            }
        }
        let t = dominant(&img);
        assert!(t.c > 0.1, "{t:?}");
        assert!(t.h < 50.0 || t.h > 340.0, "red-orange: {t:?}");
    }
}
