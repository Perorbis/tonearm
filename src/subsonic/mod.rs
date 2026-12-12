//! A small, blocking Subsonic client for Navidrome. Calls run on worker threads, never the UI
//! thread. Authentication uses the API's salted token (`t = md5(password + salt)`), so the
//! password itself is never sent or stored.

pub mod models;

use std::fmt;
use std::time::Duration;

use md5::{Digest, Md5};
use serde::de::DeserializeOwned;
use serde_json::Value;
use ureq::Agent;
use ureq::tls::{TlsConfig, TlsProvider};

pub use models::*;

const API_VERSION: &str = "1.16.1";
pub const CLIENT_NAME: &str = "Tonearm";

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// The server couldn't be reached or the connection broke.
    Network(String),
    /// The server answered with a Subsonic error (40 = wrong credentials, 70 = not found, …).
    Server { code: i64, message: String },
    /// The answer wasn't what the API describes.
    Parse(String),
}

impl Error {
    #[cfg_attr(not(test), allow(dead_code))]
    pub fn is_auth(&self) -> bool {
        matches!(self, Error::Server { code: 40..=44, .. })
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Network(e) => write!(f, "Can't reach the server: {e}"),
            Error::Server { code: 40, .. } => write!(f, "Wrong username or password"),
            Error::Server { message, .. } => write!(f, "{message}"),
            Error::Parse(e) => write!(f, "Unexpected answer from the server: {e}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Where to connect and who as. `token` and `salt` stand in for the password.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Credentials {
    pub server: String,
    pub user: String,
    pub token: String,
    pub salt: String,
}

impl Credentials {
    pub fn from_password(server: &str, user: &str, password: &str) -> Self {
        let salt = new_salt();
        let token = md5_hex(&format!("{password}{salt}"));
        Credentials { server: normalize_server(server), user: user.trim().to_string(), token, salt }
    }
}

/// `music.example.com` → `https://music.example.com`, trailing slashes and `/rest` removed.
pub fn normalize_server(server: &str) -> String {
    let mut s = server.trim().trim_end_matches('/').to_string();
    if s.ends_with("/rest") {
        s.truncate(s.len() - 5);
    }
    if !s.starts_with("http://") && !s.starts_with("https://") {
        let local = s.starts_with("localhost") || s.starts_with("127.") || s.starts_with("192.168.") || s.starts_with("10.");
        s = format!("{}{s}", if local { "http://" } else { "https://" });
    }
    s
}

fn new_salt() -> String {
    let mut bytes = [0u8; 8];
    if getrandom::fill(&mut bytes).is_err() {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        bytes = (t.as_nanos() as u64).to_le_bytes();
    }
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn md5_hex(s: &str) -> String {
    Md5::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Percent-encodes a query component.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn agent(read_timeout: Duration) -> Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).build();
    Agent::config_builder()
        .tls_config(tls)
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_per_read(Some(read_timeout))
        .user_agent(format!("{CLIENT_NAME}/{}", env!("CARGO_PKG_VERSION")))
        .http_status_as_error(false)
        .build()
        .into()
}

#[derive(Clone)]
pub struct Client {
    creds: Credentials,
    agent: Agent,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").field("server", &self.creds.server).field("user", &self.creds.user).finish()
    }
}

impl Client {
    pub fn new(creds: Credentials) -> Self {
        Client { creds, agent: agent(Duration::from_secs(30)) }
    }

    /// The server's address ("https://music.example.com") and the user signed in.
    pub fn account(&self) -> (String, String) {
        (self.creds.server.clone(), self.creds.user.clone())
    }


    fn auth_query(&self) -> String {
        format!(
            "u={}&t={}&s={}&v={API_VERSION}&c={CLIENT_NAME}&f=json",
            encode(&self.creds.user),
            self.creds.token,
            self.creds.salt
        )
    }

    /// The full URL of an API method. Holds the token: never log it.
    pub fn url(&self, method: &str, params: &[(&str, String)]) -> String {
        let mut url = format!("{}/rest/{method}?{}", self.creds.server, self.auth_query());
        for (k, v) in params {
            url.push('&');
            url.push_str(k);
            url.push('=');
            url.push_str(&encode(v));
        }
        url
    }

