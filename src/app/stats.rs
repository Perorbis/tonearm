//! Statistics: the library in numbers (counted on a worker from the server's album lists), what
//! this session played, and where memory and disk go.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use super::{App, Load};
use crate::i18n::trf;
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

    #[test]
    fn sums_and_ranks() {
        let albums = [album("a", "x", 1994, 5, 10, 600), album("b", "y", 1999, 20, 8, 500), album("c", "x", 2003, 0, 12, 700), album("d", "x", 0, 7, 3, 100)];
        let st = summarize(&albums, 2, &[]);
        assert_eq!((st.albums, st.songs, st.seconds, st.plays, st.played_albums), (4, 33, 1900, 32, 3));
        assert_eq!(st.top_albums.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["b", "d", "a"]);
        assert_eq!(st.top_artists[0].name, "y");
        assert_eq!(st.top_artists[1], ArtistPlays { id: "x".into(), name: "x".into(), plays: 12, albums: 3 });
        assert_eq!(st.decades, vec![(1990, 2), (2000, 1)]);
    }
}
