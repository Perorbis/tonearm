//! The app's state and the plumbing that feeds it: a pool for server calls, a bus that lands
//! their answers on the UI thread, and the hooks Rune calls (`setup`, `poll`, keys).

pub mod cast;
pub mod downloads;
pub mod drag;
pub mod eq;
pub mod library;
pub mod listening;
pub mod lyric_search;
pub mod palette;
pub mod sleep;
pub mod playback;
pub mod shortcuts;
pub mod stats;
pub mod stats_sync;
pub mod cloud;
pub mod remote;
pub mod together;
pub mod sidebar;
pub mod integrations;
pub mod wave;
pub mod updates;
pub mod addons;
pub mod dialogs;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};

use rune::{Latest, Live, LiveText, TextEdit, Tx, Waker};

use crate::art::Art;
use crate::audio::{Engine, Status};
use crate::config::{self, Dirs, Saver, Settings};
use crate::i18n::trf;
use crate::media::{Media, MediaCmd};
use crate::queue::Queue;
use crate::subsonic::{Album, AlbumListKind, Artist, ArtistInfo, Client, Genre, Lyrics, Playlist, SearchResult, Song, Starred};

/// Work for the UI thread, from any thread.
pub type Job = Box<dyn FnOnce(&mut App) + Send>;

#[derive(Clone)]
pub struct Bus {
    tx: Sender<Job>,
    waker: Arc<OnceLock<Waker>>,
}

impl Bus {
    pub fn send(&self, job: Job) {
        let _ = self.tx.send(job);
        if let Some(w) = self.waker.get() {
            w();
        }
    }
}

/// A few threads for server calls, so a slow server never holds the window.
pub struct Pool {
    tx: Sender<Box<dyn FnOnce() + Send>>,
}

impl Pool {
    fn new(n: usize) -> Pool {
        let (tx, rx) = mpsc::channel::<Box<dyn FnOnce() + Send>>();
        let rx = Arc::new(Mutex::new(rx));
        for i in 0..n {
            let rx = rx.clone();
            let _ = std::thread::Builder::new().name(format!("tonearm-api-{i}")).spawn(move || loop {
                let job = rx.lock().unwrap_or_else(|e| e.into_inner()).recv();
                match job {
                    Ok(job) => job(),
                    Err(_) => return,
                }
            });
        }
        Pool { tx }
    }
    fn spawn(&self, f: impl FnOnce() + Send + 'static) {
        let _ = self.tx.send(Box::new(f));
    }
}

/// Something fetched: not yet, on its way, here, or failed.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(t) => Some(t),
            _ => None,
        }
    }
    pub fn is_idle(&self) -> bool {
        matches!(self, Load::Idle)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Route {
    Home,
    Albums,
    Artists,
    Songs,
    Favorites,
    Genres,
    Album(String),
    Artist(String),
    Playlist(String),
    Genre(String),
    Search,
    Settings,
    Licenses,
    Downloads,
    Equalizer,
    Stats,
    History,
    /// An add-on's page, by its id.
    Addon(String),
}

impl Route {
    pub fn key(&self) -> String {
        match self {
            Route::Album(id) => format!("album-{id}"),
            Route::Artist(id) => format!("artist-{id}"),
            Route::Playlist(id) => format!("playlist-{id}"),
            Route::Genre(g) => format!("genre-{g}"),
            Route::Addon(id) => format!("addon-{id}"),
            other => format!("{other:?}").to_lowercase(),
        }
    }
}

/// The Settings page's tabs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsTab {
    /// Servers, appearance, the sidebar, updates, about.
    #[default]
    General,
    Playback,
    /// The library, downloads and memory.
    Library,
    /// Last.fm, ListenBrainz, LRCLIB and Tonearm Sync.
    Services,
    Addons,
    Shortcuts,
}

impl SettingsTab {
    pub const ALL: [SettingsTab; 6] = [SettingsTab::General, SettingsTab::Playback, SettingsTab::Library, SettingsTab::Services, SettingsTab::Addons, SettingsTab::Shortcuts];
}

