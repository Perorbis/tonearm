//! Everything heard on this computer, for the Statistics page: one line per song that played,
//! with how long it was heard, whether it counted as a play and the playlist it came from.
//!
//! Unlike the History (the plays to show again, at most [`crate::history::KEEP`]), this log keeps
//! every listen in a few short fields, so the numbers cover all the time Tonearm has been used
//! here. One line of JSON per listen in `<data>/listens/<tag>.jsonl`, appended as songs end, read
//! only while the Statistics page counts. A new log starts with the plays the History holds.
//! With Tonearm Sync on, the log also goes to the sync server (`crate::stats_sync`).

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::subsonic::Song;

/// A song heard, in short field names (the log grows with every song).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Listen {
    /// When it started, seconds since the Unix epoch.
    #[serde(rename = "t")]
    pub at: u64,
    /// Seconds heard (paused time doesn't count).
    #[serde(rename = "s")]
    pub secs: u32,
    /// Played past the point where it counts (half of it, or four minutes).
    #[serde(rename = "c", default, skip_serializing_if = "is_false")]
    pub counted: bool,
    #[serde(rename = "i")]
    pub id: String,
    #[serde(rename = "n", default)]
    pub title: String,
    #[serde(rename = "a", default)]
    pub artist: String,
    #[serde(rename = "ai", default, skip_serializing_if = "String::is_empty")]
    pub artist_id: String,
    #[serde(rename = "l", default)]
    pub album: String,
    #[serde(rename = "li", default, skip_serializing_if = "String::is_empty")]
    pub album_id: String,
    #[serde(rename = "cv", default, skip_serializing_if = "String::is_empty")]
    pub cover_art: String,
    #[serde(rename = "g", default, skip_serializing_if = "String::is_empty")]
    pub genre: String,
    /// The song's length, seconds.
    #[serde(rename = "d", default)]
    pub duration: u32,
    /// The playlist it played from: its id, its name, and when it was started (one start of a
    /// playlist is one play of it).
    #[serde(rename = "p", default, skip_serializing_if = "Option::is_none")]
    pub playlist: Option<(String, String, u64)>,
    /// Taken from the History when the log began (no skips or partial listens known).
    #[serde(rename = "h", default, skip_serializing_if = "is_false")]
    pub from_history: bool,
    /// The queue entry it plays (while it's being heard, not saved).
    #[serde(skip)]
    pub item: u64,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Listen {
    pub fn new(song: &Song, at: u64) -> Listen {
        Listen {
            at,
            id: song.id.clone(),
            title: song.title.clone(),
            artist: song.artist_line().to_string(),
            artist_id: song.artist_id.clone(),
            album: song.album.clone(),
            album_id: song.album_id.clone(),
            cover_art: song.cover_art.clone(),
            genre: song.genre.clone(),
            duration: song.duration,
            ..Default::default()
        }
    }

    /// Left early: under 30 seconds of a song longer than that, and not a play.
    pub fn skipped(&self) -> bool {
        !self.counted && !self.from_history && self.secs < 30 && self.duration > 30
    }
}

pub struct Log {
    root: PathBuf,
    file: PathBuf,
    /// The account's History, to start a new log from.
    history: PathBuf,
}

impl Log {
    pub fn new(root: PathBuf) -> Log {
        Log { root, file: PathBuf::new(), history: PathBuf::new() }
    }

    /// The account in use, and its History file (`history_file`).
    pub fn set_account(&mut self, tag: &str, history_file: PathBuf) {
        self.file = self.root.join(format!("{tag}.jsonl"));
        self.history = history_file;
    }

    pub fn file(&self) -> PathBuf {
        self.file.clone()
    }

    pub fn history_file(&self) -> PathBuf {
        self.history.clone()
    }

