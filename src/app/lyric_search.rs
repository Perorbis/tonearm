//! Searching lyrics (an option, off by default): a worker reads every song's lyrics from the
//! server once into [`crate::lyric_index`], and search looks through them beside the server's
//! own results. Each launch only asks for songs added since.
//!
//! The lyrics are either kept in memory (searches are instant) or, with "Keep lyrics in
//! memory" off, left on disk: the first search reads them in and leaving search lets them go.

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use super::{App, Bus, Route};
use crate::lyric_index::{self, Entry, LyricHit, Store};
use crate::subsonic::{Client, Error, Song};

/// Songs asked for per page while listing the library.
const PAGE: u32 = 500;
/// Songs read between writes to disk and progress reports.
const BATCH: usize = 50;
/// Failures in a row, before any song has been read, that mean the server can't share lyrics.
const GIVE_UP: usize = 3;

/// Where the index is.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum IndexState {
    /// The option is off, or there's no server to ask.
    #[default]
    Idle,
    /// Listing the library.
    Starting,
    Reading { done: usize, total: usize },
    Ready { songs: usize, with_lyrics: usize },
    Failed(String),
}

/// One account's index: its file, and its lyrics while they're in memory.
pub struct Shared {
    file: PathBuf,
    store: RwLock<Store>,
    /// `store` holds the file's lyrics; otherwise it's empty and they're on disk only.
    loaded: AtomicBool,
}

impl Shared {
    fn new(file: PathBuf) -> Arc<Shared> {
        Arc::new(Shared { file, store: RwLock::default(), loaded: AtomicBool::new(false) })
    }

    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Store> {
        self.store.write().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads the file in, unless that's done. Slow for a big library: call it off the UI thread.
    pub fn load(&self) {
        if self.loaded.load(Ordering::Acquire) {
            return;
        }
        let mut store = self.write();
        if !self.loaded.load(Ordering::Acquire) {
            *store = Store::read(&self.file);
            self.loaded.store(true, Ordering::Release);
        }
    }

    /// Lets the lyrics go; the next search reads them in again.
    fn unload(&self) {
        let mut store = self.write();
        *store = Store::default();
        self.loaded.store(false, Ordering::Release);
    }

    /// Songs whose lyrics match `query`, reading the lyrics in first if they're on disk only.
    pub fn search(&self, query: &str, limit: usize, skip: &HashSet<&str>) -> Vec<LyricHit> {
        if query.trim().chars().count() < lyric_index::MIN_QUERY {
            return Vec::new();
        }
        self.load();
        self.store.read().unwrap_or_else(|e| e.into_inner()).search(query, limit, skip)
    }
}

pub struct LyricSearch {
    root: PathBuf,
    pub shared: Arc<Shared>,
    /// Tells the running worker to stop.
    stop: Arc<AtomicBool>,
    /// Bumped per run, so a stopped run's last reports change nothing.
    run: u64,
    pub state: IndexState,
    /// The index file's size.
    pub bytes: u64,
}

impl LyricSearch {
    pub fn new(root: PathBuf) -> LyricSearch {
        LyricSearch {
            shared: Shared::new(PathBuf::new()),
            root,
            stop: Arc::new(AtomicBool::new(false)),
            run: 0,
            state: IndexState::Idle,
            bytes: 0,
        }
    }

    pub fn set_account(&mut self, tag: &str) {
        let file = self.root.join(format!("{tag}.jsonl"));
        if file != self.shared.file {
            self.halt();
            // The old account's lyrics go with their `Shared`, once searches let go of it.
            self.shared = Shared::new(file);
        }
    }

    /// Stops the worker, if one runs.
    pub fn halt(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.run += 1;
        self.state = IndexState::Idle;
    }

    /// Stops, forgets the lyrics and deletes every account's index.
    fn erase(&mut self) {
        self.halt();
        self.bytes = 0;
        self.shared = Shared::new(self.shared.file.clone());
        let root = self.root.clone();
        let _ = std::thread::Builder::new().name("tonearm-lyrics-erase".into()).spawn(move || drop(std::fs::remove_dir_all(root)));
    }