#[derive(Clone, Debug, PartialEq)]
pub enum Screen {
    /// Reading saved credentials and reaching the server.
    Connecting,
    Login,
    Main,
}

pub struct LoginForm {
    pub server: TextEdit,
    pub user: TextEdit,
    pub password: TextEdit,
    pub busy: bool,
    pub error: Option<String>,
    /// Adding another server while signed in to one: Cancel goes back to it.
    pub adding: bool,
}

/// A list the server pages through (all albums, all songs).
#[derive(Default)]
pub struct Paged<T> {
    pub items: Vec<T>,
    pub loading: bool,
    pub done: bool,
    pub error: Option<String>,
    /// Bumped when the list restarts (a new sort), so stale pages are dropped.
    pub generation: u64,
}

#[derive(Default)]
pub struct HomeData {
    pub recent: Load<Vec<Album>>,
    pub newest: Load<Vec<Album>>,
    pub frequent: Load<Vec<Album>>,
    pub random: Load<Vec<Album>>,
    pub starred: Load<Vec<Album>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistPage {
    pub artist: Artist,
    pub top: Vec<Song>,
    /// The server knew the artist's popular songs (else `top` is from their albums).
    pub top_is_popular: bool,
    pub info: ArtistInfo,
}

pub struct Toast {
    pub id: u64,
    pub text: String,
    pub until: f64,
}

/// The seek bar's fill: a live rect, moved from `poll` one device pixel at a time, so playback
/// moves it without re-running views and without drawing at the display's full rate.
pub struct Progress {
    pub width: f32,
    pub h: f32,
    pub live: Live<[f32; 4]>,
    /// The knob that shows on hover, moved with the fill.
    pub knob: Live<[f32; 4]>,
}

/// The seek bar's knob and the strip it sits in, which is taller than the bar to be easy to hit.
pub const KNOB: f32 = 12.0;
pub const SEEK_AREA_H: f32 = 16.0;

impl Progress {
    fn new(h: f32) -> Progress {
        Progress { width: 0.0, h, live: Live::new([0.0, 0.0, 0.0, h]), knob: Live::new(Progress::knob_at(0.0, 0.0)) }
    }
    /// The knob's rect in the strip, centred on the bar's end at `x`.
    pub fn knob_at(x: f32, width: f32) -> [f32; 4] {
        [(x - KNOB / 2.0).clamp(-KNOB / 2.0, (width - KNOB / 2.0).max(-KNOB / 2.0)), (SEEK_AREA_H - KNOB) / 2.0, KNOB, KNOB]
    }
    pub fn show(&self, frac: f32) {
        let x = self.width * frac.clamp(0.0, 1.0);
        self.live.set([0.0, 0.0, x, self.h]);
        self.knob.set(Progress::knob_at(x, self.width));
    }
}

/// Where the bar was last told the song is; it extrapolates from there while playing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Anchor {
    pub pos: f64,
    pub at: f64,
    pub dur: f64,
    pub playing: bool,
}

pub struct PlayerUi {
    pub status: Status,
    /// The slider's position, 0..=1.
    pub volume: f32,
    pub muted: bool,
    pub elapsed: LiveText,
    pub bar: Progress,
    pub big_bar: Progress,
    pub anchor: Anchor,
    /// The engine's play ids for queue entries (repeat-one plays one entry again).
    pub plays: HashMap<u64, u64>,
    /// The plays streaming a server transcode, and in what.
    pub transcodes: HashMap<u64, crate::config::Transcode>,
    pub next_play: u64,
    /// Waiting for a song to start.
    pub loading: bool,
    /// Where a seek drag is, 0..=1.
    pub scrubbing: Option<f32>,
    pub scrobbled: bool,
    /// The play is in the listening history.
    pub recorded: bool,
    pub failures: u32,
    pub position: f64,
}

