//! Statistics: what was heard on this computer, or with Tonearm Sync on all of them (counted on a
//! worker from the listening logs), the
//! library in numbers (from the server's album lists), what this session played, and where memory
//! and disk go.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{App, Load};
use crate::i18n::{tr, trf};
use crate::subsonic::{Album, AlbumListKind, Client};

/// Albums asked for per page while counting.
const PAGE: u32 = 500;
/// At most this many pages (250,000 albums): a library past that is counted in part.
const MAX_PAGES: u32 = 500;

/// What this run of the app played.
#[derive(Clone, Copy, Debug, Default)]
pub struct Session {
    /// Songs that started.
    pub plays: u32,
    /// Seconds heard.
    pub listened: f64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistPlays {
    pub id: String,
    pub name: String,
    pub plays: u64,
    pub albums: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LibraryStats {
    pub albums: usize,
    pub artists: usize,
    pub songs: u64,
    /// Seconds of music.
    pub seconds: u64,
    pub genres: usize,
    /// Plays the server counted, over all albums.
    pub plays: u64,
    /// Albums played at least once.
    pub played_albums: usize,
    pub top_albums: Vec<Album>,
    pub top_artists: Vec<ArtistPlays>,
    /// The oldest album's year and the newest's.
    pub years: Option<(u32, u32)>,
    /// Albums per decade (1990 for the 1990s), oldest first; undated ones aren't counted.
    pub decades: Vec<(u32, usize)>,
    /// Genres by song count, largest first.
    pub top_genres: Vec<(String, u32)>,
    /// Favorite songs, albums and artists.
    pub favorites: (usize, usize, usize),
    /// The library was larger than counted.
    pub partial: bool,
    /// Cover art cached on disk, in bytes.
    pub cover_disk: u64,
}

/// A song, album or artist ranked by what was heard of it here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Ranked {
    /// What it opens: the song's album, the album, the artist (empty when unknown).
    pub id: String,
    pub name: String,
    /// The artist (songs and albums), or empty.
    pub sub: String,
    pub cover_art: String,
    pub plays: u32,
    /// Seconds heard.
    pub secs: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlaylistPlays {
    pub id: String,
    pub name: String,
    /// Times it was started.
    pub plays: u32,
    /// Songs from it that played past halfway.
    pub songs: u32,
    pub secs: u64,
}

/// A break shorter than this keeps a listening session going.
const SESSION_GAP: u64 = 15 * 60;
/// Days in the daily chart.
pub const RECENT_DAYS: usize = 30;

/// What was heard on this computer, from its listening log.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceStats {
    /// The first listen, seconds since the epoch (0 for none).
    pub since: u64,
    /// Songs played past halfway.
    pub plays: u64,
    /// Songs started.
    pub listens: u64,
    /// Songs left within 30 seconds.
    pub skips: u64,
    /// Seconds heard, in all.
    pub secs: u64,
    pub week_secs: u64,
    /// The seven days before this week's, to compare.
    pub last_week_secs: u64,
    pub month_secs: u64,
    /// Days with music.
    pub active_days: u32,
    /// Days in a row with music, up to today (or yesterday, when today has none yet).
    pub streak: u32,
    pub best_streak: u32,
    /// The day with the most music: its day number (since the epoch, local) and seconds.
    pub busiest_day: Option<(i64, u64)>,
    /// The longest stretch of listening without a 15-minute break, in seconds heard.
    pub longest_session: u64,
    pub songs_heard: usize,
    pub albums_heard: usize,
    pub artists_heard: usize,
    /// Songs first heard in the last 30 days.
    pub new_songs: usize,
    /// Seconds heard by the hour they started in (local time).
    pub hours: [u64; 24],
    /// Seconds heard by weekday, Monday first.
    pub weekdays: [u64; 7],
    /// Seconds heard on each of the last [`RECENT_DAYS`] days, today last.
    pub days: Vec<u64>,
    pub top_songs: Vec<Ranked>,
    pub top_albums: Vec<Ranked>,
    pub top_artists: Vec<Ranked>,
    /// Genres by time heard, most first.
    pub top_genres: Vec<(String, u64)>,
    /// Playlists by how often they were started, most first.
    pub playlists: Vec<PlaylistPlays>,
    /// Some of it came from the History, from before the log began.
    pub from_history: bool,
}

/// Monday 0 … Sunday 6, for a day number since 1970-01-01 (a Thursday).
pub fn weekday(day: i64) -> usize {
    (day + 3).rem_euclid(7) as usize
}

fn rank(map: std::collections::HashMap<String, Ranked>, n: usize) -> Vec<Ranked> {
    let mut v: Vec<Ranked> = map.into_values().filter(|r| r.plays > 0).collect();
    v.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)).then_with(|| a.name.cmp(&b.name)));
    v.truncate(n);
    v
}