    /// Reads the lyrics into memory, on a worker.
    fn load_soon(&self) {
        if self.shared.loaded.load(Ordering::Acquire) {
            return;
        }
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("tonearm-lyrics-load".into()).spawn(move || shared.load());
    }

    /// Lets the lyrics go, on a worker (a search may be reading them, and freeing a big index
    /// takes a moment).
    fn unload_soon(&self) {
        if !self.shared.loaded.load(Ordering::Acquire) {
            return;
        }
        let shared = self.shared.clone();
        let _ = std::thread::Builder::new().name("tonearm-lyrics-unload".into()).spawn(move || shared.unload());
    }

    /// The index, for a search, while the option is on.
    pub fn searchable(&self, on: bool) -> Option<Arc<Shared>> {
        on.then(|| self.shared.clone())
    }
}

impl App {
    pub fn set_lyric_search(&mut self, on: bool) {
        self.settings.lyric_search = on;
        self.save_settings();
        if on {
            self.start_lyric_index();
        } else {
            self.lyric_search.erase();
            if let Some(found) = &mut self.found {
                found.lyric_hits.clear();
            }
        }
    }

    pub fn set_lyrics_in_memory(&mut self, on: bool) {
        self.settings.lyrics_in_memory = on;
        self.save_settings();
        if on {
            self.lyric_search.load_soon();
        } else if self.route != Route::Search {
            self.lyric_search.unload_soon();
        }
    }

    /// After every move between pages: with the lyrics kept on disk, leaving search lets them go.
    pub fn lyrics_follow_route(&mut self) {
        if self.settings.lyric_search && !self.settings.lyrics_in_memory && self.route != Route::Search {
            self.lyric_search.unload_soon();
        }
    }

    /// Brings the index up to date with the library, on a worker: after connecting, and when
    /// the option is turned on.
    pub fn start_lyric_index(&mut self) {
        if !self.settings.lyric_search || self.offline_mode {
            return;
        }
        let Some(client) = self.client.clone() else { return };
        let ls = &mut self.lyric_search;
        ls.halt();
        let stop = Arc::new(AtomicBool::new(false));
        ls.stop = stop.clone();
        ls.state = IndexState::Starting;
        let job = Worker { client, shared: ls.shared.clone(), stop, bus: self.bus.clone(), run: ls.run };
        let preload = self.settings.lyrics_in_memory;
        if self.sync {
            // Headless runs: done before the first frame, its reports landing at the next poll.
            job.run(preload);
            return;
        }
        let _ = std::thread::Builder::new().name("tonearm-lyrics".into()).spawn(move || job.run(preload));
    }

    fn on_lyric_report(&mut self, run: u64, state: IndexState, bytes: u64) {
        if run != self.lyric_search.run {
            return;
        }
        self.lyric_search.state = state;
        self.lyric_search.bytes = bytes;
        // Only Settings shows how far it got.
        self.quiet = self.route != Route::Settings;
    }
}

struct Worker {
    client: Client,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    bus: Bus,
    run: u64,
}

impl Worker {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn report(&self, state: IndexState) {
        let (run, bytes) = (self.run, std::fs::metadata(&self.shared.file).map_or(0, |m| m.len()));
        self.bus.send(Box::new(move |s: &mut App| s.on_lyric_report(run, state, bytes)));
    }

    fn run(self, preload: bool) {
        if preload {
            self.shared.load();
        }
        match self.index() {
            Ok(()) => {}
            Err(_) if self.stopped() => {}
            Err(e) => self.report(IndexState::Failed(e)),
        }
    }