pub struct App {
    pub bus: Bus,
    rx: Receiver<Job>,
    pool: Pool,
    pub sync: bool,
    pub client: Option<Client>,
    pub server_name: String,
    pub engine: Engine,
    pub art: Art,
    pub settings: Settings,
    saver: Saver,
    pub media: Option<Media>,
    pub media_ready: bool,
    /// The window's device pixels per point, from the last view.
    pub scale: std::cell::Cell<f32>,
    /// The system asks for less motion, as of the last view.
    pub reduced_motion: std::cell::Cell<bool>,
    /// The bars that mark the song playing in lists.
    pub wave: wave::Wave,

    pub screen: Screen,
    pub login: LoginForm,
    pub route: Route,
    pub back: Vec<Route>,
    pub forward: Vec<Route>,

    pub home: HomeData,
    pub albums: Paged<Album>,
    pub album_sort: AlbumListKind,
    pub songs: Paged<Song>,
    pub artists: Load<Vec<Artist>>,
    pub genres: Load<Vec<Genre>>,
    pub playlists: Load<Vec<Playlist>>,
    pub favorites: Load<Starred>,
    pub album_pages: HashMap<String, Load<Album>>,
    pub artist_pages: HashMap<String, Load<ArtistPage>>,
    pub playlist_pages: HashMap<String, Load<Playlist>>,
    pub genre_pages: HashMap<String, Load<Vec<Album>>>,
    /// Stars and ratings as the user set them, ahead of the server's lists.
    pub starred: HashMap<String, bool>,
    pub ratings: HashMap<String, u8>,

    pub search: TextEdit,
    pub search_query: String,
    pub search_results: Latest<Result<SearchResult, String>>,
    pub found: Option<SearchResult>,

    pub queue: Queue,
    pub player: PlayerUi,
    pub show_queue: bool,
    pub now_playing: bool,
    pub lyrics: HashMap<String, Load<Option<Lyrics>>>,
    pub show_lyrics: bool,
    /// Text to put on the clipboard at the next frame (an answer can't reach `Tx` itself).
    pub pending_copy: Option<String>,
    /// A page to open in the browser at the next frame, likewise.
    pub pending_open: Option<String>,
    /// Last.fm, ListenBrainz and LRCLIB.
    pub integrations: integrations::Integrations,
    /// A playlist folder being named in the sidebar.
    pub folder_edit: Option<(String, TextEdit)>,
    /// The folder the playlist being created goes into.
    pub pending_folder: Option<String>,
    /// What's open over the window: a song's details, or a question.
    pub dialog: Option<dialogs::Dialog>,
    /// Albums and playlists kept on disk.
    pub offline: crate::offline::Offline,
    /// What was played here, and when.
    pub history: crate::history::History,
    /// Every song's lyrics, for search, when that's on.
    pub lyric_search: lyric_search::LyricSearch,
    /// Everything heard here, for the Statistics page.
    pub listens: crate::listens::Log,
    /// The song being heard, until it ends and goes in the log.
    pub listening: Option<crate::listens::Listen>,
    /// How many plays the History page shows.
    pub history_shown: usize,
    /// The connection is metered (mobile internet, a phone's hotspot).
    pub metered: bool,
    /// The server can't be reached: only downloads play.
    pub offline_mode: bool,
    /// The EQ page's AutoEq search, while it shows.
    pub eq_browser: Option<eq::EqBrowser>,
    /// Songs being dragged.
    pub drag: Option<drag::Dragging>,
    /// Quick navigation, while open.
    pub palette: Option<palette::Palette>,
    /// When the sleep timer stops the music.
    pub sleep: Option<crate::config::SleepAt>,
    /// The queue entry and album playing when the timer was set.
    pub sleep_from: Option<(u64, String)>,
    /// The timer is fading the volume out.
    pub sleep_fading: bool,
    /// The speaker playing, while casting.
    pub cast: Option<cast::Casting>,
    /// The speaker picker and what it found.
    pub cast_picker: cast::CastPicker,
    /// The shortcut waiting for its new keys, in Settings.
    pub recording_shortcut: Option<&'static str>,
    /// The sections open on the licenses page.
    pub licenses_open: std::collections::HashSet<usize>,