/// The numbers from a listening log (oldest first), at `now`, `offset` seconds east of UTC.
pub fn summarize_device(listens: &[crate::listens::Listen], now: u64, offset: i64) -> DeviceStats {
    use std::collections::{BTreeMap, HashMap, HashSet};
    let mut st = DeviceStats { days: vec![0; RECENT_DAYS], ..Default::default() };
    let day_of = |at: u64| (at as i64 + offset).div_euclid(86_400);
    let today = day_of(now);
    let mut per_day: BTreeMap<i64, u64> = BTreeMap::new();
    let mut songs: HashMap<String, Ranked> = HashMap::new();
    let mut albums: HashMap<String, Ranked> = HashMap::new();
    let mut artists: HashMap<String, Ranked> = HashMap::new();
    let mut genres: HashMap<String, u64> = HashMap::new();
    let mut playlists: HashMap<String, PlaylistPlays> = HashMap::new();
    let mut runs: HashSet<(String, u64)> = HashSet::new();
    let mut first_heard: HashMap<&str, u64> = HashMap::new();
    let (mut session, mut session_end) = (0u64, 0u64);
    for l in listens {
        if l.secs == 0 {
            continue;
        }
        let secs = u64::from(l.secs);
        if st.since == 0 {
            st.since = l.at;
        }
        st.from_history |= l.from_history;
        st.listens += 1;
        st.secs += secs;
        if l.counted {
            st.plays += 1;
        }
        if l.skipped() {
            st.skips += 1;
        }
        let day = day_of(l.at);
        *per_day.entry(day).or_default() += secs;
        let ago = today - day;
        if (0..RECENT_DAYS as i64).contains(&ago) {
            st.days[RECENT_DAYS - 1 - ago as usize] += secs;
        }
        if (0..7).contains(&ago) {
            st.week_secs += secs;
        } else if (7..14).contains(&ago) {
            st.last_week_secs += secs;
        }
        if (0..30).contains(&ago) {
            st.month_secs += secs;
        }
        st.hours[((l.at as i64 + offset).rem_euclid(86_400) / 3600) as usize] += secs;
        st.weekdays[weekday(day)] += secs;

        if l.at > session_end + SESSION_GAP {
            session = 0;
        }
        session += secs;
        session_end = session_end.max(l.at + secs);
        st.longest_session = st.longest_session.max(session);

        first_heard.entry(l.id.as_str()).or_insert(l.at);
        let plays = u32::from(l.counted);
        let add = |map: &mut HashMap<String, Ranked>, key: &str, id: &str, name: &str, sub: &str| {
            let e = map.entry(key.to_string()).or_insert_with(|| Ranked { id: id.into(), name: name.into(), sub: sub.into(), cover_art: l.cover_art.clone(), ..Default::default() });
            e.plays += plays;
            e.secs += secs;
        };
        add(&mut songs, &l.id, &l.album_id, &l.title, &l.artist);
        if !l.album.is_empty() || !l.album_id.is_empty() {
            let key = if l.album_id.is_empty() { &l.album } else { &l.album_id };
            add(&mut albums, key, &l.album_id, &l.album, &l.artist);
        }
        if !l.artist.is_empty() {
            let key = if l.artist_id.is_empty() { &l.artist } else { &l.artist_id };
            add(&mut artists, key, &l.artist_id, &l.artist, "");
        }
        if !l.genre.is_empty() {
            *genres.entry(l.genre.clone()).or_default() += secs;
        }
        if let Some((id, name, started)) = &l.playlist {
            let e = playlists.entry(id.clone()).or_insert_with(|| PlaylistPlays { id: id.clone(), ..Default::default() });
            e.name = name.clone();
            e.songs += plays;
            e.secs += secs;
            if runs.insert((id.clone(), *started)) {
                e.plays += 1;
            }
        }
    }
    st.songs_heard = songs.len();
    st.albums_heard = albums.len();
    st.artists_heard = artists.len();
    let month_ago = now.saturating_sub(30 * 86_400);
    st.new_songs = first_heard.values().filter(|at| **at >= month_ago).count();

    st.active_days = per_day.len() as u32;
    st.busiest_day = per_day.iter().max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0))).map(|(d, s)| (*d, *s));
    let mut run = 0u32;
    let mut prev: Option<i64> = None;
    for d in per_day.keys() {
        run = if prev == Some(d - 1) { run + 1 } else { 1 };
        st.best_streak = st.best_streak.max(run);
        prev = Some(*d);
    }
    // The current streak: the run ending today, or yesterday when today has no music yet.
    let mut d = if per_day.contains_key(&today) { today } else { today - 1 };
    while per_day.contains_key(&d) {
        st.streak += 1;
        d -= 1;
    }

    st.top_songs = rank(songs, 10);
    st.top_albums = rank(albums, 10);
    st.top_artists = rank(artists, 10);
    let mut g: Vec<(String, u64)> = genres.into_iter().collect();
    g.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    g.truncate(8);
    st.top_genres = g;
    let mut p: Vec<PlaylistPlays> = playlists.into_values().collect();
    p.sort_by(|a, b| b.plays.cmp(&a.plays).then(b.secs.cmp(&a.secs)).then_with(|| a.name.cmp(&b.name)));
    p.truncate(10);
    st.playlists = p;
    st
}

