//! Settings, saved as JSON off the UI thread, and the server credentials, kept in the macOS
//! Keychain or the Windows Credential Manager. Only the salted token is stored, never the
//! password.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};

use serde::{Deserialize, Serialize};

use crate::i18n::{tr, trf};
use crate::subsonic::Credentials;

pub const APP_ID: &str = "com.tonearm.player";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ThemePref {
    #[default]
    System,
    Dark,
    Light,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ReplayGainMode {
    #[default]
    Off,
    Track,
    Album,
}

/// How a playlist's songs are shown: the server's order, or sorted. Only the view changes;
/// the playlist on the server keeps its order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SongSort {
    #[default]
    Manual,
    Title,
    Artist,
    Album,
    Duration,
    Year,
    Added,
    Plays,
    Rating,
}

impl SongSort {
    pub const ALL: [SongSort; 9] =
        [SongSort::Manual, SongSort::Title, SongSort::Artist, SongSort::Album, SongSort::Duration, SongSort::Year, SongSort::Added, SongSort::Plays, SongSort::Rating];

    pub fn id(self) -> &'static str {
        match self {
            SongSort::Manual => "manual",
            SongSort::Title => "title",
            SongSort::Artist => "artist",
            SongSort::Album => "album",
            SongSort::Duration => "duration",
            SongSort::Year => "year",
            SongSort::Added => "added",
            SongSort::Plays => "plays",
            SongSort::Rating => "rating",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SongSort::Manual => tr("Playlist order"),
            SongSort::Title => tr("Title"),
            SongSort::Artist => tr("Artist"),
            SongSort::Album => tr("Album"),
            SongSort::Duration => tr("Duration"),
            SongSort::Year => tr("Year"),
            SongSort::Added => tr("Recently added"),
            SongSort::Plays => tr("Most played"),
            SongSort::Rating => tr("Rating"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ListSort {
    pub by: SongSort,
    /// Shown back to front.
    pub reverse: bool,
}

impl ListSort {
    pub fn is_manual(&self) -> bool {
        self.by == SongSort::Manual && !self.reverse
    }
}

/// A format the server transcodes to, to use less data (on mobile internet, say).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Transcode {
    pub format: Codec,
    /// kbit/s.
    pub bit_rate: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    Opus,
    Mp3,
}

impl Codec {
    /// The name the server's transcoding settings know it by, and the decoder's hint.
    pub fn param(self) -> &'static str {
        match self {
            Codec::Opus => "opus",
            Codec::Mp3 => "mp3",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Codec::Opus => tr("Opus"),
            Codec::Mp3 => tr("MP3"),
        }
    }
}

impl Transcode {
    /// The choices the settings offer: Opus sounds better than MP3 at each rate; MP3 is there
    /// for servers without an Opus transcoding.
    pub const CHOICES: [Transcode; 7] = [
        Transcode { format: Codec::Opus, bit_rate: 192 },
        Transcode { format: Codec::Opus, bit_rate: 128 },
        Transcode { format: Codec::Opus, bit_rate: 96 },
        Transcode { format: Codec::Opus, bit_rate: 64 },
        Transcode { format: Codec::Mp3, bit_rate: 320 },
        Transcode { format: Codec::Mp3, bit_rate: 192 },
        Transcode { format: Codec::Mp3, bit_rate: 128 },
    ];
    pub fn id(self) -> String {
        format!("{}-{}", self.format.param(), self.bit_rate)
    }
    pub fn from_id(id: &str) -> Option<Transcode> {
        Transcode::CHOICES.into_iter().find(|t| t.id() == id)
    }
    /// "Opus 128 kbps".
    pub fn label(self) -> String {
        trf("{format} {bit_rate} kbps", &[("format", &self.format.label()), ("bit_rate", &self.bit_rate)])
    }
    /// About how much an hour of music costs, in MB.
    pub fn mb_per_hour(self) -> u32 {
        self.bit_rate * 3600 / 8 / 1000
    }
}

/// A server signed in to. The token lives in the keychain, under the server and user.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Account {
    pub server: String,
    pub user: String,
    /// What the server calls itself ("Navidrome 0.54.2"), for the switcher.
    pub name: String,
    /// Where no keychain exists (Linux development builds).
    pub token: Option<String>,
    pub salt: Option<String>,
}

impl Account {
    /// "alex on music.example.com".
    pub fn label(&self) -> String {
        let host = self.server.trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/');
        trf("{user} on {host}", &[("user", &self.user), ("host", &host)])
    }
    /// A short stable name for this account's files on disk (covers, downloads).
    pub fn tag(&self) -> String {
        tag(&self.server, &self.user)
    }
}