    pub toasts: Vec<Toast>,
    next_toast: u64,
    pub scan: Option<String>,
    pub devices: Vec<String>,
    /// A rename in progress: the playlist and its field.
    pub renaming: Option<(String, TextEdit)>,
    /// The search field on a playlist's page, and the playlist it searches.
    pub playlist_find: TextEdit,
    pub playlist_find_id: String,
    pub queue_dirty_at: Option<f64>,
    pub clock: f64,
    /// Set by a job whose change the view doesn't show (a progress tick).
    pub quiet: bool,
    /// The synced lyric line being sung, when lyrics show.
    pub lyric_line: Option<usize>,
    /// The line the lyrics were last scrolled to, and for which song.
    pub lyric_scrolled: Option<(String, usize)>,
    /// What this run played.
    pub session: stats::Session,
    /// The library in numbers, for the Statistics page.
    pub stats: Load<stats::LibraryStats>,
    /// A count is running (a refresh keeps the last one showing meanwhile).
    pub stats_busy: bool,
    /// What was heard on this computer, while the Statistics page shows.
    pub device_stats: Load<stats::DeviceStats>,
    pub stats_sync: stats_sync::StatsSync,
    pub cloud: cloud::Cloud,
    /// The settings were saved since the last look: they go to Tonearm Sync soon.
    settings_changed: std::cell::Cell<bool>,
    /// Where the settings file is (Tonearm Sync keeps its own beside it).
    config_dir: std::path::PathBuf,
    /// New versions: looking, downloading, and the one waiting for the quit.
    pub updates: updates::Updates,
    /// Add-ons: installed, being installed, and what they answered.
    pub addons: addons::Addons,
    /// The tab the Settings page shows.
    pub settings_tab: SettingsTab,
}