/// Counts the library: every album page, the artists, genres and favourites.
pub fn compute(c: &Client, covers: &Path) -> crate::subsonic::Result<LibraryStats> {
    let mut albums: Vec<Album> = Vec::new();
    let mut partial = true;
    for page in 0..MAX_PAGES {
        let got = c.album_list(AlbumListKind::ByName, PAGE, page * PAGE)?;
        let n = got.len();
        albums.extend(got);
        if n < PAGE as usize {
            partial = false;
            break;
        }
    }
    let artists = c.artists().map(|a| a.len()).unwrap_or(0);
    let genres = c.genres().unwrap_or_default();
    let starred = c.starred().unwrap_or_default();
    let mut st = summarize(&albums, artists, &genres);
    st.favorites = (starred.songs.len(), starred.albums.len(), starred.artists.len());
    st.partial = partial;
    st.cover_disk = dir_size(covers);
    Ok(st)
}

/// The numbers from the albums alone (and the artist count and genres, fetched apart).
pub fn summarize(albums: &[Album], artists: usize, genres: &[crate::subsonic::Genre]) -> LibraryStats {
    let mut by_artist: HashMap<String, ArtistPlays> = HashMap::new();
    let mut decades: HashMap<u32, usize> = HashMap::new();
    let mut st = LibraryStats { albums: albums.len(), artists, genres: genres.len(), ..Default::default() };
    for a in albums {
        st.songs += u64::from(a.song_count);
        st.seconds += u64::from(a.duration);
        st.plays += a.play_count;
        if a.play_count > 0 {
            st.played_albums += 1;
        }
        if a.year > 0 {
            *decades.entry(a.year / 10 * 10).or_default() += 1;
            st.years = Some(st.years.map_or((a.year, a.year), |(lo, hi)| (lo.min(a.year), hi.max(a.year))));
        }
        let key = if a.artist_id.is_empty() { a.artist.clone() } else { a.artist_id.clone() };
        let e = by_artist.entry(key).or_insert_with(|| ArtistPlays { id: a.artist_id.clone(), name: a.artist.clone(), plays: 0, albums: 0 });
        e.plays += a.play_count;
        e.albums += 1;
    }
    let mut top: Vec<&Album> = albums.iter().filter(|a| a.play_count > 0).collect();
    top.sort_by(|a, b| b.play_count.cmp(&a.play_count).then_with(|| a.name.cmp(&b.name)));
    st.top_albums = top.into_iter().take(10).cloned().collect();
    let mut artists: Vec<ArtistPlays> = by_artist.into_values().filter(|a| a.plays > 0).collect();
    artists.sort_by(|a, b| b.plays.cmp(&a.plays).then_with(|| a.name.cmp(&b.name)));
    artists.truncate(10);
    st.top_artists = artists;
    let mut decades: Vec<(u32, usize)> = decades.into_iter().collect();
    decades.sort_unstable();
    st.decades = decades;
    let mut g: Vec<(String, u32)> = genres.iter().map(|g| (g.value.clone(), g.song_count)).filter(|(_, n)| *n > 0).collect();
    g.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    g.truncate(8);
    st.top_genres = g;
    st
}

