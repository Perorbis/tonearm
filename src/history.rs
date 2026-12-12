//! A listening history on this computer: every song played past the point where it counts
//! (half of it, or four minutes), when, per account.
//!
//! One line of JSON per play in `<data>/history/<tag>.jsonl`, appended as songs count, so a
//! crash loses nothing and recording never rewrites the file. The history is read only when its
//! page opens and let go when it closes; at most [`KEEP`] plays are kept.

use std::io::{BufRead, Write};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::i18n::{tr, trf};
use crate::subsonic::Song;

/// Plays kept; older ones go when the file is next read.
pub const KEEP: usize = 5000;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Entry {
    /// Seconds since the Unix epoch.
    pub at: u64,
    pub song: Song,
}

pub struct History {
    root: PathBuf,
    file: PathBuf,
    /// Oldest first, while the page shows.
    pub entries: Option<Vec<Entry>>,
}

impl History {
    pub fn new(root: PathBuf) -> History {
        History { root, file: PathBuf::new(), entries: None }
    }

    pub fn set_account(&mut self, tag: &str) {
        self.file = self.root.join(format!("{tag}.jsonl"));
        self.entries = None;
    }

    pub fn file(&self) -> PathBuf {
        self.file.clone()
    }

    /// Notes a play: on disk at once, and in the list if it's open.
    pub fn record(&mut self, song: &Song, at: u64) {
        let entry = Entry { at, song: slim(song) };
        let Ok(mut line) = serde_json::to_vec(&entry) else { return };
        line.push(b'\n');
        // One short line, appended in order (a thread per play could reorder them).
        if let Some(dir) = self.file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.file) {
            let _ = f.write_all(&line);
        }
        if let Some(list) = &mut self.entries {
            list.push(entry);
        }
    }

    pub fn clear(&mut self) {
        self.entries = Some(Vec::new());
        let file = self.file.clone();
        let _ = std::thread::Builder::new().name("tonearm-history".into()).spawn(move || drop(std::fs::remove_file(file)));
    }

    /// Forgets one play (by its time and song).
    pub fn remove(&mut self, at: u64, song_id: &str) {
        let Some(list) = &mut self.entries else { return };
        list.retain(|e| !(e.at == at && e.song.id == song_id));
        rewrite(&self.file, list);
    }
}

/// Reads a history file, newest last, dropping the oldest past [`KEEP`] (and saving that).
pub fn read(file: &std::path::Path) -> Vec<Entry> {
    let Ok(f) = std::fs::File::open(file) else { return Vec::new() };
    let mut out: Vec<Entry> = std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str(&l).ok()).collect();
    if out.len() > KEEP + KEEP / 5 {
        out.drain(..out.len() - KEEP);
        rewrite(file, &out);
    }
    out
}

fn rewrite(file: &std::path::Path, list: &[Entry]) {
    let mut buf = Vec::with_capacity(list.len() * 400);
    for e in list {
        if let Ok(l) = serde_json::to_vec(e) {
            buf.extend_from_slice(&l);
            buf.push(b'\n');
        }
    }
    let tmp = file.with_extension("jsonl.tmp");
    if std::fs::write(&tmp, buf).is_ok() {
        let _ = std::fs::rename(tmp, file);
    }
}

/// What a row needs to show and play the song again; the rest comes back from the server.
pub(crate) fn slim(s: &Song) -> Song {
    Song {
        id: s.id.clone(),
        title: s.title.clone(),
        album: s.album.clone(),
        album_id: s.album_id.clone(),
        artist: s.artist.clone(),
        artist_id: s.artist_id.clone(),
        display_artist: s.display_artist.clone(),
        track: s.track,
        disc_number: s.disc_number,
        year: s.year,
        genre: s.genre.clone(),
        cover_art: s.cover_art.clone(),
        suffix: s.suffix.clone(),
        content_type: s.content_type.clone(),
        duration: s.duration,
        bit_rate: s.bit_rate,
        sampling_rate: s.sampling_rate,
        bit_depth: s.bit_depth,
        channel_count: s.channel_count,
        replay_gain: s.replay_gain.clone(),
        ..Default::default()
    }
}

/// The day a time falls on, in local time, as days since the epoch (for grouping) and a
/// label ("Today", "Yesterday", "Monday", "3 March 2025").
pub fn day_of(at: u64, now: u64, offset: i64) -> (i64, String) {
    let day = (at as i64 + offset).div_euclid(86_400);
    let today = (now as i64 + offset).div_euclid(86_400);
    let label = match today - day {
        0 => tr("Today").to_string(),
        1 => tr("Yesterday").to_string(),
        2..=6 => {
            let weekdays = [tr("Thursday"), tr("Friday"), tr("Saturday"), tr("Sunday"), tr("Monday"), tr("Tuesday"), tr("Wednesday")];
            weekdays[day.rem_euclid(7) as usize].to_string()
        }
        _ => date_label(day),
    };
    (day, label)
}

