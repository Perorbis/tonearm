//! Lyrics kept on this computer so search can find songs by their words. Navidrome's search
//! looks at titles, artists and albums only, and the API has no way to search lyrics, so when
//! the option is on, Tonearm asks the server for each song's lyrics once and keeps them here.
//!
//! One line of JSON per song in `<data>/lyrics/<tag>.jsonl`, appended as songs are read, so an
//! interrupted run carries on where it stopped. A song without lyrics is kept as its id alone,
//! so it isn't asked for again. Only the words are kept, not their timings: the Lyrics panel
//! still asks the server for those.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::subsonic::{Lyrics, Song};

/// Queries shorter than this (after folding) don't search lyrics: they'd match nearly every song.
pub const MIN_QUERY: usize = 3;

/// One song as kept on disk.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Entry {
    pub id: String,
    /// What a row needs to show and play the song; only kept for songs with lyrics.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub song: Option<Song>,
    /// The lyrics, a line per line; empty when the song has none.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub text: String,
}

impl Entry {
    pub fn new(song: &Song, lyrics: Option<&Lyrics>) -> Entry {
        let text = lyrics.map(|l| l.line.iter().map(|l| l.value.trim()).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")).unwrap_or_default();
        let kept = (!text.is_empty()).then(|| crate::history::slim(song));
        Entry { id: song.id.clone(), song: kept, text }
    }
}

/// A song whose lyrics match a search, and the line that matched best.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LyricHit {
    pub song: Song,
    pub line: String,
}

/// The lyrics in memory, while the option is on.
#[derive(Default)]
pub struct Store {
    /// Songs with lyrics, in the order they were read.
    songs: Vec<(Song, String)>,
    /// Every song read, with lyrics or without.
    checked: HashSet<String>,
}

impl Store {
    /// Reads an index file; a missing or damaged one reads as empty (damaged lines are skipped).
    pub fn read(file: &Path) -> Store {
        let mut store = Store::default();
        let Ok(f) = std::fs::File::open(file) else { return store };
        for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
            if let Ok(e) = serde_json::from_str::<Entry>(&line)
                && !e.id.is_empty()
            {
                store.insert(e);
            }
        }
        store
    }

    pub fn insert(&mut self, e: Entry) {
        if !self.checked.insert(e.id.clone()) {
            return;
        }
        if let Some(song) = e.song
            && !e.text.is_empty()
        {
            self.songs.push((song, e.text));
        }
    }

    /// Songs read, and how many of them have lyrics.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        (self.checked.len(), self.songs.len())
    }

    /// Forgets songs no longer in the library; returns whether any went.
    pub fn retain(&mut self, library: &HashSet<String>) -> bool {
        let before = self.checked.len();
        self.checked.retain(|id| library.contains(id));
        self.songs.retain(|(s, _)| library.contains(&s.id));
        before != self.checked.len()
    }

    /// Songs whose lyrics have every word of `query` (each as the start of a word), the ones
    /// with the whole phrase on one line first; at most `limit`, leaving out `skip`.
    pub fn search(&self, query: &str, limit: usize, skip: &HashSet<&str>) -> Vec<LyricHit> {
        let phrase = fold(query);
        if phrase.trim().chars().count() < MIN_QUERY {
            return Vec::new();
        }
        let words: Vec<&str> = phrase.split_whitespace().collect();
        let mut hay = String::new();
        let mut phrase_hits = Vec::new();
        let mut word_hits = Vec::new();
        for (song, text) in &self.songs {
            if skip.contains(song.id.as_str()) {
                continue;
            }
            fold_into(text, &mut hay);
            if !words.iter().all(|w| has_word(&hay, w)) {
                continue;
            }
            // The line with the whole phrase, else the one with the most of its words.
            let mut best: Option<(&str, usize)> = None;
            let mut line_hay = String::new();
            for line in text.lines() {
                fold_into(line, &mut line_hay);
                let n = if has_word(&line_hay, phrase.trim()) { usize::MAX } else { words.iter().filter(|w| has_word(&line_hay, w)).count() };
                if n > best.map_or(0, |b| b.1) {
                    best = Some((line, n));
                    if n == usize::MAX {
                        break;
                    }
                }
            }
            let Some((line, n)) = best else { continue };
            let hit = LyricHit { song: song.clone(), line: line.to_string() };
            if n == usize::MAX {
                phrase_hits.push(hit);
                if phrase_hits.len() >= limit {
                    break;
                }
            } else if word_hits.len() < limit {
                word_hits.push(hit);
            }
        }
        phrase_hits.extend(word_hits);
        phrase_hits.truncate(limit);
        phrase_hits
    }
}