/// Bytes in the files directly in `dir` (the cover cache is flat).
fn dir_size(dir: &Path) -> u64 {
    std::fs::read_dir(dir).map(|it| it.flatten().filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()).unwrap_or(0)
}

impl App {
    /// Counts what was heard on this computer, on a thread of its own (it needs no server).
    pub fn load_device_stats(&mut self) {
        if !matches!(self.device_stats, Load::Ready(_)) {
            self.device_stats = Load::Loading;
        }
        let (file, history) = (self.listens.file(), self.listens.history_file());
        let everywhere = self.stats_everywhere();
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let offset = crate::history::local_offset();
        let count = move || summarize_device(&crate::listens::read_all(&file, &history, everywhere), now, offset);
        if self.sync {
            self.device_stats = Load::Ready(count());
            return;
        }
        let bus = self.bus.clone();
        let _ = std::thread::Builder::new().name("tonearm-device-stats".into()).spawn(move || {
            let st = count();
            bus.send(Box::new(move |s: &mut App| s.device_stats = Load::Ready(st)));
        });
    }

    /// Forgets everything heard on this computer, for the Statistics page.
    pub fn clear_device_stats(&mut self) {
        self.listening = None;
        self.listens.clear();
        self.device_stats = Load::Ready(DeviceStats { days: vec![0; RECENT_DAYS], ..Default::default() });
        // Tonearm Sync replaces this computer's copy with the empty log.
        self.stats_sync_soon(1.0);
        if self.stats_everywhere() {
            self.load_device_stats();
        }
        self.toast(tr("Statistics on this computer cleared"));
    }

    /// The song playing now, from `position`, starts being heard (after [`App::finish_listen`]
    /// for the last one). The same entry going on from where it was (a seek that starts it again,
    /// moving to a speaker) stays one listen.
    pub(super) fn start_listen(&mut self, position: f64) {
        let item = self.queue.current_item().map(|i| i.id);
        if position > 1.0 && item.is_some() && self.listening.as_ref().map(|l| l.item) == item {
            return;
        }
        self.finish_listen();
        if !self.settings.history {
            return;
        }
        let Some(item) = self.queue.current_item() else { return };
        let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut l = crate::listens::Listen::new(&item.song, at);
        l.playlist = self.queue.playlist_of(item.id).map(|p| (p.id.clone(), p.name.clone(), p.at));
        l.item = item.id;
        self.listening = Some(l);
    }

    /// The song heard so far goes in the log (unless the History was paused meanwhile).
    pub fn finish_listen(&mut self) {
        if let Some(l) = self.listening.take()
            && l.secs > 0
            && self.settings.history
        {
            self.listens.record(&l);
            self.stats_sync_soon(super::stats_sync::AFTER_LISTEN);
        }
    }

