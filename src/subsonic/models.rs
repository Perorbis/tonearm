//! What the Subsonic API (as Navidrome serves it, with the OpenSubsonic extensions) returns.
//! Every field defaults, so a server that leaves one out still parses.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ReplayGain {
    pub track_gain: Option<f32>,
    pub album_gain: Option<f32>,
    pub track_peak: Option<f32>,
    pub album_peak: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Song {
    pub id: String,
    pub title: String,
    pub album: String,
    pub album_id: String,
    pub artist: String,
    pub artist_id: String,
    pub display_artist: String,
    pub track: u32,
    pub disc_number: u32,
    pub year: u32,
    pub genre: String,
    pub cover_art: String,
    pub size: u64,
    pub content_type: String,
    pub suffix: String,
    /// Seconds.
    pub duration: u32,
    /// kbit/s.
    pub bit_rate: u32,
    pub sampling_rate: u32,
    pub bit_depth: u32,
    pub channel_count: u32,
    pub starred: Option<String>,
    pub user_rating: u8,
    pub play_count: u64,
    /// When the song joined the library (ISO 8601).
    pub created: String,
    pub replay_gain: ReplayGain,
}

impl Song {
    pub fn artist_line(&self) -> &str {
        if self.display_artist.is_empty() { &self.artist } else { &self.display_artist }
    }
    pub fn is_starred(&self) -> bool {
        self.starred.is_some()
    }
    /// "FLAC", "MP3", …
    pub fn codec(&self) -> String {
        match self.suffix.to_ascii_lowercase().as_str() {
            "m4a" | "mp4" | "alac" => {
                if self.bit_depth > 0 { "ALAC".into() } else { "AAC".into() }
            }
            "" => self.content_type.rsplit('/').next().unwrap_or("").to_ascii_uppercase(),
            s => s.to_ascii_uppercase(),
        }
    }
    /// Lossless codecs carry a bit depth; lossy ones a bit rate.
    pub fn is_lossless(&self) -> bool {
        matches!(self.suffix.to_ascii_lowercase().as_str(), "flac" | "wav" | "aif" | "aiff" | "alac" | "ape" | "wv" | "dsf" | "dff")
            || (self.bit_depth > 0 && self.suffix.eq_ignore_ascii_case("m4a"))
    }
    /// "24-bit · 96 kHz" or "320 kbps".
    pub fn quality_line(&self) -> String {
        let khz = |r: u32| {
            if r.is_multiple_of(1000) { format!("{} kHz", r / 1000) } else { format!("{:.1} kHz", r as f32 / 1000.0) }
        };
        if self.is_lossless() && self.bit_depth > 0 && self.sampling_rate > 0 {
            format!("{}-bit · {}", self.bit_depth, khz(self.sampling_rate))
        } else if self.bit_rate > 0 {
            if self.sampling_rate > 0 { format!("{} kbps · {}", self.bit_rate, khz(self.sampling_rate)) } else { format!("{} kbps", self.bit_rate) }
        } else if self.sampling_rate > 0 {
            khz(self.sampling_rate)
        } else {
            String::new()
        }
    }
    pub fn is_hi_res(&self) -> bool {
        self.is_lossless() && (self.bit_depth > 16 || self.sampling_rate > 48_000)
    }
}

/// A song with what only its own page says: lists leave these out to stay small.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SongDetails {
    #[serde(flatten)]
    pub song: Song,
    /// Where the file is in the library, as the server reports it.
    pub path: String,
    /// When it was last played (ISO 8601).
    pub played: String,
    pub bpm: u32,
    pub comment: String,
    pub display_album_artist: String,
    pub display_composer: String,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub artist: String,
    pub artist_id: String,
    pub cover_art: String,
    pub song_count: u32,
    pub duration: u32,
    pub year: u32,
    pub genre: String,
    pub starred: Option<String>,
    pub created: String,
    pub play_count: u64,
    pub user_rating: u8,
    /// The MusicBrainz release (OpenSubsonic), when tagged.
    pub music_brainz_id: String,
    #[serde(rename = "song")]
    pub songs: Vec<Song>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub album_count: u32,
    pub cover_art: String,
    pub artist_image_url: String,
    pub starred: Option<String>,
    pub user_rating: u8,
    /// The MusicBrainz artist (OpenSubsonic), when tagged.
    pub music_brainz_id: String,
    #[serde(rename = "album")]
    pub albums: Vec<Album>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ArtistInfo {
    pub biography: String,
    pub large_image_url: String,
    #[serde(rename = "similarArtist")]
    pub similar: Vec<Artist>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub comment: String,
    pub owner: String,
    pub public: bool,
    pub song_count: u32,
    pub duration: u32,
    pub cover_art: String,
    pub changed: String,
    /// Not the user's to change: a smart playlist, or someone else's.
    pub readonly: bool,
    /// When the server evaluates a smart playlist's rules again (OpenSubsonic); empty for a
    /// playlist of hand-picked songs.
    pub valid_until: String,
    #[serde(rename = "entry")]
    pub songs: Vec<Song>,
    /// The songs shown (indexes into `songs`, in the order they show) when the view sorts or
    /// filters them; `None` shows them all, in the playlist's own order.
    #[serde(skip)]
    pub view: Option<Vec<usize>>,
}