    /// The untouched file, as the server stores it: no transcoding.
    pub fn stream_url(&self, id: &str) -> String {
        self.url("stream", &[("id", id.into()), ("format", "raw".into())])
    }

    /// A transcode, for files this player can't decode.
    pub fn transcode_url(&self, id: &str, format: &str, max_bit_rate: u32) -> String {
        self.url("stream", &[("id", id.into()), ("format", format.into()), ("maxBitRate", max_bit_rate.to_string())])
    }

    pub fn cover_url(&self, id: &str, size: u32) -> String {
        self.url("getCoverArt", &[("id", id.into()), ("size", size.to_string())])
    }

    pub fn fetch_bytes(&self, url: &str, limit: u64) -> Result<Vec<u8>> {
        let mut resp = self.agent.get(url).call().map_err(|e| Error::Network(e.to_string()))?;
        if !resp.status().is_success() {
            return Err(Error::Network(format!("HTTP {}", resp.status())));
        }
        let ty = resp.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        if ty.contains("json") || ty.contains("xml") {
            return Err(Error::Server { code: 70, message: "Not found".into() });
        }
        resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| Error::Network(e.to_string()))
    }

    fn call_raw(&self, method: &str, params: &[(&str, String)]) -> Result<Value> {
        let url = self.url(method, params);
        let mut resp = self.agent.get(&url).call().map_err(|e| Error::Network(e.to_string()))?;
        let status = resp.status();
        let body = resp.body_mut().with_config().limit(64 << 20).read_to_string().map_err(|e| Error::Network(e.to_string()))?;
        if !status.is_success() && !body.trim_start().starts_with('{') {
            return Err(Error::Network(format!("HTTP {status}")));
        }
        let mut root: Value = serde_json::from_str(&body).map_err(|e| Error::Parse(e.to_string()))?;
        let mut inner = root.get_mut("subsonic-response").map(Value::take).ok_or_else(|| Error::Parse("not a Subsonic server".into()))?;
        if inner.get("status").and_then(Value::as_str) != Some("ok") {
            let err = inner.get("error");
            let code = err.and_then(|e| e.get("code")).and_then(Value::as_i64).unwrap_or(0);
            let message = err.and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("The server refused the request").to_string();
            return Err(Error::Server { code, message });
        }
        Ok(inner.take())
    }

    fn call<T: DeserializeOwned + Default>(&self, method: &str, params: &[(&str, String)], key: &str) -> Result<T> {
        let mut v = self.call_raw(method, params)?;
        match v.get_mut(key).map(Value::take) {
            Some(inner) => serde_json::from_value(inner).map_err(|e| Error::Parse(format!("{method}: {e}"))),
            None => Ok(T::default()),
        }
    }

    fn call_list<T: DeserializeOwned>(&self, method: &str, params: &[(&str, String)], outer: &str, inner: &str) -> Result<Vec<T>> {
        let mut v = self.call_raw(method, params)?;
        let list = v.get_mut(outer).and_then(|o| o.get_mut(inner)).map(Value::take).unwrap_or(Value::Array(vec![]));
        serde_json::from_value(list).map_err(|e| Error::Parse(format!("{method}: {e}")))
    }

    /// Checks the server and the credentials; returns the server's name and version.
    pub fn ping(&self) -> Result<String> {
        let v = self.call_raw("ping", &[])?;
        let kind = v.get("type").and_then(Value::as_str).unwrap_or("Subsonic");
        let version = v.get("serverVersion").and_then(Value::as_str).unwrap_or("");
        let mut name = kind.to_string();
        if let Some(first) = name.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        Ok(format!("{name} {version}").trim().to_string())
    }

    pub fn album_list(&self, kind: AlbumListKind, size: u32, offset: u32) -> Result<Vec<Album>> {
        let mut params = vec![("type", kind.param().to_string()), ("size", size.to_string()), ("offset", offset.to_string())];
        if kind == AlbumListKind::ByYear {
            params.push(("fromYear", "3000".into()));
            params.push(("toYear", "0".into()));
        }
        self.call_list("getAlbumList2", &params, "albumList2", "album")
    }