/// `text` for matching: lower case, apostrophes dropped ("don't" finds "dont"), everything
/// else that isn't a letter or digit a space, with a space in front.
pub fn fold(text: &str) -> String {
    let mut out = String::new();
    fold_into(text, &mut out);
    out
}

fn fold_into(text: &str, out: &mut String) {
    out.clear();
    out.push(' ');
    let mut space = true;
    for c in text.chars() {
        if matches!(c, '\'' | '’' | '`') {
            continue;
        }
        if c.is_alphanumeric() {
            out.extend(c.to_lowercase());
            space = false;
        } else if !space {
            out.push(' ');
            space = true;
        }
    }
}

/// `hay` (folded) has `word` (folded, no leading space) at the start of a word.
fn has_word(hay: &str, word: &str) -> bool {
    let word = word.trim();
    if word.is_empty() {
        return false;
    }
    hay.match_indices(word).any(|(i, _)| hay.as_bytes().get(i.wrapping_sub(1)) == Some(&b' '))
}

/// The songs an index file has read, and whether each has lyrics, without keeping the lyrics.
pub fn scan(file: &Path) -> HashMap<String, bool> {
    #[derive(Deserialize)]
    struct Head {
        #[serde(default)]
        id: String,
        /// Only kept for songs with lyrics; the lyrics themselves are skipped unread.
        #[serde(default)]
        song: Option<serde::de::IgnoredAny>,
    }
    let mut out = HashMap::new();
    let Ok(f) = std::fs::File::open(file) else { return out };
    for line in std::io::BufReader::new(f).lines().map_while(Result::ok) {
        if let Ok(h) = serde_json::from_str::<Head>(&line)
            && !h.id.is_empty()
        {
            out.entry(h.id).or_insert(h.song.is_some());
        }
    }
    out
}

/// Writes an index file anew with only the songs in `keep`, a line at a time.
pub fn prune(file: &Path, keep: &HashSet<String>) -> std::io::Result<()> {
    #[derive(Deserialize)]
    struct Id {
        #[serde(default)]
        id: String,
    }
    let tmp = file.with_extension("jsonl.tmp");
    {
        let src = std::io::BufReader::new(std::fs::File::open(file)?);
        let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
        for line in src.lines().map_while(Result::ok) {
            if serde_json::from_str::<Id>(&line).is_ok_and(|e| keep.contains(&e.id)) {
                out.write_all(line.as_bytes())?;
                out.write_all(b"\n")?;
            }
        }
        out.flush()?;
    }
    std::fs::rename(tmp, file)
}