/// A short stable name for an account's files on disk.
pub fn tag(server: &str, user: &str) -> String {
    let h = format!("{user}@{server}").bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    format!("{:012x}", h & 0xffff_ffff_ffff)
}

/// A folder of playlists in the sidebar.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlaylistFolder {
    pub id: String,
    pub name: String,
    /// Its playlists' ids, in order.
    pub playlists: Vec<String>,
    /// Shown closed.
    pub collapsed: bool,
    /// The folder it's in (`None`: at the top level). Folders in a folder list in the order of
    /// the account's folder list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}

/// One filter of a parametric EQ.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct EqFilter {
    pub kind: FilterKind,
    /// Hz.
    pub freq: f32,
    /// dB.
    pub gain: f32,
    pub q: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterKind {
    Peak,
    LowShelf,
    HighShelf,
}

/// The headphone EQ: a preset's filters and the preamp that keeps them from clipping.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EqSettings {
    pub enabled: bool,
    /// The preset's name ("Sennheiser HD 600").
    pub name: String,
    /// dB, usually negative.
    pub preamp: f32,
    pub filters: Vec<EqFilter>,
}

impl EqSettings {
    pub fn active(&self) -> bool {
        self.enabled && (!self.filters.is_empty() || self.preamp != 0.0)
    }
}

/// When the sleep timer stops the music.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SleepAt {
    /// At this app clock time (seconds).
    Time(f64),
    EndOfSong,
    EndOfAlbum,
}

/// Crossfades the settings offer, in seconds (0 for none).
pub const CROSSFADES: [u32; 7] = [0, 2, 4, 6, 8, 10, 12];

/// The cover-art memory budgets the settings offer, in MB.
pub const ART_BUDGETS_MB: [u32; 8] = [40, 100, 200, 400, 1024, 2048, 4096, 8192];
/// How many songs after the current one may download ahead.
pub const PREFETCH_COUNTS: [u32; 7] = [1, 2, 3, 5, 10, 20, 50];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub server: String,
    pub user: String,
    pub volume: f32,
    pub muted: bool,
    pub theme: ThemePref,
    pub accent_from_art: bool,
    pub device: Option<String>,
    /// Switch the output device to each song's sample rate.
    pub match_rate: bool,
    pub replay_gain: ReplayGainMode,
    pub scrobble: bool,
    pub sync_queue: bool,
    pub show_queue: bool,
    /// Decoded cover art kept in memory, at most, in MB.
    pub art_memory_mb: u32,
    /// Stream songs into memory instead of temporary files on disk.
    pub stream_memory: bool,
    /// Songs after the current one to download ahead of time.
    pub prefetch: u32,
    /// Have the server transcode songs to save data; `None` streams the original files.
    pub transcode: Option<Transcode>,
    /// The quality on a metered connection (mobile internet, a phone's hotspot); `None` uses
    /// `transcode` there too.
    pub metered: Option<Transcode>,
    /// What offline downloads are stored as; `None` keeps the original files.
    pub offline_quality: Option<Transcode>,
    /// Windows: open the device in exclusive mode, at each song's rate, bypassing the mixer.
    pub exclusive: bool,
    /// Seconds songs overlap by (never within an album); 0 plays them gaplessly.
    pub crossfade: u32,
    pub eq: EqSettings,
    /// Every server signed in to; `server` and `user` name the one in use.
    pub accounts: Vec<Account>,
    /// Each playlist's view order, by playlist id.
    pub playlist_sort: HashMap<String, ListSort>,
    /// Keep a listening history on this computer.
    pub history: bool,
    /// Keep every song's lyrics on this computer, so search finds songs by their words.
    pub lyric_search: bool,
    /// Keep those lyrics in memory; otherwise they're read from disk while searching.
    pub lyrics_in_memory: bool,
    /// Keyboard shortcuts changed from the defaults: action id to chord ("mod+shift+l"), or
    /// empty for none.
    pub shortcuts: HashMap<String, String>,
    /// The interface's language ("de", "fr", …); empty follows the system.
    pub language: String,
    /// Look for new versions, download them, and install them at the quit.
    pub auto_update: bool,
    /// Sidebar items hidden from it, by key ("history", "playlists", …).
    pub sidebar_hidden: Vec<String>,
    /// The sidebar's pages in the order chosen, by key; pages missing go after them.
    pub sidebar_order: Vec<String>,
    /// Folders the playlists are sorted into, per account (by its tag). Kept on this computer:
    /// the server has no folders.
    pub playlist_folders: HashMap<String, Vec<PlaylistFolder>>,
    /// When the server has no lyrics for a song, look them up on LRCLIB.
    pub lrclib: bool,
    /// Tonearm Sync: statistics from all your computers in one place.
    pub stats_sync: SyncSettings,
    /// Each add-on's settings (`src/addons`).
    pub addons: Vec<crate::addons::AddonSettings>,
    /// Where no keychain exists (Linux development builds).
    pub token: Option<String>,
    pub salt: Option<String>,
}

