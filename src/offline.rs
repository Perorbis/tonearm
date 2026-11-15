//! Offline downloads: albums and playlists kept on disk, played from there before the network,
//! and when the server can't be reached.
//!
//! Each account has a folder (`<data>/offline/<tag>/`) with one file per song and an
//! `index.json` naming the albums and playlists kept and the songs in them. Songs download
//! one at a time on a thread of their own, into a temporary name that becomes the song's once
//! complete, so a quit never leaves half a song that looks whole.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Sender};

use serde::{Deserialize, Serialize};

use crate::subsonic::Song;

/// An album or playlist kept offline.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct List {
    pub id: String,
    pub name: String,
    /// The album's artist; empty for a playlist.
    pub artist: String,
    pub cover_art: String,
    pub songs: Vec<Song>,
}

/// A song on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Stored {
    /// The file's name in the account's folder.
    pub file: String,
    /// The decoder's format hint ("flac", "opus").
    pub ext: String,
    pub bytes: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Index {
    pub albums: Vec<List>,
    pub playlists: Vec<List>,
    pub songs: HashMap<String, Stored>,
}

/// One song to fetch.
pub struct Job {
    pub song_id: String,
    pub url: String,
    pub ext: String,
}

/// What the downloader reports back.
pub enum Done {
    Saved { song_id: String, stored: Stored },
    Failed { song_id: String, error: String },
}

pub struct Offline {
    root: PathBuf,
    dir: PathBuf,
    pub index: Index,
    /// Songs waiting or downloading, in order.
    pub queued: VecDeque<String>,
    /// Songs that failed this session, not tried again until asked.
    pub failed: HashSet<String>,
    jobs: Option<Sender<(Job, PathBuf)>>,
}

impl Offline {
    pub fn new(root: PathBuf) -> Offline {
        Offline { root, dir: PathBuf::new(), index: Index::default(), queued: VecDeque::new(), failed: HashSet::new(), jobs: None }
    }

