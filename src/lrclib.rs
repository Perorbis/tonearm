//! Lyrics from LRCLIB (lrclib.net), a free, open lyrics library, for songs the server has none
//! for. Only the song's title, artist, album and length are sent, and only when that's turned
//! on in Settings.

use std::time::Duration;

use serde::Deserialize;

use crate::subsonic::{LyricLine, Lyrics, Song, agent, encode};

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Found {
    instrumental: bool,
    plain_lyrics: Option<String>,
    synced_lyrics: Option<String>,
}

/// The song's lyrics on LRCLIB, synced when it has them so.
pub fn lookup(song: &Song) -> Option<Lyrics> {
    if song.title.is_empty() || song.artist_line().is_empty() {
        return None;
    }
    let mut url = format!("https://lrclib.net/api/get?track_name={}&artist_name={}", encode(&song.title), encode(song.artist_line()));
    if !song.album.is_empty() {
        url.push_str(&format!("&album_name={}", encode(&song.album)));
    }
    if song.duration > 0 {
        url.push_str(&format!("&duration={}", song.duration));
    }
    let mut resp = agent(Duration::from_secs(10)).get(&url).call().ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let body = resp.body_mut().with_config().limit(1 << 20).read_to_string().ok()?;
    let found: Found = serde_json::from_str(&body).ok()?;
    if found.instrumental {
        return None;
    }
    if let Some(l) = found.synced_lyrics.as_deref().map(parse_lrc).filter(|l| !l.line.is_empty()) {
        return Some(l);
    }
    let plain = found.plain_lyrics.filter(|p| !p.trim().is_empty())?;
    Some(Lyrics { synced: false, line: plain.lines().map(|l| LyricLine { start: None, value: l.to_string() }).collect() })
}

/// LRC text ("[01:02.34] words") as synced lines; lines without a time are left out.
pub fn parse_lrc(text: &str) -> Lyrics {
    let mut line = Vec::new();
    for raw in text.lines() {
        let mut rest = raw.trim();
        let mut starts = Vec::new();
        // A line may carry several times ("[00:12.00][01:30.00] chorus").
        while let Some(end) = rest.strip_prefix('[').and_then(|r| r.find(']')) {
            let stamp = &rest[1..=end];
            rest = &rest[end + 2..];
            if let Some(ms) = stamp_ms(stamp) {
                starts.push(ms);
            }
        }
        for ms in starts {
            line.push(LyricLine { start: Some(ms), value: rest.trim().to_string() });
        }
    }
    line.sort_by_key(|l| l.start);
    Lyrics { synced: true, line }
}

/// "01:02.34" as milliseconds.
fn stamp_ms(s: &str) -> Option<u64> {
    let (m, sec) = s.split_once(':')?;
    let m: u64 = m.trim().parse().ok()?;
    let sec: f64 = sec.trim().parse().ok()?;
    Some(m * 60_000 + (sec * 1000.0).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_lrc() {
        let l = parse_lrc("[ar:Someone]\n[00:12.50] First\n[00:05.00][01:00.00]Chorus\nno time\n[00:20.00]");
        let got: Vec<(Option<u64>, &str)> = l.line.iter().map(|x| (x.start, x.value.as_str())).collect();
        assert_eq!(got, [(Some(5000), "Chorus"), (Some(12500), "First"), (Some(20000), ""), (Some(60000), "Chorus")]);
        assert!(l.synced);
    }
}