impl App {
    pub fn new() -> App {
        let (tx, rx) = mpsc::channel();
        let bus = Bus { tx, waker: Arc::new(OnceLock::new()) };
        let dirs = Dirs::new();
        let settings = config::load(&dirs);
        crate::i18n::set_language(&settings.language);
        let saver = Saver::new(dirs.settings_file());
        let events = bus.clone();
        let engine = Engine::new(dirs.streams(), move |e| {
            let job: Job = Box::new(move |s: &mut App| s.on_engine(e));
            events.send(job);
        });
        let art = Art::new(dirs.covers());
        art.set_account(&settings.tag());
        let mut offline = crate::offline::Offline::new(dirs.offline());
        offline.set_account(&settings.tag());
        let mut history = crate::history::History::new(dirs.history());
        history.set_account(&settings.tag());
        let mut listens = crate::listens::Log::new(dirs.listens());
        listens.set_account(&settings.tag(), history.file());
        let mut lyrics = lyric_search::LyricSearch::new(dirs.lyrics());
        lyrics.set_account(&settings.tag());
        let streams = dirs.streams();
        let _ = std::thread::Builder::new().name("tonearm-clean".into()).spawn(move || crate::audio::source::clean_leftovers(&streams));
        let sync = std::env::var_os("TONEARM_SYNC").is_some();
        let env_login = std::env::var("TONEARM_SERVER").ok();
        let screen = if settings.server.is_empty() && env_login.is_none() { Screen::Login } else { Screen::Connecting };
        let login = LoginForm {
            server: TextEdit::new(env_login.as_deref().unwrap_or(&settings.server)),
            user: TextEdit::new(std::env::var("TONEARM_USER").ok().as_deref().unwrap_or(&settings.user)),
            password: TextEdit::new("").secure(),
            busy: false,
            error: None,
            adding: false,
        };
        let show_queue = settings.show_queue;
        let player = PlayerUi {
            status: Status::default(),
            volume: settings.volume.clamp(0.0, 1.0),
            muted: settings.muted,
            elapsed: LiveText::new("0:00"),
            bar: Progress::new(playback::BAR_H),
            big_bar: Progress::new(playback::BIG_BAR_H),
            anchor: Anchor::default(),
            plays: HashMap::new(),
            transcodes: HashMap::new(),
            next_play: 0,
            loading: false,
            scrubbing: None,
            scrobbled: false,
            recorded: false,
            failures: 0,
            position: 0.0,
        };
        engine.set_match_rate(settings.match_rate);
        engine.set_device(settings.device.clone());
        engine.set_eq(settings.eq.clone());
        engine.set_crossfade(settings.crossfade as f64);
        engine.set_exclusive(settings.exclusive && cfg!(target_os = "windows"));
        let mut app = App {
            bus,
            rx,
            pool: Pool::new(4),
            sync,
            client: None,
            server_name: String::new(),
            engine,
            art,
            settings,
            saver,
            media: None,
            media_ready: false,
            scale: std::cell::Cell::new(2.0),
            reduced_motion: std::cell::Cell::new(false),
            wave: wave::Wave::default(),
            screen,
            login,
            route: Route::Home,
            back: Vec::new(),
            forward: Vec::new(),
            home: HomeData::default(),
            albums: Paged::default(),
            album_sort: AlbumListKind::Newest,
            songs: Paged::default(),
            artists: Load::Idle,
            genres: Load::Idle,
            playlists: Load::Idle,
            favorites: Load::Idle,
            album_pages: HashMap::new(),
            artist_pages: HashMap::new(),
            playlist_pages: HashMap::new(),
            genre_pages: HashMap::new(),
            starred: HashMap::new(),
            ratings: HashMap::new(),
            search: TextEdit::new(""),
            search_query: String::new(),
            search_results: Latest::default().debounce(std::time::Duration::from_millis(180)),
            found: None,
            queue: Queue::default(),
            player,
            show_queue,
            now_playing: false,
            lyrics: HashMap::new(),
            show_lyrics: false,
            licenses_open: Default::default(),
            recording_shortcut: None,
            cast: None,
            cast_picker: Default::default(),
            palette: None,
            drag: None,
            eq_browser: None,
            offline,
            history,
            listens,
            listening: None,
            lyric_search: lyrics,
            history_shown: 200,
            offline_mode: false,
            metered: false,
            pending_copy: None,
            pending_open: None,
            integrations: integrations::Integrations::default(),
            folder_edit: None,
            pending_folder: None,
            dialog: None,
            sleep: None,
            sleep_from: None,
            sleep_fading: false,
            toasts: Vec::new(),
            next_toast: 0,
            scan: None,
            devices: Vec::new(),
            renaming: None,
            playlist_find: TextEdit::new(""),
            playlist_find_id: String::new(),
            queue_dirty_at: None,
            clock: 0.0,
            quiet: false,
            lyric_line: None,
            lyric_scrolled: None,
            session: stats::Session::default(),
            stats: Load::Idle,
            stats_busy: false,
            device_stats: Load::Idle,
            stats_sync: stats_sync::StatsSync::default(),
            cloud: cloud::Cloud::default(),
            settings_changed: std::cell::Cell::new(false),
            config_dir: dirs.config.clone(),
            updates: updates::Updates::new(),
            addons: addons::Addons::new(crate::addons::dir(&dirs.data)),
            settings_tab: SettingsTab::General,
        };
        app.art.set_budget_mb(app.settings.art_memory_mb);
        app.engine.set_memory(app.settings.stream_memory);
        app.apply_gain();
        app
    }

    pub fn save_settings(&self) {
        self.saver.save(&self.settings);
        self.settings_changed.set(true);
    }