/// Tonearm Sync's settings. The token is in the keychain.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SyncSettings {
    /// The sync server ("https://sync.example.com"); empty while sync is off.
    pub url: String,
    /// The account on it, as the server named it.
    pub account: String,
    /// This computer, to the server: named once, kept across connections.
    pub device: String,
    /// What the server shows for this computer.
    pub device_name: String,
    /// What the account may use (`crate::cloud`), as the server last said.
    pub features: Vec<String>,
    /// Settings follow you to your other computers (with the `settings` feature).
    pub settings: bool,
    /// Your phone (or a browser) can see what plays here and control it (`remote`).
    pub remote: bool,
    /// Where no keychain exists (Linux development builds).
    pub token: Option<String>,
}

impl Default for SyncSettings {
    fn default() -> Self {
        SyncSettings { url: String::new(), account: String::new(), device: String::new(), device_name: String::new(), features: Vec::new(), settings: true, remote: false, token: None }
    }
}

impl SyncSettings {
    pub fn on(&self) -> bool {
        !self.url.is_empty()
    }

    /// Connected, and the account has `feature`. A server that names no features has only the
    /// statistics.
    pub fn has(&self, feature: &str) -> bool {
        self.on() && (self.features.iter().any(|f| f == feature) || (self.features.is_empty() && feature == crate::cloud::STATS))
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            server: String::new(),
            user: String::new(),
            volume: 1.0,
            muted: false,
            theme: ThemePref::System,
            accent_from_art: true,
            device: None,
            match_rate: true,
            replay_gain: ReplayGainMode::Off,
            scrobble: true,
            sync_queue: true,
            show_queue: false,
            art_memory_mb: 40,
            stream_memory: false,
            prefetch: 1,
            transcode: None,
            metered: Some(Transcode { format: Codec::Opus, bit_rate: 128 }),
            offline_quality: None,
            exclusive: false,
            crossfade: 0,
            eq: EqSettings::default(),
            accounts: Vec::new(),
            playlist_sort: HashMap::new(),
            history: true,
            lyric_search: false,
            lyrics_in_memory: true,
            shortcuts: HashMap::new(),
            language: String::new(),
            auto_update: true,
            sidebar_hidden: Vec::new(),
            sidebar_order: Vec::new(),
            playlist_folders: HashMap::new(),
            lrclib: false,
            stats_sync: SyncSettings::default(),
            addons: Vec::new(),
            token: None,
            salt: None,
        }
    }
}

pub struct Dirs {
    pub config: PathBuf,
    pub cache: PathBuf,
    pub data: PathBuf,
}

impl Dirs {
    pub fn new() -> Dirs {
        match rune::dirs::AppDirs::new(APP_ID) {
            Some(d) => Dirs { config: d.config().to_path_buf(), cache: d.cache().to_path_buf(), data: d.data().to_path_buf() },
            None => {
                let t = std::env::temp_dir().join("tonearm");
                Dirs { config: t.join("config"), cache: t.join("cache"), data: t.join("data") }
            }
        }
    }
    pub fn settings_file(&self) -> PathBuf {
        self.config.join("settings.json")
    }
    pub fn covers(&self) -> PathBuf {
        self.cache.join("covers")
    }
    pub fn streams(&self) -> PathBuf {
        self.cache.join("streams")
    }
    /// Songs kept for listening offline: data, not cache, so the system doesn't clear them.
    pub fn offline(&self) -> PathBuf {
        self.data.join("offline")
    }
    pub fn history(&self) -> PathBuf {
        self.data.join("history")
    }
    /// Everything heard here, for the Statistics page.
    pub fn listens(&self) -> PathBuf {
        self.data.join("listens")
    }
    /// The lyrics search reads: data, since reading them again takes a request per song.
    pub fn lyrics(&self) -> PathBuf {
        self.data.join("lyrics")
    }
}