/// Adds entries to the end of an index file.
pub fn append(file: &Path, entries: &[Entry]) -> std::io::Result<()> {
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut buf = Vec::with_capacity(entries.len() * 512);
    for e in entries {
        if let Ok(l) = serde_json::to_vec(e) {
            buf.extend_from_slice(&l);
            buf.push(b'\n');
        }
    }
    std::fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subsonic::LyricLine;

    fn song(id: &str, title: &str) -> Song {
        Song { id: id.into(), title: title.into(), ..Default::default() }
    }

    fn lyrics(lines: &[&str]) -> Lyrics {
        Lyrics { synced: false, line: lines.iter().map(|l| LyricLine { start: None, value: l.to_string() }).collect() }
    }

    fn store() -> Store {
        let mut st = Store::default();
        st.insert(Entry::new(&song("1", "Glove Song"), Some(&lyrics(&["I wear a glove", "Under the moon", "You don't know my love"]))));
        st.insert(Entry::new(&song("2", "Moon Song"), Some(&lyrics(&["My love, under the moon light", "", "goodbye"]))));
        st.insert(Entry::new(&song("3", "Instrumental"), None));
        st
    }

    #[test]
    fn keeps_songs_with_lyrics_and_ids_of_the_rest() {
        let st = store();
        assert_eq!(st.counts(), (3, 2));
        assert!(st.checked.contains("3"));
        let e = Entry::new(&song("3", "Instrumental"), Some(&lyrics(&["", "  "])));
        assert_eq!(e, Entry { id: "3".into(), song: None, text: String::new() });
    }

    #[test]
    fn finds_whole_phrases_first_then_all_the_words() {
        let st = store();
        let hits = st.search("under the moon", 10, &HashSet::new());
        assert_eq!(hits.iter().map(|h| (h.song.id.as_str(), h.line.as_str())).collect::<Vec<_>>(), [("1", "Under the moon"), ("2", "My love, under the moon light")]);
        // Words on different lines still find the song; the line with more of them shows.
        let hits = st.search("moon goodbye", 10, &HashSet::new());
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].song.id, "2");
        // Phrase matches come before songs that only have the words.
        let hits = st.search("my love", 10, &HashSet::new());
        assert_eq!(hits.iter().map(|h| h.song.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        let hits = st.search("love moon", 10, &HashSet::new());
        assert_eq!(hits.len(), 2);
    }

    #[test]
    fn matches_word_starts_ignoring_case_and_punctuation() {
        let st = store();
        // "love" is in "glove", but not at a word's start.
        assert_eq!(st.search("LOVE", 10, &HashSet::new()).len(), 2);
        assert_eq!(st.search("ove", 10, &HashSet::new()).len(), 0);
        assert_eq!(st.search("dont know", 10, &HashSet::new()).len(), 1);
        assert_eq!(st.search("don’t", 10, &HashSet::new()).len(), 1);
        // Too short to search lyrics.
        assert!(st.search("my", 10, &HashSet::new()).is_empty());
        assert!(st.search("  ", 10, &HashSet::new()).is_empty());
    }

    #[test]
    fn leaves_out_songs_already_found_and_stops_at_the_limit() {
        let st = store();
        assert_eq!(st.search("moon", 10, &HashSet::from(["1"])).iter().map(|h| h.song.id.as_str()).collect::<Vec<_>>(), ["2"]);
        assert_eq!(st.search("moon", 1, &HashSet::new()).len(), 1);
    }

    #[test]
    fn survives_a_round_trip_through_the_file_and_forgets_removed_songs() {
        let dir = std::env::temp_dir().join(format!("tonearm-lyrics-{}", std::process::id()));
        let file = dir.join("a.jsonl");
        let _ = std::fs::remove_dir_all(&dir);
        let glove = Entry::new(&song("1", "Glove Song"), Some(&lyrics(&["I wear a glove"])));
        let moon = Entry::new(&song("2", "Moon Song"), Some(&lyrics(&["My love, under the moon light", "goodbye"])));
        append(&file, &[glove]).unwrap();
        append(&file, &[moon, Entry::new(&song("3", "Instrumental"), None)]).unwrap();
        // A damaged line is skipped.
        std::fs::OpenOptions::new().append(true).open(&file).unwrap().write_all(b"{oops\n").unwrap();
        let mut back = Store::read(&file);
        assert_eq!(back.counts(), (3, 2));
        assert_eq!(back.search("goodbye", 10, &HashSet::new()).len(), 1);

        let keep = HashSet::from(["1".to_string(), "3".to_string()]);
        assert!(back.retain(&keep));
        assert!(!back.retain(&keep));
        assert_eq!(back.counts(), (2, 1));
        prune(&file, &keep).unwrap();
        let back = Store::read(&file);
        assert_eq!(back.counts(), (2, 1));
        assert!(back.search("goodbye", 10, &HashSet::new()).is_empty());
        assert_eq!(scan(&file), HashMap::from([("1".to_string(), true), ("3".to_string(), false)]));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