    /// Runs `work` against the server on the pool, then `done` with its answer on the UI thread.
    pub fn fetch<T: Send + 'static>(
        &mut self,
        work: impl FnOnce(&Client) -> crate::subsonic::Result<T> + Send + 'static,
        done: impl FnOnce(&mut App, Result<T, String>) + Send + 'static,
    ) {
        let Some(client) = self.client.clone() else { return };
        if self.sync {
            let r = work(&client).map_err(|e| e.to_string());
            done(self, r);
            return;
        }
        let bus = self.bus.clone();
        self.pool.spawn(move || {
            let r = work(&client).map_err(|e| e.to_string());
            bus.send(Box::new(move |s: &mut App| done(s, r)));
        });
    }

    /// Like [`App::fetch`] for calls whose answer only matters when it fails.
    pub fn fire(&mut self, what: &'static str, work: impl FnOnce(&Client) -> crate::subsonic::Result<()> + Send + 'static) {
        self.fetch(work, move |s, r| {
            if let Err(e) = r {
                s.toast(trf("{what}: {e}", &[("what", &what), ("e", &e)]));
            }
        });
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.next_toast += 1;
        let until = self.clock + 3.5;
        self.toasts.push(Toast { id: self.next_toast, text: text.into(), until });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn navigate(&mut self, route: Route) {
        self.now_playing = false;
        if self.route == route {
            return;
        }
        if route != Route::Equalizer {
            // AutoEq's list is big; it goes with the page.
            self.eq_browser = None;
        }
        if route != Route::History {
            self.history.entries = None;
            self.history_shown = 200;
        }
        if route != Route::Stats {
            self.device_stats = Load::Idle;
        }
        let old = std::mem::replace(&mut self.route, route);
        self.back.push(old);
        if self.back.len() > 50 {
            self.back.remove(0);
        }
        self.forward.clear();
        self.load_route();
    }

    pub fn go_back(&mut self) {
        if let Some(r) = self.back.pop() {
            let old = std::mem::replace(&mut self.route, r);
            self.forward.push(old);
            self.load_route();
        }
    }

    pub fn go_forward(&mut self) {
        if let Some(r) = self.forward.pop() {
            let old = std::mem::replace(&mut self.route, r);
            self.back.push(old);
            self.load_route();
        }
    }

    pub fn is_starred(&self, id: &str, server: bool) -> bool {
        self.starred.get(id).copied().unwrap_or(server)
    }

    pub fn rating(&self, id: &str, server: u8) -> u8 {
        self.ratings.get(id).copied().unwrap_or(server)
    }

    /// The colour of the cover that plays, when tinting is on.
    pub fn now_tint(&self) -> Option<crate::art::Tint> {
        if !self.settings.accent_from_art {
            return None;
        }
        let song = &self.queue.current_item()?.song;
        self.art.tint(&song.cover_art)
    }
}

/// Rune's `setup`: the waker other threads use.
pub fn setup(s: &mut App, waker: Waker) {
    {
        let bus = s.bus.clone();
        crate::network::watch(move |metered| bus.send(Box::new(move |s: &mut App| s.set_metered(metered))));
    }
    let _ = s.bus.waker.set(waker.clone());
    s.art.set_waker(waker.clone());
    s.search_results.set_waker(waker);
    s.load_addons();
    if s.screen == Screen::Connecting {
        s.connect_saved();
    }
}