    /// Works from the file (which songs are read, and which have lyrics) so the lyrics needn't
    /// be in memory; while they are, new ones join them.
    fn index(&self) -> Result<(), String> {
        let songs = self.library()?;
        let library: HashSet<String> = songs.iter().map(|s| s.id.clone()).collect();
        let mut read = lyric_index::scan(&self.shared.file);
        if read.keys().any(|id| !library.contains(id)) {
            let mut store = self.shared.write();
            lyric_index::prune(&self.shared.file, &library).map_err(|e| e.to_string())?;
            store.retain(&library);
            read.retain(|id, _| library.contains(id));
        }
        let todo: Vec<&Song> = songs.iter().filter(|s| !read.contains_key(&s.id)).collect();
        let total = songs.len();
        let mut done = total - todo.len();
        let mut with_lyrics = read.values().filter(|l| **l).count();
        let (mut answered, mut failed) = (0usize, 0usize);
        for chunk in todo.chunks(BATCH) {
            self.report(IndexState::Reading { done, total });
            let mut batch = Vec::with_capacity(chunk.len());
            for song in chunk {
                if self.stopped() {
                    return Err(String::new());
                }
                match self.client.lyrics(&song.id) {
                    Ok(l) => {
                        answered += 1;
                        batch.push(Entry::new(song, l.as_ref()));
                    }
                    Err(e @ Error::Network(_)) => return Err(e.to_string()),
                    // A server that has no lyrics API fails every song: stop instead of asking
                    // for all of them.
                    Err(e) if answered == 0 && failed + 1 >= GIVE_UP => return Err(e.to_string()),
                    // Otherwise one song's failure (a file gone since the scan) skips it, to be
                    // asked for again next time.
                    Err(_) => failed += 1,
                }
            }
            with_lyrics += batch.iter().filter(|e| e.song.is_some()).count();
            done += chunk.len();
            // Under the lock, so a search reading the file in sees each batch exactly once.
            let mut store = self.shared.write();
            lyric_index::append(&self.shared.file, &batch).map_err(|e| e.to_string())?;
            if self.shared.loaded.load(Ordering::Acquire) {
                for e in batch {
                    store.insert(e);
                }
            }
        }
        self.report(IndexState::Ready { songs: total, with_lyrics });
        Ok(())
    }

    /// Every song in the library, a page at a time.
    fn library(&self) -> Result<Vec<Song>, String> {
        let mut songs = Vec::new();
        loop {
            if self.stopped() {
                return Err(String::new());
            }
            let page = self.client.songs_page(songs.len() as u32, PAGE).map_err(|e| e.to_string())?;
            let n = page.len();
            songs.extend(page);
            if n < PAGE as usize {
                return Ok(songs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subsonic::{LyricLine, Lyrics};

    fn entry(id: &str, words: Option<&str>) -> Entry {
        let song = Song { id: id.into(), title: format!("Song {id}"), ..Default::default() };
        let lyrics = words.map(|w| Lyrics { synced: false, line: vec![LyricLine { start: None, value: w.into() }] });
        Entry::new(&song, lyrics.as_ref())
    }

    #[test]
    fn reads_lyrics_in_for_a_search_and_lets_them_go() {
        let dir = std::env::temp_dir().join(format!("tonearm-lyric-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let file = dir.join("a.jsonl");
        lyric_index::append(&file, &[entry("1", Some("dancing in the moonlight")), entry("2", None)]).unwrap();

        let shared = Shared::new(file.clone());
        assert!(!shared.loaded.load(Ordering::Acquire), "on disk only at first");
        assert!(shared.search("mo", 10, &HashSet::new()).is_empty());
        assert!(!shared.loaded.load(Ordering::Acquire), "a query too short to search reads nothing");
        assert_eq!(shared.search("moonlight", 10, &HashSet::new()).len(), 1);
        assert!(shared.loaded.load(Ordering::Acquire));

        shared.unload();
        assert!(!shared.loaded.load(Ordering::Acquire));
        assert_eq!(shared.store.read().unwrap().counts(), (0, 0));
        // Songs read while it was on disk only are found by the next search.
        lyric_index::append(&file, &[entry("3", Some("moonlight again"))]).unwrap();
        assert_eq!(shared.search("moonlight", 10, &HashSet::new()).len(), 2);

        // The file alone says what's read, without the lyrics.
        let read = lyric_index::scan(&file);
        assert_eq!(read.len(), 3);
        assert_eq!(read.values().filter(|l| **l).count(), 2);
        lyric_index::prune(&file, &HashSet::from(["1".to_string()])).unwrap();
        assert_eq!(lyric_index::scan(&file).into_keys().collect::<Vec<_>>(), ["1"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