    /// Opens the account's downloads (read once, small).
    pub fn set_account(&mut self, tag: &str) {
        let dir = self.root.join(tag);
        if dir == self.dir {
            return;
        }
        self.index = std::fs::read(dir.join("index.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // Files a quit cut short.
        if let Ok(read) = std::fs::read_dir(&dir) {
            for e in read.flatten() {
                if e.path().extension().is_some_and(|x| x == "part") {
                    let _ = std::fs::remove_file(e.path());
                }
            }
        }
        self.dir = dir;
        self.queued.clear();
        self.failed.clear();
    }

    pub fn has_album(&self, id: &str) -> bool {
        self.index.albums.iter().any(|l| l.id == id)
    }
    pub fn has_playlist(&self, id: &str) -> bool {
        self.index.playlists.iter().any(|l| l.id == id)
    }
    pub fn is_empty(&self) -> bool {
        self.index.albums.is_empty() && self.index.playlists.is_empty()
    }

    /// The song's file, when it's on disk.
    pub fn file(&self, song_id: &str) -> Option<(PathBuf, String)> {
        let s = self.index.songs.get(song_id)?;
        let p = self.dir.join(&s.file);
        p.exists().then(|| (p, s.ext.clone()))
    }

    /// Songs of `list` on disk, and in all.
    pub fn progress(&self, list: &List) -> (usize, usize) {
        (list.songs.iter().filter(|s| self.index.songs.contains_key(&s.id)).count(), list.songs.len())
    }

    pub fn bytes(&self) -> u64 {
        self.index.songs.values().map(|s| s.bytes).sum()
    }

    /// Every song some kept list holds.
    fn wanted(&self) -> HashSet<String> {
        self.index.albums.iter().chain(&self.index.playlists).flat_map(|l| l.songs.iter().map(|s| s.id.clone())).collect()
    }

    /// Adds or replaces a kept list; returns the songs still to fetch.
    pub fn keep(&mut self, list: List, playlist: bool) -> Vec<Song> {
        let lists = if playlist { &mut self.index.playlists } else { &mut self.index.albums };
        lists.retain(|l| l.id != list.id);
        let missing: Vec<Song> = list.songs.iter().filter(|s| !self.index.songs.contains_key(&s.id) && !self.queued.contains(&s.id)).cloned().collect();
        lists.push(list);
        missing
    }

    /// Stops keeping a list: its songs no other list holds leave the disk.
    pub fn forget(&mut self, id: &str, playlist: bool) {
        let lists = if playlist { &mut self.index.playlists } else { &mut self.index.albums };
        lists.retain(|l| l.id != id);
        let wanted = self.wanted();
        let gone: Vec<String> = self.index.songs.keys().filter(|k| !wanted.contains(*k)).cloned().collect();
        for k in gone {
            if let Some(s) = self.index.songs.remove(&k) {
                let _ = std::fs::remove_file(self.dir.join(s.file));
            }
        }
        self.queued.retain(|k| wanted.contains(k));
        self.save();
    }

    /// Hands songs to the downloader thread (started on first use).
    pub fn fetch(&mut self, jobs: Vec<Job>, report: impl Fn(Done) + Send + 'static) {
        if jobs.is_empty() {
            return;
        }
        let _ = std::fs::create_dir_all(&self.dir);
        if self.jobs.is_none() {
            let (tx, rx) = mpsc::channel::<(Job, PathBuf)>();
            let spawned = std::thread::Builder::new().name("tonearm-offline".into()).spawn(move || {
                let agent = crate::subsonic::agent(std::time::Duration::from_secs(60));
                while let Ok((job, dir)) = rx.recv() {
                    let song_id = job.song_id.clone();
                    report(match download(&agent, &job, &dir) {
                        Ok(stored) => Done::Saved { song_id, stored },
                        Err(error) => Done::Failed { song_id, error },
                    });
                }
            });
            if spawned.is_err() {
                return;
            }
            self.jobs = Some(tx);
        }
        for job in jobs {
            self.queued.push_back(job.song_id.clone());
            if let Some(tx) = &self.jobs {
                let _ = tx.send((job, self.dir.clone()));
            }
        }
    }

    /// The downloader finished a song.
    pub fn landed(&mut self, done: Done) {
        match done {
            Done::Saved { song_id, stored } => {
                self.queued.retain(|k| *k != song_id);
                if self.wanted().contains(&song_id) {
                    self.index.songs.insert(song_id, stored);
                } else {
                    // Its list was removed while it downloaded.
                    let _ = std::fs::remove_file(self.dir.join(stored.file));
                }
                self.save();
            }
            Done::Failed { song_id, error } => {
                eprintln!("tonearm: download of {song_id} failed: {error}");
                self.queued.retain(|k| *k != song_id);
                self.failed.insert(song_id);
            }
        }
    }

    /// Writes the index off the UI thread.
    pub fn save(&self) {
        let Ok(json) = serde_json::to_vec(&self.index) else { return };
        let dir = self.dir.clone();
        let _ = std::thread::Builder::new().name("tonearm-offline-index".into()).spawn(move || {
            let _ = std::fs::create_dir_all(&dir);
            let tmp = dir.join("index.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(tmp, dir.join("index.json"));
            }
        });
    }
}

fn download(agent: &ureq::Agent, job: &Job, dir: &Path) -> Result<Stored, String> {
    let safe: String = job.song_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let ext: String = job.ext.chars().filter(char::is_ascii_alphanumeric).collect();
    let file = format!("{safe}.{}", if ext.is_empty() { "bin" } else { &ext });
    let part = dir.join(format!("{file}.part"));
    let mut resp = agent.get(&job.url).call().map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("HTTP {}", resp.status()));
    }
    let ty = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if ty.contains("json") || ty.contains("xml") {
        return Err("the server answered with an error".into());
    }
    let mut reader = resp.body_mut().with_config().limit(u64::MAX).reader();
    let mut out = std::fs::File::create(&part).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 << 10];
    let mut bytes = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(|e| e.to_string())?;
        bytes += n as u64;
    }
    drop(out);
    std::fs::rename(&part, dir.join(&file)).map_err(|e| e.to_string())?;
    Ok(Stored { file, ext: job.ext.clone(), bytes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subsonic::{AlbumListKind, Client, Credentials};

    /// Keeps an album offline: its songs download, decode from disk, and leave with it.
    #[test]
    fn keeps_an_album_on_disk() {
        let (Ok(server), Ok(user), Ok(pass)) = (std::env::var("TONEARM_TEST_SERVER"), std::env::var("TONEARM_TEST_USER"), std::env::var("TONEARM_TEST_PASS")) else { return };
        let c = Client::new(Credentials::from_password(&server, &user, &pass));
        let id = c.album_list(AlbumListKind::ByName, 100, 0).unwrap().into_iter().find(|a| a.name == "Glass Harbor").unwrap().id;
        let album = c.album(&id).unwrap();
        let root = std::env::temp_dir().join(format!("tonearm-offline-{}", std::process::id()));
        let mut o = Offline::new(root.clone());
        o.set_account("test");
        let missing = o.keep(List { id: album.id.clone(), name: album.name.clone(), songs: album.songs.clone(), ..Default::default() }, false);
        assert_eq!(missing.len(), album.songs.len());
        let (tx, rx) = mpsc::channel();
        // One as Opus (a transcode), the rest as they are.
        let jobs = missing
            .iter()
            .enumerate()
            .map(|(i, s)| if i == 0 { Job { song_id: s.id.clone(), url: c.transcode_url(&s.id, "opus", 96), ext: "opus".into() } } else { Job { song_id: s.id.clone(), url: c.stream_url(&s.id), ext: s.suffix.clone() } })
            .collect();
        o.fetch(jobs, move |d| {
            let _ = tx.send(d);
        });
        for _ in 0..album.songs.len() {
            let d = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("downloads finish");
            o.landed(d);
        }
        assert_eq!(o.progress(&o.index.albums[0]), (album.songs.len(), album.songs.len()));
        for (i, s) in album.songs.iter().enumerate() {
            let (path, ext) = o.file(&s.id).expect("on disk");
            assert_eq!(ext, if i == 0 { "opus" } else { s.suffix.as_str() });
            let (src, dl) = crate::audio::source::HttpSource::local(&path).unwrap();
            assert!(dl.is_done());
            let mut dec = crate::audio::decode::TrackDecoder::open(Box::new(src), &ext).unwrap();
            let mut out = Vec::new();
            assert!(dec.next(&mut out).unwrap(), "{} decodes from disk", s.title);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
        // The index survives a restart.
        let mut again = Offline::new(root.clone());
        again.set_account("test");
        assert!(again.has_album(&album.id));
        assert_eq!(again.index.songs.len(), album.songs.len());
        again.forget(&album.id, false);
        assert!(again.index.songs.is_empty());
        assert!(album.songs.iter().all(|s| again.file(&s.id).is_none()));
        let _ = std::fs::remove_dir_all(root);
    }
}