    pub fn albums_by_genre(&self, genre: &str, size: u32, offset: u32) -> Result<Vec<Album>> {
        let params = [("type", "byGenre".to_string()), ("genre", genre.to_string()), ("size", size.to_string()), ("offset", offset.to_string())];
        self.call_list("getAlbumList2", &params, "albumList2", "album")
    }

    pub fn album(&self, id: &str) -> Result<Album> {
        self.call("getAlbum", &[("id", id.into())], "album")
    }

    pub fn artists(&self) -> Result<Vec<Artist>> {
        #[derive(serde::Deserialize, Default)]
        #[serde(default)]
        struct Index {
            artist: Vec<Artist>,
        }
        let indexes: Vec<Index> = self.call_list("getArtists", &[], "artists", "index")?;
        Ok(indexes.into_iter().flat_map(|i| i.artist).collect())
    }

    pub fn artist(&self, id: &str) -> Result<Artist> {
        self.call("getArtist", &[("id", id.into())], "artist")
    }

    pub fn artist_info(&self, id: &str) -> Result<ArtistInfo> {
        self.call("getArtistInfo2", &[("id", id.into()), ("count", "12".into())], "artistInfo2")
    }

    pub fn top_songs(&self, artist: &str, count: u32) -> Result<Vec<Song>> {
        self.call_list("getTopSongs", &[("artist", artist.into()), ("count", count.to_string())], "topSongs", "song")
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn song(&self, id: &str) -> Result<Song> {
        self.call("getSong", &[("id", id.into())], "song")
    }

    /// A song with its file path, last play and the tags lists leave out.
    pub fn song_details(&self, id: &str) -> Result<SongDetails> {
        self.call("getSong", &[("id", id.into())], "song")
    }

    /// Songs like this one (or like this artist's), from the server's agents.
    pub fn similar_songs(&self, id: &str, count: u32) -> Result<Vec<Song>> {
        self.call_list("getSimilarSongs2", &[("id", id.into()), ("count", count.to_string())], "similarSongs2", "song")
    }

    pub fn random_songs(&self, size: u32, genre: Option<&str>) -> Result<Vec<Song>> {
        let mut params = vec![("size", size.to_string())];
        if let Some(g) = genre {
            params.push(("genre", g.to_string()));
        }
        self.call_list("getRandomSongs", &params, "randomSongs", "song")
    }

    pub fn search(&self, query: &str, artists: u32, albums: u32, songs: u32) -> Result<SearchResult> {
        let params = [
            ("query", query.to_string()),
            ("artistCount", artists.to_string()),
            ("albumCount", albums.to_string()),
            ("songCount", songs.to_string()),
        ];
        self.call("search3", &params, "searchResult3")
    }

    /// A page of every song in the library (Navidrome answers an empty search with all of them).
    pub fn songs_page(&self, offset: u32, count: u32) -> Result<Vec<Song>> {
        let params = [
            ("query", String::new()),
            ("artistCount", "0".into()),
            ("albumCount", "0".into()),
            ("songCount", count.to_string()),
            ("songOffset", offset.to_string()),
        ];
        Ok(self.call::<SearchResult>("search3", &params, "searchResult3")?.songs)
    }

    pub fn starred(&self) -> Result<Starred> {
        self.call("getStarred2", &[], "starred2")
    }

    /// Stars (favourites) a song, album or artist.
    pub fn set_starred(&self, kind: StarKind, id: &str, starred: bool) -> Result<()> {
        let method = if starred { "star" } else { "unstar" };
        self.call_raw(method, &[(kind.param(), id.into())]).map(drop)
    }

    pub fn set_rating(&self, id: &str, rating: u8) -> Result<()> {
        self.call_raw("setRating", &[("id", id.into()), ("rating", rating.min(5).to_string())]).map(drop)
    }

    pub fn genres(&self) -> Result<Vec<Genre>> {
        self.call_list("getGenres", &[], "genres", "genre")
    }

    pub fn playlists(&self) -> Result<Vec<Playlist>> {
        self.call_list("getPlaylists", &[], "playlists", "playlist")
    }

    pub fn playlist(&self, id: &str) -> Result<Playlist> {
        self.call("getPlaylist", &[("id", id.into())], "playlist")
    }

    pub fn create_playlist(&self, name: &str, song_ids: &[String]) -> Result<Playlist> {
        let mut params = vec![("name", name.to_string())];
        params.extend(song_ids.iter().map(|id| ("songId", id.clone())));
        self.call("createPlaylist", &params, "playlist")
    }

    pub fn add_to_playlist(&self, id: &str, song_ids: &[String]) -> Result<()> {
        let mut params = vec![("playlistId", id.to_string())];
        params.extend(song_ids.iter().map(|s| ("songIdToAdd", s.clone())));
        self.call_raw("updatePlaylist", &params).map(drop)
    }

    pub fn remove_from_playlist(&self, id: &str, indexes: &[usize]) -> Result<()> {
        let mut params = vec![("playlistId", id.to_string())];
        params.extend(indexes.iter().map(|i| ("songIndexToRemove", i.to_string())));
        self.call_raw("updatePlaylist", &params).map(drop)
    }

    /// Replaces a playlist's songs (a new order), as `createPlaylist` with an id does.
    pub fn set_playlist_songs(&self, id: &str, song_ids: &[String]) -> Result<()> {
        let mut params = vec![("playlistId", id.to_string())];
        params.extend(song_ids.iter().map(|s| ("songId", s.clone())));
        self.call_raw("createPlaylist", &params).map(drop)
    }

    pub fn rename_playlist(&self, id: &str, name: &str) -> Result<()> {
        self.call_raw("updatePlaylist", &[("playlistId", id.into()), ("name", name.into())]).map(drop)
    }

    /// A public link to songs, an album or a playlist (Navidrome needs `EnableSharing`).
    /// `expires_ms`: when the link stops working, in ms since 1970; `None` for never.
    pub fn create_share(&self, id: &str, description: &str, expires_ms: Option<u64>) -> Result<String> {
        let mut params = vec![("id", id.to_string()), ("description", description.to_string())];
        if let Some(t) = expires_ms {
            params.push(("expires", t.to_string()));
        }
        let v = self.call_raw("createShare", &params)?;
        v.pointer("/shares/share/0/url").and_then(Value::as_str).map(str::to_string).ok_or_else(|| Error::Parse("createShare: no link in the answer".into()))
    }

    pub fn delete_playlist(&self, id: &str) -> Result<()> {
        self.call_raw("deletePlaylist", &[("id", id.into())]).map(drop)
    }

    /// Tells the server what plays: `submission` false for "now playing", true once it counts.
    pub fn scrobble(&self, id: &str, submission: bool, at_ms: Option<u64>) -> Result<()> {
        let mut params = vec![("id", id.to_string()), ("submission", submission.to_string())];
        if let Some(t) = at_ms {
            params.push(("time", t.to_string()));
        }
        self.call_raw("scrobble", &params).map(drop)
    }

    pub fn save_play_queue(&self, ids: &[String], current: Option<&str>, position_ms: u64) -> Result<()> {
        let mut params: Vec<(&str, String)> = ids.iter().map(|id| ("id", id.clone())).collect();
        if let Some(c) = current {
            params.push(("current", c.to_string()));
            params.push(("position", position_ms.to_string()));
        }
        self.call_raw("savePlayQueue", &params).map(drop)
    }

    pub fn play_queue(&self) -> Result<PlayQueue> {
        self.call("getPlayQueue", &[], "playQueue")
    }

    pub fn scan_status(&self) -> Result<ScanStatus> {
        self.call("getScanStatus", &[], "scanStatus")
    }

    pub fn start_scan(&self) -> Result<ScanStatus> {
        self.call("startScan", &[], "scanStatus")
    }

    pub fn lyrics(&self, song_id: &str) -> Result<Option<Lyrics>> {
        let v: Vec<Lyrics> = self.call_list("getLyricsBySongId", &[("id", song_id.into())], "lyricsList", "structuredLyrics")?;
        Ok(v.into_iter().max_by_key(|l| (l.synced, l.line.len())))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StarKind {
    Song,
    Album,
    Artist,
}

impl StarKind {
    fn param(self) -> &'static str {
        match self {
            StarKind::Song => "id",
            StarKind::Album => "albumId",
            StarKind::Artist => "artistId",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_servers() {
        assert_eq!(normalize_server("music.example.com/"), "https://music.example.com");
        assert_eq!(normalize_server("http://10.0.0.2:4533/rest"), "http://10.0.0.2:4533");
        assert_eq!(normalize_server("localhost:4533"), "http://localhost:4533");
    }

    #[test]
    fn tokens_follow_the_api() {
        // The Subsonic docs' example: password "sesame", salt "c19b2d".
        assert_eq!(md5_hex("sesamec19b2d"), "26719a1196d2a940705a59634eb18eab");
    }

    #[test]
    fn encodes_queries() {
        assert_eq!(encode("a b&c/ü"), "a%20b%26c%2F%C3%BC");
    }

    /// Runs against a live server when `TONEARM_TEST_SERVER`, `_USER` and `_PASS` are set.
    #[test]
    fn live_server() {
        let (Ok(server), Ok(user), Ok(pass)) =
            (std::env::var("TONEARM_TEST_SERVER"), std::env::var("TONEARM_TEST_USER"), std::env::var("TONEARM_TEST_PASS"))
        else {
            return;
        };
        let c = Client::new(Credentials::from_password(&server, &user, &pass));
        assert!(c.ping().unwrap().starts_with("Navidrome"));
        let albums = c.album_list(AlbumListKind::ByName, 50, 0).unwrap();
        assert!(!albums.is_empty());
        let album = c.album(&albums[0].id).unwrap();
        assert!(!album.songs.is_empty());
        let artists = c.artists().unwrap();
        assert!(!artists.is_empty());
        let artist = c.artist(&artists[0].id).unwrap();
        assert!(!artist.albums.is_empty());
        let found = c.search("glass", 5, 5, 5).unwrap();
        assert!(!found.albums.is_empty() || !found.songs.is_empty());
        let page = c.songs_page(0, 500).unwrap();
        assert!(page.len() >= album.songs.len());
        let song = &album.songs[0];
        c.set_starred(StarKind::Song, &song.id, true).unwrap();
        assert!(c.starred().unwrap().songs.iter().any(|s| s.id == song.id));
        c.set_starred(StarKind::Song, &song.id, false).unwrap();
        c.set_rating(&song.id, 4).unwrap();
        assert_eq!(c.song(&song.id).unwrap().user_rating, 4);
        c.set_rating(&song.id, 0).unwrap();
        let pl = c.create_playlist("Tonearm test", &[song.id.clone()]).unwrap();
        c.add_to_playlist(&pl.id, &[album.songs.last().unwrap().id.clone()]).unwrap();
        assert_eq!(c.playlist(&pl.id).unwrap().songs.len(), 2);
        c.remove_from_playlist(&pl.id, &[0]).unwrap();
        c.rename_playlist(&pl.id, "Tonearm renamed").unwrap();
        let back = c.playlist(&pl.id).unwrap();
        assert_eq!((back.songs.len(), back.name.as_str()), (1, "Tonearm renamed"));
        // A new order (what a drag in the playlist saves).
        let order: Vec<String> = album.songs.iter().rev().take(3).map(|s| s.id.clone()).collect();
        c.set_playlist_songs(&pl.id, &order).unwrap();
        assert_eq!(c.playlist(&pl.id).unwrap().songs.iter().map(|s| s.id.clone()).collect::<Vec<_>>(), order);
        // A share link, when the server allows sharing.
        match c.create_share(&pl.id, "Tonearm test", None) {
            Ok(url) => assert!(url.starts_with("http"), "{url}"),
            Err(e) => eprintln!("sharing off on this server: {e}"),
        }
        c.delete_playlist(&pl.id).unwrap();
        c.save_play_queue(&[song.id.clone()], Some(&song.id), 1234).unwrap();
        let q = c.play_queue().unwrap();
        assert_eq!((q.current.as_deref(), q.position), (Some(song.id.as_str()), 1234));
        assert!(!c.random_songs(5, None).unwrap().is_empty());
        assert!(!c.genres().unwrap().is_empty());
        c.scan_status().unwrap();
        let cover = c.fetch_bytes(&c.cover_url(&album.cover_art, 64), 1 << 20).unwrap();
        assert!(cover.len() > 100);
        let bad = Client::new(Credentials::from_password(&server, &user, "wrong"));
        assert!(bad.ping().unwrap_err().is_auth());
    }
}
