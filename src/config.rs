//! Settings, saved as JSON off the UI thread, and the server credentials, kept in the macOS
//! Keychain or the Windows Credential Manager. Only the salted token is stored, never the
//! password.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{self, Sender};

use serde::{Deserialize, Serialize};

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
            SongSort::Manual => "Playlist order",
            SongSort::Title => "Title",
            SongSort::Artist => "Artist",
            SongSort::Album => "Album",
            SongSort::Duration => "Duration",
            SongSort::Year => "Year",
            SongSort::Added => "Recently added",
            SongSort::Plays => "Most played",
            SongSort::Rating => "Rating",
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
    /// Each playlist's view order, by playlist id.
    pub playlist_sort: HashMap<String, ListSort>,
    /// Where no keychain exists (Linux development builds).
    pub token: Option<String>,
    pub salt: Option<String>,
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
            playlist_sort: HashMap::new(),
            token: None,
            salt: None,
        }
    }
}

pub struct Dirs {
    pub config: PathBuf,
    pub cache: PathBuf,
}

impl Dirs {
    pub fn new() -> Dirs {
        match rune::dirs::AppDirs::new(APP_ID) {
            Some(d) => Dirs { config: d.config().to_path_buf(), cache: d.cache().to_path_buf() },
            None => {
                let t = std::env::temp_dir().join("tonearm");
                Dirs { config: t.join("config"), cache: t.join("cache") }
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
}

/// Reads the settings: a small file, read once at launch before the first frame.
pub fn load(dirs: &Dirs) -> Settings {
    std::fs::read(dirs.settings_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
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

/// Stores the token for this server and user. Runs on a worker (the keychain may block).
pub fn store_credentials(c: &Credentials, settings: &mut Settings) -> Result<(), String> {
    settings.server = c.server.clone();
    settings.user = c.user.clone();
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &account(&c.server, &c.user)).map_err(|e| e.to_string())?;
        entry.set_password(&format!("{}:{}", c.salt, c.token)).map_err(|e| e.to_string())?;
        settings.token = None;
        settings.salt = None;
        Ok(())
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = account;
        settings.token = Some(c.token.clone());
        settings.salt = Some(c.salt.clone());
        Ok(())
    }
}

pub fn load_credentials(settings: &Settings) -> Option<Credentials> {
    if settings.server.is_empty() || settings.user.is_empty() {
        return None;
    }
    if let (Some(token), Some(salt)) = (&settings.token, &settings.salt) {
        return Some(Credentials { server: settings.server.clone(), user: settings.user.clone(), token: token.clone(), salt: salt.clone() });
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &account(&settings.server, &settings.user)).ok()?;
        let secret = entry.get_password().ok()?;
        let (salt, token) = secret.split_once(':')?;
        Some(Credentials { server: settings.server.clone(), user: settings.user.clone(), token: token.into(), salt: salt.into() })
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    None
}

pub fn forget_credentials(settings: &mut Settings) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    if let Ok(entry) = keyring::Entry::new("Tonearm", &account(&settings.server, &settings.user)) {
        let _ = entry.delete_credential();
    }
    settings.token = None;
    settings.salt = None;
}