/// A day (days since the epoch) as "3 March 2025".
pub fn date_label(day: i64) -> String {
    let (y, m, d) = civil(day);
    let months = [
        tr("January"), tr("February"), tr("March"), tr("April"), tr("May"), tr("June"),
        tr("July"), tr("August"), tr("September"), tr("October"), tr("November"), tr("December"),
    ];
    let month = months[(m - 1) as usize];
    trf("{d} {month} {y}", &[("d", &d), ("month", &month), ("y", &y)])
}

/// The date an ISO 8601 time starts with ("2024-05-03T18:20:11Z") as "3 May 2024", as written:
/// the day isn't moved to local time.
pub fn iso_date_label(iso: &str) -> Option<String> {
    let mut parts = iso.get(..10)?.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || y < 1 {
        return None;
    }
    let months = [
        tr("January"), tr("February"), tr("March"), tr("April"), tr("May"), tr("June"),
        tr("July"), tr("August"), tr("September"), tr("October"), tr("November"), tr("December"),
    ];
    Some(trf("{d} {month} {y}", &[("d", &d), ("month", &months[(m - 1) as usize]), ("y", &y)]))
}

/// "November 2026", for a day count since 1970-01-01.
pub fn month_label(day: i64) -> String {
    let (y, m, _) = civil(day);
    let months = [
        tr("January"), tr("February"), tr("March"), tr("April"), tr("May"), tr("June"),
        tr("July"), tr("August"), tr("September"), tr("October"), tr("November"), tr("December"),
    ];
    trf("{month} {y}", &[("month", &months[(m - 1) as usize]), ("y", &y)])
}

/// The year of a day count since 1970-01-01.
pub fn year_of(day: i64) -> i64 {
    civil(day).0
}

/// The time of day, "21:07", in local time.
pub fn clock_of(at: u64, offset: i64) -> String {
    let secs = (at as i64 + offset).rem_euclid(86_400);
    format!("{}:{:02}", secs / 3600, (secs / 60) % 60)
}

/// Year, month, day of a day count since 1970-01-01 (Howard Hinnant's algorithm).
fn civil(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Seconds east of UTC here, now.
pub fn local_offset() -> i64 {
    #[cfg(unix)]
    {
        // SAFETY: `localtime_r` writes only into `tm`.
        unsafe {
            let now = libc_time();
            let mut tm: Tm = std::mem::zeroed();
            if localtime_r(&now, &mut tm).is_null() {
                return 0;
            }
            tm.tm_gmtoff
        }
    }
    #[cfg(windows)]
    {
        windows_offset()
    }
    #[cfg(not(any(unix, windows)))]
    {
        0
    }
}

#[cfg(unix)]
#[repr(C)]
struct Tm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: i64,
    tm_zone: *const std::ffi::c_char,
}

#[cfg(unix)]
unsafe extern "C" {
    fn localtime_r(t: *const i64, tm: *mut Tm) -> *mut Tm;
}

#[cfg(unix)]
fn libc_time() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

#[cfg(windows)]
fn windows_offset() -> i64 {
    use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    /// What `GetTimeZoneInformation` returns while daylight saving time is on.
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    let mut tz = TIME_ZONE_INFORMATION::default();
    // SAFETY: fills `tz`.
    let id = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.Bias + if id == TIME_ZONE_ID_DAYLIGHT { tz.DaylightBias } else { tz.StandardBias };
    -(bias as i64) * 60
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_days() {
        let now = 1_763_380_800; // 2025-11-17 12:00 UTC, a Monday
        assert_eq!(day_of(now, now, 0).1, "Today");
        assert_eq!(day_of(now - 86_400, now, 0).1, "Yesterday");
        assert_eq!(day_of(now - 2 * 86_400, now, 0).1, "Saturday");
        assert_eq!(day_of(now - 30 * 86_400, now, 0).1, "18 October 2025");
        assert_eq!(clock_of(now, 3600), "13:00");
    }

    #[test]
    fn records_and_reads_back() {
        let dir = std::env::temp_dir().join(format!("tonearm-history-{}", std::process::id()));
        let mut h = History::new(dir.clone());
        h.set_account("t");
        h.entries = Some(Vec::new());
        let song = Song { id: "s1".into(), title: "One".into(), ..Default::default() };
        h.record(&song, 10);
        h.record(&song, 20);
        let back = read(&h.file());
        assert_eq!(back.len(), 2);
        assert_eq!(back[1].at, 20);
        h.remove(10, "s1");
        assert_eq!(read(&h.file()).len(), 1);
        let _ = std::fs::remove_dir_all(dir);
    }
}
