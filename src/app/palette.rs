//! Quick navigation (⌘K / Ctrl+K): type to jump to a page, a playlist, a server, an action,
//! or an album, artist or song from the library.

use crate::i18n::{tr, trf};
use rune::{Latest, TextEdit};

use super::{App, Route};
use crate::subsonic::{Album, Artist, SearchResult, Song};

pub struct Palette {
    pub input: TextEdit,
    pub selected: usize,
    /// The library's answer for what's typed, from the server.
    pub found: Option<SearchResult>,
    pub query: String,
    pub results: Latest<Result<SearchResult, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    PlayPause,
    Next,
    Previous,
    Shuffle,
    NowPlaying,
    Queue,
    Lyrics,
    SongInfo,
    SaveQueue,
    Sleep(u32),
    SleepOff,
    AddServer,
}

#[derive(Clone, Debug)]
pub enum Item {
    Page(Route, &'static str),
    Playlist(String, String),
    Account(String, String, String),
    Action(Action, &'static str),
    Album(Album),
    Artist(Artist),
    Song(Song),
}

impl Item {
    /// What the row says, and what it says under it.
    pub fn text(&self) -> (String, String) {
        match self {
            Item::Page(_, l) => (tr(*l).to_string(), tr("Go to").into()),
            Item::Playlist(_, n) => (n.clone(), tr("Playlist").into()),
            Item::Account(_, _, l) => (trf("Switch to {label}", &[("label", &l)]), tr("Server").into()),
            Item::Action(_, l) => (tr(*l).to_string(), tr("Action").into()),
            Item::Album(a) => (a.name.clone(), trf("Album · {artist}", &[("artist", &a.artist)])),
            Item::Artist(a) => (a.name.clone(), tr("Artist").into()),
            Item::Song(s) => (s.title.clone(), trf("Song · {artist}", &[("artist", &s.artist_line())])),
        }
    }
}

pub(crate) const PAGES: [(Route, &str); 12] = [
    (Route::Home, "Home"),
    (Route::Albums, "Albums"),
    (Route::Artists, "Artists"),
    (Route::Songs, "Songs"),
    (Route::Genres, "Genres"),
    (Route::Favorites, "Favorites"),
    (Route::History, "History"),
    (Route::Downloads, "Downloads"),
    (Route::Stats, "Statistics"),
    (Route::Settings, "Settings"),
    (Route::Equalizer, "Headphone EQ"),
    (Route::Licenses, "Open-source licenses"),
];

pub(crate) const ACTIONS: [(Action, &str); 15] = [
    (Action::PlayPause, "Play / Pause"),
    (Action::Next, "Next song"),
    (Action::Previous, "Previous song"),
    (Action::Shuffle, "Shuffle on / off"),
    (Action::NowPlaying, "Now Playing"),
    (Action::Queue, "Show / hide the queue"),
    (Action::Lyrics, "Lyrics"),
    (Action::SongInfo, "Info about the song that plays"),
    (Action::SaveQueue, "Save the queue as a playlist"),
    (Action::Sleep(15), "Sleep timer: 15 minutes"),
    (Action::Sleep(30), "Sleep timer: 30 minutes"),
    (Action::Sleep(60), "Sleep timer: 1 hour"),
    (Action::Sleep(0), "Sleep timer: end of this song"),
    (Action::SleepOff, "Sleep timer: off"),
    (Action::AddServer, "Add a server"),
];

/// Every word typed appears in `hay`, ignoring case.
pub(crate) fn matches(hay: &str, words: &[String]) -> bool {
    let hay = hay.to_lowercase();
    words.iter().all(|w| hay.contains(w.as_str()))
}

impl App {
    pub fn open_palette(&mut self) {
        let waker = self.bus.waker.get().cloned();
        let results = Latest::default().debounce(std::time::Duration::from_millis(140));
        if let Some(w) = waker {
            results.set_waker(w);
        }
        self.palette = Some(Palette { input: TextEdit::new(""), selected: 0, found: None, query: String::new(), results });
    }

    pub fn close_palette(&mut self) {
        self.palette = None;
    }

    /// What the palette lists for what's typed: pages, playlists, servers and actions that
    /// match, then the library's albums, artists and songs.
    pub fn palette_items(&self) -> Vec<Item> {
        let Some(p) = &self.palette else { return Vec::new() };
        let words: Vec<String> = p.input.text.split_whitespace().map(str::to_lowercase).collect();
        let mut out = Vec::new();
        // Typed in the language shown, or in English.
        for (r, l) in PAGES {
            if matches(&format!("{} {l}", tr(l)), &words) {
                out.push(Item::Page(r, l));
            }
        }
        if let super::Load::Ready(pls) = &self.playlists {
            for pl in pls.iter().filter(|pl| matches(&pl.name, &words)) {
                out.push(Item::Playlist(pl.id.clone(), pl.name.clone()));
            }
        }
        for a in &self.settings.accounts {
            let current = a.server == self.settings.server && a.user == self.settings.user;
            if !current && !words.is_empty() && matches(&format!("{} switch server {}", tr("Switch server"), a.label()), &words) {
                out.push(Item::Account(a.server.clone(), a.user.clone(), a.label()));
            }
        }
        if !words.is_empty() {
            for (a, l) in ACTIONS {
                if matches(&format!("{} {l}", tr(l)), &words) {
                    out.push(Item::Action(a, l));
                }
            }
        }
        if words.is_empty() {
            out.truncate(10);
        }
        if let Some(f) = &p.found {
            out.extend(f.artists.iter().take(4).cloned().map(Item::Artist));
            out.extend(f.albums.iter().take(6).cloned().map(Item::Album));
            out.extend(f.songs.iter().take(8).cloned().map(Item::Song));
        }
        out
    }

    /// The text changed: ask the server for matching albums, artists and songs.
    pub fn palette_changed(&mut self) {
        let Some(p) = &mut self.palette else { return };
        let q = p.input.text.trim().to_string();
        p.selected = 0;
        if q == p.query {
            return;
        }
        p.query = q.clone();
        if q.chars().count() < 2 {
            p.results.cancel();
            p.found = None;
            return;
        }
        let Some(client) = self.client.clone() else { return };
        if self.sync {
            p.found = client.search(&q, 4, 6, 8).ok();
            return;
        }
        p.results.request(q, move |q| client.search(&q, 4, 6, 8).map_err(|e| e.to_string()));
    }

    /// Lands the server's answer (from `poll`); true when it changed what shows.
    pub fn palette_poll(&mut self) -> bool {
        let Some(p) = &mut self.palette else { return false };
        match p.results.take() {
            Some(r) => {
                p.found = r.ok();
                true
            }
            None => false,
        }
    }

    pub fn palette_move(&mut self, by: i32) {
        let n = self.palette_items().len();
        if let Some(p) = &mut self.palette
            && n > 0 {
                p.selected = (p.selected as i32 + by).rem_euclid(n as i32) as usize;
            }
    }

    /// Does what the row at `index` stands for, and closes the palette.
    pub fn palette_pick(&mut self, index: usize) {
        let Some(item) = self.palette_items().into_iter().nth(index) else { return };
        self.palette = None;
        match item {
            Item::Page(r, _) => self.navigate(r),
            Item::Playlist(id, _) => self.navigate(Route::Playlist(id)),
            Item::Account(server, user, _) => self.switch_account(&server, &user),
            Item::Album(a) => self.navigate(Route::Album(a.id)),
            Item::Artist(a) => self.navigate(Route::Artist(a.id)),
            Item::Song(song) => {
                let label = song.title.clone();
                self.play_songs(vec![song], 0, label, false);
            }
            Item::Action(a, _) => match a {
                Action::PlayPause => self.toggle_play(),
                Action::Next => self.next(),
                Action::Previous => self.previous(),
                Action::Shuffle => self.toggle_shuffle(),
                Action::NowPlaying => self.now_playing = true,
                Action::Queue => {
                    self.show_queue = !self.show_queue;
                    self.settings.show_queue = self.show_queue;
                    self.save_settings();
                }
                Action::Lyrics => {
                    self.now_playing = true;
                    self.show_lyrics = true;
                    if let Some(id) = self.queue.current_item().map(|i| i.song.id.clone()) {
                        self.load_lyrics(&id);
                    }
                }
                Action::SongInfo => self.show_current_song_info(),
                Action::SaveQueue => self.save_queue_as_playlist(),
                Action::Sleep(0) => self.set_sleep(Some(crate::config::SleepAt::EndOfSong)),
                Action::Sleep(m) => self.set_sleep(Some(crate::config::SleepAt::Time(self.clock + m as f64 * 60.0))),
                Action::SleepOff => self.set_sleep(None),
                Action::AddServer => self.add_account(),
            },
        }
    }
}