impl Playlist {
    /// A Navidrome smart playlist: its songs come from rules (an `.nsp` file) and update by
    /// themselves.
    /// `getPlaylist` names when the rules run again; the list only says it's read-only,
    /// which for a playlist of the user's own means smart.
    pub fn is_smart(&self, user: &str) -> bool {
        !self.valid_until.is_empty() || (self.readonly && (self.owner.is_empty() || self.owner == user))
    }
    /// The user may add, remove and reorder its songs, rename it and delete it.
    pub fn editable(&self, user: &str) -> bool {
        !self.readonly && self.valid_until.is_empty() && (self.owner.is_empty() || self.owner == user)
    }
    /// How many songs show.
    pub fn shown_count(&self) -> usize {
        self.view.as_ref().map_or(self.songs.len(), Vec::len)
    }
    /// The index in `songs` of the song shown at `shown` (past the end when none shows there).
    pub fn original_index(&self, shown: usize) -> usize {
        match &self.view {
            Some(view) => view.get(shown).copied().unwrap_or(self.songs.len()),
            None => shown,
        }
    }
    /// The song shown at `shown`.
    pub fn shown(&self, shown: usize) -> Option<&Song> {
        self.songs.get(self.original_index(shown))
    }
    /// The songs in the order they show.
    pub fn shown_songs(&self) -> Vec<Song> {
        (0..self.shown_count()).filter_map(|i| self.shown(i).cloned()).collect()
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Genre {
    pub value: String,
    pub song_count: u32,
    pub album_count: u32,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SearchResult {
    #[serde(rename = "artist")]
    pub artists: Vec<Artist>,
    #[serde(rename = "album")]
    pub albums: Vec<Album>,
    #[serde(rename = "song")]
    pub songs: Vec<Song>,
    /// Songs found by their lyrics on this computer, when that's on (not from the server).
    #[serde(skip)]
    pub lyric_hits: Vec<crate::lyric_index::LyricHit>,
    /// Playlists whose name has every word searched for (the server's search has none).
    #[serde(skip)]
    pub playlists: Vec<Playlist>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Starred {
    #[serde(rename = "artist")]
    pub artists: Vec<Artist>,
    #[serde(rename = "album")]
    pub albums: Vec<Album>,
    #[serde(rename = "song")]
    pub songs: Vec<Song>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct PlayQueue {
    pub current: Option<String>,
    /// Milliseconds into the current song.
    pub position: u64,
    #[serde(rename = "entry")]
    pub songs: Vec<Song>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ScanStatus {
    pub scanning: bool,
    pub count: u64,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct LyricLine {
    /// Milliseconds, when the lyrics are synced.
    pub start: Option<u64>,
    pub value: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Lyrics {
    pub synced: bool,
    pub line: Vec<LyricLine>,
}

/// The album lists `getAlbumList2` serves.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AlbumListKind {
    Newest,
    Recent,
    Frequent,
    Random,
    Starred,
    Highest,
    ByName,
    ByArtist,
    ByYear,
}

impl AlbumListKind {
    pub fn param(self) -> &'static str {
        match self {
            Self::Newest => "newest",
            Self::Recent => "recent",
            Self::Frequent => "frequent",
            Self::Random => "random",
            Self::Starred => "starred",
            Self::Highest => "highest",
            Self::ByName => "alphabeticalByName",
            Self::ByArtist => "alphabeticalByArtist",
            Self::ByYear => "byYear",
        }
    }
}