/// Rune's `poll`, before every frame: lands answers, toasts and timers.
pub fn poll(s: &mut App, now: f64, tx: &mut Tx) -> bool {
    s.clock = now;
    let mut changed = false;
    while let Ok(job) = s.rx.try_recv() {
        job(s);
        // A job that changed nothing the view shows says so, and the view doesn't run again.
        changed |= !std::mem::take(&mut s.quiet);
    }
    if s.art.land() {
        changed = true;
    }
    if let Some(r) = s.search_results.take() {
        match r {
            Ok(found) => s.found = Some(found),
            Err(e) => s.toast(trf("Search failed: {e}", &[("e", &e)])),
        }
        changed = true;
    }
    if !s.toasts.is_empty() {
        let before = s.toasts.len();
        s.toasts.retain(|t| t.until > now);
        changed |= before != s.toasts.len();
        if let Some(next) = s.toasts.iter().map(|t| t.until).reduce(f64::min) {
            tx.wake_at(next);
        }
    }
    if let Some(due) = s.queue_dirty_at {
        if now >= due {
            s.queue_dirty_at = None;
            s.sync_queue_now();
        } else {
            tx.wake_at(due);
        }
    }
    // The seek bar: a device pixel a step, a few steps a second, no view.
    let a = s.player.anchor;
    if a.playing && a.dur > 0.0 && s.player.scrubbing.is_none() {
        s.paint_bars();
        let px = s.player.bar.width.max(s.player.big_bar.width) as f64 * f64::from(s.scale.get());
        let step = (a.dur / px.max(1.0)).clamp(1.0 / 30.0, 1.0);
        tx.wake_after(std::time::Duration::from_secs_f64(step));
    }
    // The playing song's bars: new heights a few times a second, sprung to by the renderer.
    if let Some(due) = s.wave.tick(s.player.status.playing && !s.reduced_motion.get(), now) {
        tx.wake_at(due);
    }
    if let Some(text) = s.pending_copy.take() {
        tx.copy(text);
    }
    if let Some(url) = s.pending_open.take() {
        let _ = tx.open_url(&url);
    }
    // A folder name being typed is kept when the field loses focus.
    if s.folder_edit.as_ref().is_some_and(|(_, e)| !e.focused) {
        s.commit_folder_rename();
        changed = true;
    }
    if s.palette_poll() {
        changed = true;
    }
    if s.cast_picker.open && s.cast_picker.searching_until > 0.0 {
        if now < s.cast_picker.searching_until {
            tx.wake_at(s.cast_picker.searching_until);
        } else {
            s.cast_picker.searching_until = 0.0;
            changed = true;
        }
    }
    if s.sleep.is_some() {
        let before = s.sleep;
        let label = s.sleep_label();
        if let Some(dt) = s.sleep_tick() {
            tx.wake_after(std::time::Duration::from_secs_f64(dt));
        }
        changed |= s.sleep != before || s.sleep_label() != label;
    }
    // Lyrics follow the song: the line being sung lights up and glides to the middle, and the
    // next frame comes when the next line starts, not every second.
    if s.now_playing && s.show_lyrics {
        let (line, next) = s.lyric_at_now();
        if line != s.lyric_line {
            s.lyric_line = line;
            changed = true;
        }
        let song = s.queue.current_item().map(|i| i.song.id.clone()).unwrap_or_default();
        let synced = s.lyrics.get(&song).and_then(|l| l.ready()).is_some_and(|l| l.as_ref().is_some_and(|l| l.synced && !l.line.is_empty()));
        let target = (song, line.unwrap_or(0));
        if !synced {
            s.lyric_scrolled = None;
        } else if s.lyric_scrolled.as_ref() != Some(&target) {
            // The first reveal after the panel opens jumps; later ones glide.
            if s.lyric_scrolled.is_none() {
                tx.scroll_center_in_instant("lyrics-scroll", format!("lyric-{}", target.1));
            } else {
                tx.scroll_center_in("lyrics-scroll", format!("lyric-{}", target.1));
            }
            s.lyric_scrolled = Some(target);
        }
        if let Some(dt) = next.filter(|_| s.player.anchor.playing) {
            tx.wake_after(std::time::Duration::from_secs_f64(dt.max(0.02)));
        }
    } else {
        s.lyric_scrolled = None;
    }
    s.updates_poll(now, tx);
    s.stats_sync_poll(now, tx);
    s.cloud_poll(now, tx);
    changed |= s.addons_poll(now, tx);
    if !s.media_ready {
        s.media_ready = true;
        s.start_media(None);
    }
    changed
}

impl App {
    /// Starts the system media controls (on Windows they need the window's handle).
    pub fn start_media(&mut self, hwnd: Option<*mut std::ffi::c_void>) {
        if self.media.is_some() || (cfg!(target_os = "windows") && hwnd.is_none()) {
            return;
        }
        let bus = self.bus.clone();
        self.media = Media::new(hwnd, move |cmd| {
            bus.send(Box::new(move |s: &mut App| s.on_media(cmd)));
        });
    }

    fn on_media(&mut self, cmd: MediaCmd) {
        match cmd {
            MediaCmd::Play => self.resume(),
            MediaCmd::Pause => self.pause(),
            MediaCmd::Toggle => self.toggle_play(),
            MediaCmd::Next => self.next(),
            MediaCmd::Previous => self.previous(),
            MediaCmd::Stop => self.pause(),
            MediaCmd::SeekTo(t) => self.seek_to(t),
            MediaCmd::SeekBy(d) => self.seek_to(self.player.position + d),
        }
    }
}