    /// Adds a listen to the end of the log.
    pub fn record(&self, listen: &Listen) {
        if self.file.as_os_str().is_empty() {
            return;
        }
        seed(&self.file, &self.history);
        let Ok(mut line) = serde_json::to_vec(listen) else { return };
        line.push(b'\n');
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(&line);
        }
    }

    /// Forgets every listen. The empty log stays, so it doesn't start from the History again,
    /// and it starts a new generation, so Tonearm Sync replaces its copy instead of adding to it.
    pub fn clear(&self) {
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&self.file, b"");
        let _ = std::fs::write(generation_file(&self.file), crate::stats_sync::random_id());
    }

    /// Starts a new generation without clearing (Tonearm Sync then replaces its copy).
    pub fn new_generation(&self) {
        let _ = std::fs::write(generation_file(&self.file), crate::stats_sync::random_id());
    }

    /// The log's generation: a name that changes each time it's cleared (`<tag>.gen`).
    pub fn generation(&self) -> String {
        generation(&self.file)
    }
}

fn generation_file(file: &Path) -> PathBuf {
    file.with_extension("gen")
}

/// `file`'s generation, named the first time it's asked for.
pub fn generation(file: &Path) -> String {
    let gen_file = generation_file(file);
    if let Ok(g) = std::fs::read_to_string(&gen_file)
        && crate::stats_sync::valid_id(g.trim())
    {
        return g.trim().to_string();
    }
    let g = crate::stats_sync::random_id();
    if let Some(dir) = gen_file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&gen_file, &g);
    g
}

/// Starts a log that doesn't exist yet with the plays in the History.
fn seed(file: &Path, history: &Path) {
    if file.exists() {
        return;
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let mut buf = Vec::new();
    for e in crate::history::read(history) {
        let mut l = Listen::new(&e.song, e.at);
        // The History notes a play when it counts, about halfway in: the whole song, roughly.
        l.secs = e.song.duration;
        l.at = e.at.saturating_sub(u64::from(e.song.duration / 2));
        l.counted = true;
        l.from_history = true;
        if let Ok(line) = serde_json::to_vec(&l) {
            buf.extend_from_slice(&line);
            buf.push(b'\n');
        }
    }
    let tmp = file.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, buf).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}

/// Every listen in the log, oldest first (starting the log from the History when there's none).
pub fn read(file: &Path, history: &Path) -> Vec<Listen> {
    seed(file, history);
    let Ok(f) = std::fs::File::open(file) else { return Vec::new() };
    let mut out: Vec<Listen> = std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect();
    out.sort_by_key(|l| l.at);
    out
}

/// Every listen here and, with `others`, those Tonearm Sync brought from your other computers,
/// oldest first.
pub fn read_all(file: &Path, history: &Path, others: bool) -> Vec<Listen> {
    let mut out = read(file, history);
    if others {
        out.extend(crate::stats_sync::read_others(file));
        out.sort_by_key(|l| l.at);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_from_the_history_then_appends() {
        let dir = std::env::temp_dir().join(format!("tonearm-listens-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = crate::history::History::new(dir.join("history"));
        h.set_account("t");
        let song = Song { id: "s1".into(), title: "One".into(), duration: 200, ..Default::default() };
        h.record(&song, 1000);
        let mut log = Log::new(dir.join("listens"));
        log.set_account("t", h.file());
        let mut l = Listen::new(&song, 2000);
        l.secs = 12;
        log.record(&l);
        let back = read(&log.file(), &log.history_file());
        assert_eq!(back.len(), 2);
        assert!(back[0].from_history && back[0].counted && back[0].at == 900 && back[0].secs == 200);
        assert!(back[1].skipped());
        let before = log.generation();
        assert_eq!(before, log.generation(), "a generation stays until the log is cleared");
        log.clear();
        assert!(read(&log.file(), &log.history_file()).is_empty(), "a cleared log doesn't start again from the History");
        assert_ne!(before, log.generation(), "clearing starts a new generation");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn lines_stay_short() {
        let song = Song { id: "abc".into(), title: "T".into(), artist: "A".into(), album: "L".into(), duration: 100, ..Default::default() };
        let line = serde_json::to_string(&Listen::new(&song, 5)).unwrap();
        assert_eq!(line, r#"{"t":5,"s":0,"i":"abc","n":"T","a":"A","l":"L","d":100}"#);
    }
}