/// Reads the settings: a small file, read once at launch before the first frame.
pub fn load(dirs: &Dirs) -> Settings {
    let mut s: Settings = std::fs::read(dirs.settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    // Settings from before there were several servers name the one they had.
    if !s.server.is_empty() && !s.accounts.iter().any(|a| a.server == s.server && a.user == s.user) {
        s.accounts.push(Account { server: s.server.clone(), user: s.user.clone(), name: String::new(), token: s.token.clone(), salt: s.salt.clone() });
    }
    s
}

impl Settings {
    pub fn account(&self) -> Option<&Account> {
        self.accounts.iter().find(|a| a.server == self.server && a.user == self.user)
    }
    /// This account's tag, for its files on disk.
    pub fn tag(&self) -> String {
        tag(&self.server, &self.user)
    }
}

/// Writes settings on a thread of its own, coalescing bursts, so the UI never waits on disk.
#[derive(Clone)]
pub struct Saver {
    tx: Sender<Settings>,
}

impl Saver {
    pub fn new(path: PathBuf) -> Saver {
        let (tx, rx) = mpsc::channel::<Settings>();
        let _ = std::thread::Builder::new().name("tonearm-settings".into()).spawn(move || {
            while let Ok(mut s) = rx.recv() {
                // Take the newest of a burst.
                std::thread::sleep(std::time::Duration::from_millis(150));
                while let Ok(newer) = rx.try_recv() {
                    s = newer;
                }
                if let Some(dir) = path.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                if let Ok(json) = serde_json::to_vec_pretty(&s) {
                    let tmp = path.with_extension("json.tmp");
                    if std::fs::write(&tmp, json).is_ok() {
                        let _ = std::fs::rename(&tmp, &path);
                    }
                }
            }
        });
        Saver { tx }
    }
    pub fn save(&self, s: &Settings) {
        let _ = self.tx.send(s.clone());
    }
}

fn account(server: &str, user: &str) -> String {
    format!("{user}@{server}")
}

/// Stores the token for this server and user, and makes it the account in use. Runs on a
/// worker (the keychain may block).
pub fn store_credentials(c: &Credentials, settings: &mut Settings) -> Result<(), String> {
    settings.server = c.server.clone();
    settings.user = c.user.clone();
    let i = match settings.accounts.iter().position(|a| a.server == c.server && a.user == c.user) {
        Some(i) => i,
        None => {
            settings.accounts.push(Account { server: c.server.clone(), user: c.user.clone(), ..Default::default() });
            settings.accounts.len() - 1
        }
    };
    settings.token = None;
    settings.salt = None;
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &account(&c.server, &c.user)).map_err(|e| e.to_string())?;
        entry.set_password(&format!("{}:{}", c.salt, c.token)).map_err(|e| e.to_string())?;
        settings.accounts[i].token = None;
        settings.accounts[i].salt = None;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = account;
        settings.accounts[i].token = Some(c.token.clone());
        settings.accounts[i].salt = Some(c.salt.clone());
        Ok(())
    }
}

/// The credentials of the account in use.
pub fn load_credentials(settings: &Settings) -> Option<Credentials> {
    let a = settings.account()?;
    if let (Some(token), Some(salt)) = (&a.token, &a.salt) {
        return Some(Credentials { server: a.server.clone(), user: a.user.clone(), token: token.clone(), salt: salt.clone() });
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &account(&a.server, &a.user)).ok()?;
        let secret = entry.get_password().ok()?;
        let (salt, token) = secret.split_once(':')?;
        Some(Credentials { server: a.server.clone(), user: a.user.clone(), token: token.into(), salt: salt.into() })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    None
}

/// Signs the account in use out: its token leaves the keychain and the list.
pub fn forget_credentials(settings: &mut Settings) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Ok(entry) = keyring::Entry::new("Tonearm", &account(&settings.server, &settings.user)) {
        let _ = entry.delete_credential();
    }
    let (server, user) = (settings.server.clone(), settings.user.clone());
    settings.accounts.retain(|a| !(a.server == server && a.user == user));
    settings.token = None;
    settings.salt = None;
}

/// The keychain entry of a sync server's token.
fn sync_entry(url: &str) -> String {
    format!("sync:{url}")
}

/// Keeps the token for the sync server `sync.url`. Runs on a worker (the keychain may block).
pub fn store_sync_token(sync: &mut SyncSettings, token: &str) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &sync_entry(&sync.url)).map_err(|e| e.to_string())?;
        entry.set_password(token).map_err(|e| e.to_string())?;
        sync.token = None;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = sync_entry;
        sync.token = Some(token.to_string());
        Ok(())
    }
}

/// The token for the sync server `sync.url`, when there is one.
pub fn load_sync_token(sync: &SyncSettings) -> Option<String> {
    if let Some(t) = &sync.token {
        return Some(t.clone());
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        keyring::Entry::new("Tonearm", &sync_entry(&sync.url)).ok()?.get_password().ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    None
}

/// Takes the sync server's token out of the keychain.
pub fn forget_sync_token(sync: &mut SyncSettings) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Ok(entry) = keyring::Entry::new("Tonearm", &sync_entry(&sync.url)) {
        let _ = entry.delete_credential();
    }
    sync.token = None;
}