    /// Counts the library on a worker; `refresh` counts again.
    pub fn load_stats(&mut self, refresh: bool) {
        if !refresh && matches!(self.stats, Load::Ready(_) | Load::Loading) {
            return;
        }
        if !matches!(self.stats, Load::Ready(_)) {
            self.stats = Load::Loading;
        }
        self.stats_busy = true;
        let covers: PathBuf = self.art.dir().to_path_buf();
        self.fetch(move |c| compute(c, &covers), |s, r| {
            s.stats_busy = false;
            match r {
                Ok(st) => s.stats = Load::Ready(st),
                Err(e) if matches!(s.stats, Load::Ready(_)) => s.toast(trf("Couldn't count the library: {e}", &[("e", &e)])),
                Err(e) => s.stats = Load::Failed(e),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: &str, artist: &str, year: u32, plays: u64, songs: u32, secs: u32) -> Album {
        Album { id: id.into(), name: id.into(), artist: artist.into(), artist_id: artist.into(), year, play_count: plays, song_count: songs, duration: secs, ..Default::default() }
    }

    fn listen(id: &str, at: u64, secs: u32, counted: bool) -> crate::listens::Listen {
        crate::listens::Listen { at, secs, counted, id: id.into(), title: id.into(), artist: "x".into(), album: "al".into(), album_id: "al".into(), duration: 200, ..Default::default() }
    }

    #[test]
    fn counts_what_was_heard_here() {
        let day = 86_400;
        let now = 20_000 * day + 12 * 3600; // noon, UTC
        let mut pl = listen("a", now - 3 * day, 200, true);
        pl.playlist = Some(("p1".into(), "Road Trip".into(), now - 3 * day));
        let mut pl2 = listen("b", now - 3 * day + 200, 150, true);
        pl2.playlist = pl.playlist.clone();
        let mut pl3 = listen("a", now - day, 180, true);
        pl3.playlist = Some(("p1".into(), "Road Trip".into(), now - day));
        let log = vec![
            listen("a", now - 10 * day, 200, true),
            pl,
            pl2,
            listen("c", now - 3 * day + 2000, 10, false), // a skip, 30 min later: a new session
            pl3,
            listen("b", now - 60, 60, false),
        ];
        let d = summarize_device(&log, now, 0);
        assert_eq!((d.listens, d.plays, d.skips, d.secs), (6, 4, 1, 800));
        assert_eq!((d.active_days, d.streak, d.best_streak), (4, 2, 2));
        assert_eq!(d.longest_session, 350);
        assert_eq!(d.busiest_day, Some((20_000 - 3, 360)));
        assert_eq!((d.week_secs, d.last_week_secs), (600, 200));
        assert_eq!(d.days[RECENT_DAYS - 1], 60);
        assert_eq!(d.days[RECENT_DAYS - 4], 360);
        assert_eq!(d.top_songs[0].name, "a");
        assert_eq!(d.top_songs[0].plays, 3);
        assert_eq!(d.playlists, vec![PlaylistPlays { id: "p1".into(), name: "Road Trip".into(), plays: 2, songs: 3, secs: 530 }]);
        assert_eq!((d.songs_heard, d.albums_heard, d.artists_heard), (3, 1, 1));
        assert_eq!((d.hours[12], d.hours[11]), (740, 60));
        assert_eq!(weekday(0), 3, "1970-01-01 was a Thursday");
    }

    #[test]
    fn streaks_run_to_yesterday() {
        let day = 86_400;
        let now = 100 * day + 3600;
        let log: Vec<_> = [4, 3, 2, 1].iter().map(|ago| listen("a", now - ago * day, 100, true)).collect();
        let d = summarize_device(&log, now, 0);
        assert_eq!((d.streak, d.best_streak), (4, 4));
    }

    #[test]
    fn sums_and_ranks() {
        let albums = [album("a", "x", 1994, 5, 10, 600), album("b", "y", 1999, 20, 8, 500), album("c", "x", 2003, 0, 12, 700), album("d", "x", 0, 7, 3, 100)];
        let st = summarize(&albums, 2, &[]);
        assert_eq!((st.albums, st.songs, st.seconds, st.plays, st.played_albums), (4, 33, 1900, 32, 3));
        assert_eq!(st.top_albums.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["b", "d", "a"]);
        assert_eq!(st.top_artists[0].name, "y");
        assert_eq!(st.top_artists[1], ArtistPlays { id: "x".into(), name: "x".into(), plays: 12, albums: 3 });
        assert_eq!(st.decades, vec![(1990, 2), (2000, 1)]);
        assert_eq!(st.years, Some((1994, 2003)));
    }
}
