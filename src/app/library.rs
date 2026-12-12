//! Reaching the server and loading (and changing) the library.

use super::{App, ArtistPage, Load, Route, Screen};
use crate::config::{self, ListSort, SongSort};
use crate::i18n::{tr, trf};
use crate::subsonic::{AlbumListKind, Client, Credentials, Song, StarKind};

const ALBUM_PAGE: u32 = 120;
const SONG_PAGE: u32 = 300;
const CACHE_PAGES: usize = 48;

fn bound<T>(map: &mut std::collections::HashMap<String, T>, keep: &str) {
    if map.len() > CACHE_PAGES {
        let drop: Vec<String> = map.keys().filter(|k| k.as_str() != keep).take(map.len() - CACHE_PAGES).cloned().collect();
        for k in drop {
            map.remove(&k);
        }
    }
}

impl App {
    /// Reads the saved token and reaches the server, at launch.
    pub fn connect_saved(&mut self) {
        let settings = self.settings.clone();
        let env = (std::env::var("TONEARM_SERVER"), std::env::var("TONEARM_USER"), std::env::var("TONEARM_PASS"));
        let bus = self.bus.clone();
        let sync = self.sync;
        let work = move || {
            let creds = match env {
                (Ok(server), Ok(user), Ok(pass)) => Some(Credentials::from_password(&server, &user, &pass)),
                _ => config::load_credentials(&settings),
            };
            let Some(creds) = creds else { return Err(tr("Sign in to your server").to_string()) };
            let client = Client::new(creds);
            let name = client.ping().map_err(|e| e.to_string());
            Ok((client, name))
        };
        let done = |s: &mut App, r: Result<(Client, Result<String, String>), String>| match r {
            Ok((client, Ok(name))) => s.connected(client, name),
            // The server is out of reach, but there's music on disk: play that.
            Ok((client, Err(e))) if !s.offline.is_empty() && e.starts_with("Can't reach") => {
                s.client = Some(client);
                s.offline_mode = true;
                s.screen = Screen::Main;
                s.route = Route::Downloads;
                s.toast(tr("Can't reach the server: playing your downloads"));
            }
            Ok((_, Err(e))) | Err(e) => {
                s.screen = Screen::Login;
                s.login.error = Some(e);
            }
        };
        if sync {
            let r = work();
            done(self, r);
        } else {
            std::thread::spawn(move || {
                let r = work();
                bus.send(Box::new(move |s: &mut App| done(s, r)));
            });
        }
    }

    pub fn sign_in(&mut self) {
        if self.login.busy {
            return;
        }
        let server = self.login.server.text.trim().to_string();
        let user = self.login.user.text.trim().to_string();
        let pass = self.login.password.text.clone();
        if server.is_empty() || user.is_empty() {
            self.login.error = Some(tr("Enter your server's address and your username").into());
            return;
        }
        self.login.busy = true;
        self.login.error = None;
        let mut settings = self.settings.clone();
        let bus = self.bus.clone();
        std::thread::spawn(move || {
            let creds = Credentials::from_password(&server, &user, &pass);
            let client = Client::new(creds.clone());
            let r = client.ping().and_then(|name| {
                config::store_credentials(&creds, &mut settings).map_err(|e| crate::subsonic::Error::Parse(format!("can't save the sign-in: {e}")))?;
                Ok(name)
            });
            bus.send(Box::new(move |s: &mut App| {
                s.login.busy = false;
                match r {
                    Ok(name) => {
                        if s.login.adding {
                            if s.settings.sync_queue {
                                s.sync_queue_blocking();
                            }
                            s.reset_library();
                        }
                        s.settings = settings;
                        s.save_settings();
                        s.login.password.clear();
                        s.connected(client, name);
                    }
                    Err(e) => s.login.error = Some(e.to_string()),
                }
            }));
        });
    }

    fn connected(&mut self, client: Client, name: String) {
        self.client = Some(client);
        let (server, user) = (self.settings.server.clone(), self.settings.user.clone());
        if let Some(a) = self.settings.accounts.iter_mut().find(|a| a.server == server && a.user == user)
            && a.name != name {
                a.name = name.clone();
                self.save_settings();
            }
        self.art.set_account(&self.settings.tag());
        self.offline.set_account(&self.settings.tag());
        self.history.set_account(&self.settings.tag());
        self.finish_listen();
        self.listens.set_account(&self.settings.tag(), self.history.file());
        self.reset_integrations();
        self.folder_edit = None;
        self.device_stats = Load::Idle;
        self.stats_sync_account_changed();
        self.lyric_search.set_account(&self.settings.tag());
        self.offline_mode = false;
        self.resume_downloads();
        self.login.adding = false;
        self.server_name = name;
        self.screen = Screen::Main;
        self.art.retry_failed();
        self.load_route();
        self.load_playlists();
        self.start_lyric_index();
        if self.settings.sync_queue && self.queue.is_empty() {
            self.fetch(|c| c.play_queue(), |s, r| {
                if let Ok(q) = r
                    && !q.songs.is_empty() && s.queue.is_empty() {
                        let at = q.position as f64 / 1000.0;
                        s.queue.restore(q.songs, q.current.as_deref());
                        s.cue_current(at);
                    }
            });
        }
    }

    /// Signs out of the server in use: on to another signed-in one, or to the sign-in card.
    pub fn sign_out(&mut self) {
        config::forget_credentials(&mut self.settings);
        self.reset_library();
        match self.settings.accounts.first().cloned() {
            Some(next) => {
                self.settings.server = next.server;
                self.settings.user = next.user;
                self.save_settings();
                self.screen = Screen::Connecting;
                self.connect_saved();
            }
            None => {
                self.settings.server.clear();
                self.save_settings();
                self.screen = Screen::Login;
            }
        }
    }

    /// Plays from and browses another signed-in server.
    pub fn switch_account(&mut self, server: &str, user: &str) {
        if self.settings.server == server && self.settings.user == user {
            return;
        }
        if self.settings.sync_queue {
            self.sync_queue_blocking();
        }
        self.reset_library();
        self.settings.server = server.to_string();
        self.settings.user = user.to_string();
        self.save_settings();
        self.screen = Screen::Connecting;
        self.connect_saved();
    }

    /// The sign-in card for one more server; Cancel returns to this one.
    pub fn add_account(&mut self) {
        self.login.adding = true;
        self.login.error = None;
        self.login.server.clear();
        self.login.user.clear();
        self.login.password.clear();
        self.screen = Screen::Login;
    }

    pub fn cancel_add_account(&mut self) {
        self.login.adding = false;
        self.screen = Screen::Main;
    }

    /// Forgets everything shown from the server: before signing out or switching.
    fn reset_library(&mut self) {
        self.stop_cast(false);
        self.engine.stop();
        self.lyric_search.halt();
        self.client = None;
        self.server_name.clear();
        self.queue.clear();
        self.home = Default::default();
        self.albums = Default::default();
        self.songs = Default::default();
        self.artists = Load::Idle;
        self.genres = Load::Idle;
        self.playlists = Load::Idle;
        self.favorites = Load::Idle;
        self.album_pages.clear();
        self.artist_pages.clear();
        self.playlist_pages.clear();
        self.genre_pages.clear();
        self.starred.clear();
        self.ratings.clear();
        self.art.clear();
        self.route = Route::Home;
        self.back.clear();
        self.forward.clear();
        self.now_playing = false;
        self.player.status = Default::default();
        self.player.position = 0.0;
    }

    /// Fetches what the page shown needs, when it isn't here.
    pub fn load_route(&mut self) {
        self.lyrics_follow_route();
        match self.route.clone() {
            Route::Home => self.load_home(false),
            Route::Albums => {
                if self.albums.items.is_empty() && !self.albums.loading {
                    self.load_more_albums();
                }
            }
            Route::Songs => {
                if self.songs.items.is_empty() && !self.songs.loading {
                    self.load_more_songs();
                }
            }
            Route::Artists => {
                if self.artists.is_idle() || matches!(self.artists, Load::Failed(_)) {
                    self.artists = Load::Loading;
                    self.fetch(|c| c.artists(), |s, r| s.artists = r.map_or_else(Load::Failed, Load::Ready));
                }
            }
            Route::Genres => {
                if self.genres.is_idle() {
                    self.genres = Load::Loading;
                    self.fetch(
                        |c| c.genres(),
                        |s, r| {
                            s.genres = r.map_or_else(Load::Failed, |mut g| {
                                g.sort_by(|a, b| b.album_count.cmp(&a.album_count));
                                Load::Ready(g)
                            })
                        },
                    );
                }
            }
            Route::Favorites => self.load_favorites(),
            Route::Album(id) => self.load_album(&id),
            Route::Artist(id) => self.load_artist(&id),
            // A smart playlist's songs change with the library: fetched afresh each visit.
            Route::Playlist(id) => {
                self.playlist_find_for(&id);
                let smart = self.playlist_is_smart(&id);
                self.load_playlist(&id, smart)
            }
            Route::Genre(g) => {
                if !self.genre_pages.contains_key(&g) {
                    self.genre_pages.insert(g.clone(), Load::Loading);
                    let key = g.clone();
                    self.fetch(move |c| c.albums_by_genre(&g, 200, 0), move |s, r| {
                        s.genre_pages.insert(key, r.map_or_else(Load::Failed, Load::Ready));
                    });
                }
            }
            Route::Stats => {
                self.load_stats(false);
                self.load_device_stats();
                self.stats_sync_if_stale();
                self.load_recaps();
            }
            Route::History => self.load_history(),
            Route::Settings => self.load_recaps(),
            Route::Search | Route::Licenses | Route::Downloads => {}
            Route::Addon(id) => self.open_addon_page(&id),
            Route::Equalizer => self.ensure_eq_browser(),
        }
    }

    pub fn load_home(&mut self, refresh: bool) {
        use AlbumListKind as K;
        let lists = [(K::Recent, 0), (K::Newest, 1), (K::Frequent, 2), (K::Random, 3), (K::Starred, 4)];
        for (kind, slot) in lists {
            let target = match slot {
                0 => &mut self.home.recent,
                1 => &mut self.home.newest,
                2 => &mut self.home.frequent,
                3 => &mut self.home.random,
                _ => &mut self.home.starred,
            };
            if !refresh && !target.is_idle() {
                continue;
            }
            if target.is_idle() {
                *target = Load::Loading;
            }
            self.fetch(move |c| c.album_list(kind, 24, 0), move |s, r| {
                let v = r.map_or_else(Load::Failed, Load::Ready);
                match slot {
                    0 => s.home.recent = v,
                    1 => s.home.newest = v,
                    2 => s.home.frequent = v,
                    3 => s.home.random = v,
                    _ => s.home.starred = v,
                }
            });
        }
    }

    pub fn set_album_sort(&mut self, kind: AlbumListKind) {
        if self.album_sort == kind {
            return;
        }
        self.album_sort = kind;
        let generation = self.albums.generation + 1;
        self.albums = super::Paged { generation, ..Default::default() };
        self.load_more_albums();
    }

    pub fn load_more_albums(&mut self) {
        if self.albums.loading || self.albums.done {
            return;
        }
        self.albums.loading = true;
        let (kind, offset, generation) = (self.album_sort, self.albums.items.len() as u32, self.albums.generation);
        self.fetch(move |c| c.album_list(kind, ALBUM_PAGE, offset), move |s, r| {
            if s.albums.generation != generation {
                return;
            }
            s.albums.loading = false;
            match r {
                Ok(page) => {
                    s.albums.done = (page.len() as u32) < ALBUM_PAGE || kind == AlbumListKind::Random;
                    s.albums.items.extend(page);
                }
                Err(e) => s.albums.error = Some(e),
            }
        });
    }

    pub fn load_more_songs(&mut self) {
        if self.songs.loading || self.songs.done {
            return;
        }
        self.songs.loading = true;
        let offset = self.songs.items.len() as u32;
        self.fetch(move |c| c.songs_page(offset, SONG_PAGE), move |s, r| {
            s.songs.loading = false;
            match r {
                Ok(page) => {
                    s.songs.done = (page.len() as u32) < SONG_PAGE;
                    s.songs.items.extend(page);
                }
                Err(e) => s.songs.error = Some(e),
            }
        });
    }

    pub fn load_favorites(&mut self) {
        if matches!(self.favorites, Load::Loading) {
            return;
        }
        if self.favorites.is_idle() {
            self.favorites = Load::Loading;
        }
        self.fetch(|c| c.starred(), |s, r| s.favorites = r.map_or_else(Load::Failed, Load::Ready));
    }

    pub fn load_album(&mut self, id: &str) {
        if matches!(self.album_pages.get(id), Some(Load::Ready(_) | Load::Loading)) {
            return;
        }
        self.album_pages.insert(id.to_string(), Load::Loading);
        bound(&mut self.album_pages, id);
        let key = id.to_string();
        let id = id.to_string();
        self.fetch(move |c| c.album(&id), move |s, r| {
            s.album_pages.insert(key, r.map_or_else(Load::Failed, Load::Ready));
        });
    }

    pub fn load_artist(&mut self, id: &str) {
        if matches!(self.artist_pages.get(id), Some(Load::Ready(_) | Load::Loading)) {
            return;
        }
        self.artist_pages.insert(id.to_string(), Load::Loading);
        bound(&mut self.artist_pages, id);
        let key = id.to_string();
        let id = id.to_string();
        self.fetch(
            move |c| {
                let mut artist = c.artist(&id)?;
                artist.albums.sort_by(|a, b| b.year.cmp(&a.year));
                let mut top = c.top_songs(&artist.name, 10).unwrap_or_default();
                let top_is_popular = !top.is_empty();
                if top.is_empty() {
                    // No play data from outside: the most played of their own songs instead.
                    for album in artist.albums.iter().take(6) {
                        top.extend(c.album(&album.id).map(|a| a.songs).unwrap_or_default());
                    }
                    top.sort_by(|a, b| b.play_count.cmp(&a.play_count).then(b.year.cmp(&a.year)));
                    top.truncate(20);
                }
                let info = c.artist_info(&id).unwrap_or_default();
                Ok(ArtistPage { artist, top, top_is_popular, info })
            },
            move |s, r| {
                s.artist_pages.insert(key, r.map_or_else(Load::Failed, Load::Ready));
            },
        );
    }

    pub fn load_playlist(&mut self, id: &str, refresh: bool) {
        if !refresh && matches!(self.playlist_pages.get(id), Some(Load::Ready(_) | Load::Loading)) {
            return;
        }
        if !self.playlist_pages.contains_key(id) {
            self.playlist_pages.insert(id.to_string(), Load::Loading);
        }
        bound(&mut self.playlist_pages, id);
        let key = id.to_string();
        let id = id.to_string();
        self.fetch(move |c| c.playlist(&id), move |s, r| {
            s.playlist_pages.insert(key.clone(), r.map_or_else(Load::Failed, Load::Ready));
            s.sort_playlist(&key);
        });
    }

    /// The playlist, as its page or the list knows it.
    fn playlist_info(&self, id: &str) -> Option<&crate::subsonic::Playlist> {
        self.playlist_pages.get(id).and_then(Load::ready).or_else(|| self.playlists.ready()?.iter().find(|p| p.id == id))
    }

    pub fn playlist_is_smart(&self, id: &str) -> bool {
        self.playlist_info(id).is_some_and(|p| p.is_smart(&self.settings.user))
    }

    /// Songs can be added to, removed from and moved in the playlist `id`.
    pub fn playlist_editable(&self, id: &str) -> bool {
        self.playlist_info(id).is_none_or(|p| p.editable(&self.settings.user))
    }

    /// How the playlist `id` shows its songs.
    pub fn playlist_sort(&self, id: &str) -> ListSort {
        self.settings.playlist_sort.get(id).copied().unwrap_or_default()
    }

    /// Shows the playlist `id` sorted (or in its own order), and remembers it for next time.
    pub fn set_playlist_sort(&mut self, id: &str, sort: ListSort) {
        if sort.is_manual() {
            self.settings.playlist_sort.remove(id);
        } else {
            self.settings.playlist_sort.insert(id.to_string(), sort);
        }
        self.save_settings();
        self.sort_playlist(id);
    }

    /// Orders the loaded playlist `id` as its view sort says, and shows only the songs its
    /// search finds.
    pub fn sort_playlist(&mut self, id: &str) {
        let sort = self.playlist_sort(id);
        let query = self.playlist_query(id).to_string();
        let ratings = &self.ratings;
        if let Some(Load::Ready(p)) = self.playlist_pages.get_mut(id) {
            p.view = playlist_view(&p.songs, sort, &query, |s| ratings.get(&s.id).copied().unwrap_or(s.user_rating));
        }
    }

    /// What the search field on the playlist `id`'s page looks for (empty for all its songs).
    pub fn playlist_query(&self, id: &str) -> &str {
        if self.playlist_find_id == id { self.playlist_find.text.trim() } else { "" }
    }

    /// The search field on a playlist's page changed.
    pub fn playlist_find_changed(&mut self) {
        let id = self.playlist_find_id.clone();
        self.sort_playlist(&id);
    }

    /// Empties the search field on a playlist's page.
    pub fn clear_playlist_find(&mut self) {
        self.playlist_find = rune::TextEdit::new("");
        self.playlist_find_changed();
    }

    /// The search field belongs to the playlist `id` now: another playlist's search ends.
    fn playlist_find_for(&mut self, id: &str) {
        if self.playlist_find_id != id {
            let old = std::mem::replace(&mut self.playlist_find_id, id.to_string());
            self.playlist_find = rune::TextEdit::new("");
            self.sort_playlist(&old);
        }
    }

    /// The playlist `id`'s songs can be dragged into a new order: it's the user's, and the
    /// view shows all of them, in its own order.
    pub fn playlist_reorderable(&self, id: &str) -> bool {
        self.playlist_sort(id).is_manual() && self.playlist_editable(id) && self.playlist_query(id).is_empty()
    }

    pub fn load_playlists(&mut self) {
        if self.playlists.is_idle() {
            self.playlists = Load::Loading;
        }
        self.fetch(|c| c.playlists(), |s, r| {
            if let Ok(mut lists) = r {
                lists.sort_by_key(|p| p.name.to_lowercase());
                s.playlists = Load::Ready(lists);
            } else if let Err(e) = r {
                s.playlists = Load::Failed(e);
            }
        });
    }

    pub fn refresh(&mut self) {
        match self.route.clone() {
            Route::Home => self.load_home(true),
            Route::Albums => {
                self.albums = super::Paged { generation: self.albums.generation + 1, ..Default::default() };
                self.load_more_albums();
            }
            Route::Songs => {
                self.songs = Default::default();
                self.load_more_songs();
            }
            Route::Artists => {
                self.artists = Load::Idle;
                self.load_route();
            }
            Route::Favorites => self.load_favorites(),
            Route::History => {
                self.history.entries = None;
                self.load_history();
            }
            Route::Album(id) => {
                self.album_pages.remove(&id);
                self.load_album(&id);
            }
            Route::Artist(id) => {
                self.artist_pages.remove(&id);
                self.load_artist(&id);
            }
            Route::Playlist(id) => self.load_playlist(&id, true),
            Route::Genre(g) => {
                self.genre_pages.remove(&g);
                self.load_route();
            }
            Route::Genres => {
                self.genres = Load::Idle;
                self.load_route();
            }
            Route::Stats => {
                self.load_stats(true);
                self.load_device_stats();
            }
            Route::Search | Route::Settings | Route::Licenses | Route::Downloads | Route::Equalizer => {}
            Route::Addon(id) => self.open_addon_page(&id),
        }
        self.load_playlists();
    }

    /// Stars or unstars; the change shows at once and rolls back if the server refuses.
    pub fn toggle_star(&mut self, kind: StarKind, id: &str, current: bool) {
        let want = !current;
        self.starred.insert(id.to_string(), want);
        let (key, id) = (id.to_string(), id.to_string());
        self.fetch(move |c| c.set_starred(kind, &id, want), move |s, r| match r {
            Ok(()) => {
                s.home.starred = Load::Idle;
                if matches!(s.favorites, Load::Ready(_)) {
                    s.load_favorites();
                }
            }
            Err(e) => {
                s.starred.insert(key, current);
                s.toast(trf("Couldn't update favorites: {e}", &[("e", &e)]));
            }
        });
    }

    pub fn set_rating(&mut self, id: &str, rating: u8) {
        let before = self.ratings.get(id).copied();
        self.ratings.insert(id.to_string(), rating);
        let (key, id) = (id.to_string(), id.to_string());
        self.fetch(move |c| c.set_rating(&id, rating), move |s, r| {
            if let Err(e) = r {
                match before {
                    Some(b) => s.ratings.insert(key, b),
                    None => s.ratings.remove(&key),
                };
                s.toast(trf("Couldn't rate: {e}", &[("e", &e)]));
            }
        });
    }

    /// Adds songs to a playlist, asking first when it has some of them already.
    pub fn add_to_playlist(&mut self, playlist: &str, songs: Vec<Song>) {
        if songs.is_empty() {
            return;
        }
        let name = self.playlists.ready().and_then(|l| l.iter().find(|p| p.id == playlist)).map(|p| p.name.clone()).unwrap_or_default();
        let ids: Vec<String> = songs.iter().map(|s| s.id.clone()).collect();
        let (id, key) = (playlist.to_string(), playlist.to_string());
        // What the playlist holds now, from the server: the page here may be old or not loaded.
        self.fetch(move |c| c.playlist(&id), move |s, r| {
            let have: Vec<String> = r.map(|p| p.songs.into_iter().map(|x| x.id).collect()).unwrap_or_default();
            let (fresh, dupes) = super::dialogs::split_new(&have, &ids);
            if dupes == 0 {
                s.add_ids_to_playlist(&key, name, ids);
            } else {
                s.ask_about_duplicates(&key, &name, &songs, fresh);
            }
        });
    }

    /// Adds without asking.
    pub fn add_ids_to_playlist(&mut self, playlist: &str, name: String, ids: Vec<String>) {
        let n = ids.len();
        let id = playlist.to_string();
        self.fetch(move |c| c.add_to_playlist(&id, &ids), move |s, r| match r {
            Ok(()) => {
                s.toast(if n == 1 { trf("Added to {name}", &[("name", &name)]) } else { trf("Added {n} songs to {name}", &[("n", &n), ("name", &name)]) });
                s.load_playlists();
                if let Some(pid) = s.playlist_pages.keys().find(|k| s.playlists.ready().is_some_and(|l| l.iter().any(|p| &p.id == *k && p.name == name))).cloned() {
                    s.load_playlist(&pid, true);
                }
            }
            Err(e) => s.toast(trf("Couldn't add to {name}: {e}", &[("name", &name), ("e", &e)])),
        });
    }

    pub fn new_playlist(&mut self, songs: Vec<Song>) {
        let base = tr("New Playlist");
        let taken: Vec<String> = self.playlists.ready().map(|l| l.iter().map(|p| p.name.clone()).collect()).unwrap_or_default();
        let name = (1..).map(|i| if i == 1 { base.to_string() } else { format!("{base} {i}") }).find(|n| !taken.contains(n)).unwrap_or_default();
        let ids: Vec<String> = songs.into_iter().map(|s| s.id).collect();
        self.fetch(move |c| c.create_playlist(&name, &ids), |s, r| match r {
            Ok(p) => {
                if let Some(folder) = s.pending_folder.take() {
                    s.move_to_folder(&p.id, Some(&folder));
                }
                s.load_playlists();
                let id = p.id.clone();
                s.renaming = Some((id.clone(), rune::TextEdit::new(&p.name)));
                if let Some(e) = s.renaming.as_mut() {
                    e.1.focused = true;
                }
                s.navigate(Route::Playlist(id));
            }
            Err(e) => {
                s.pending_folder = None;
                s.toast(trf("Couldn't create the playlist: {e}", &[("e", &e)]));
            }
        });
    }

    pub fn commit_rename(&mut self) {
        let Some((id, edit)) = self.renaming.take() else { return };
        let name = edit.text.trim().to_string();
        if name.is_empty() {
            return;
        }
        if let Some(Load::Ready(p)) = self.playlist_pages.get_mut(&id) {
            p.name = name.clone();
        }
        if let Load::Ready(list) = &mut self.playlists
            && let Some(p) = list.iter_mut().find(|p| p.id == id) {
                p.name = name.clone();
            }
        self.fetch(move |c| c.rename_playlist(&id, &name), |s, r| {
            if let Err(e) = r {
                s.toast(trf("Couldn't rename: {e}", &[("e", &e)]));
            }
            s.load_playlists();
        });
    }

    pub fn delete_playlist(&mut self, id: &str) {
        let key = id.to_string();
        let id = id.to_string();
        self.fetch(move |c| c.delete_playlist(&id), move |s, r| match r {
            Ok(()) => {
                s.playlist_pages.remove(&key);
                if s.route == Route::Playlist(key.clone()) {
                    s.route = Route::Home;
                    s.back.retain(|r| *r != Route::Playlist(key.clone()));
                }
                s.toast(tr("Playlist deleted"));
                s.load_playlists();
            }
            Err(e) => s.toast(trf("Couldn't delete the playlist: {e}", &[("e", &e)])),
        });
    }

    /// Takes out every song that's in the playlist more than once, keeping its first place.
    pub fn remove_duplicates(&mut self, playlist: &str) {
        let (id, key) = (playlist.to_string(), playlist.to_string());
        self.fetch(
            move |c| {
                let ids: Vec<String> = c.playlist(&id)?.songs.into_iter().map(|s| s.id).collect();
                let twice = super::dialogs::duplicate_indexes(&ids);
                if !twice.is_empty() {
                    c.remove_from_playlist(&id, &twice)?;
                }
                Ok(twice.len())
            },
            move |s, r| match r {
                Ok(0) => s.toast(tr("No song is in this playlist twice")),
                Ok(n) => {
                    s.toast(if n == 1 { tr("Removed 1 duplicate").to_string() } else { trf("Removed {n} duplicates", &[("n", &n)]) });
                    s.load_playlists();
                    s.load_playlist(&key, true);
                }
                Err(e) => s.toast(trf("Couldn't remove the duplicates: {e}", &[("e", &e)])),
            },
        );
    }

    /// A playlist of what's in the queue, in its order, opened to be named.
    pub fn save_queue_as_playlist(&mut self) {
        let songs: Vec<Song> = self.queue.items().iter().map(|i| i.song.clone()).collect();
        if !songs.is_empty() {
            self.new_playlist(songs);
        }
    }

    pub fn remove_from_playlist(&mut self, playlist: &str, index: usize) {
        if let Some(Load::Ready(p)) = self.playlist_pages.get_mut(playlist)
            && index < p.songs.len() {
                p.songs.remove(index);
            }
        self.sort_playlist(playlist);
        let id = playlist.to_string();
        let key = id.clone();
        self.fetch(move |c| c.remove_from_playlist(&id, &[index]), move |s, r| {
            if let Err(e) = r {
                s.toast(trf("Couldn't remove: {e}", &[("e", &e)]));
            }
            s.load_playlist(&key, true);
            s.load_playlists();
        });
    }

    /// Makes a public link to `id` (a song, an album or a playlist), copies it, and says so.
    pub fn share(&mut self, id: &str, what: &str) {
        let (id, desc) = (id.to_string(), what.to_string());
        self.toast(trf("Making a link to {what}…", &[("what", &what)]));
        self.fetch(move |c| c.create_share(&id, &desc, None), |s, r| match r {
            Ok(url) => {
                s.pending_copy = Some(url);
                s.toast(tr("Link copied: anyone with it can listen"));
            }
            Err(e) if e.to_lowercase().contains("shar") || e.to_lowercase().contains("not implemented") || e.contains("disabled") => {
                s.toast(tr("Sharing is off on this server (Navidrome: ND_ENABLESHARING=true)"))
            }
            Err(e) => s.toast(trf("Couldn't make a link: {e}", &[("e", &e)])),
        });
    }

    pub fn start_scan(&mut self) {
        self.scan = Some(tr("Scanning…").into());
        self.fetch(|c| c.start_scan(), |s, r| match r {
            Ok(_) => s.poll_scan(),
            Err(e) => {
                s.scan = None;
                s.toast(trf("Couldn't start a scan: {e}", &[("e", &e)]));
            }
        });
    }

    fn poll_scan(&mut self) {
        self.fetch(
            |c| {
                std::thread::sleep(std::time::Duration::from_millis(1500));
                c.scan_status()
            },
            |s, r| match r {
                Ok(st) if st.scanning => {
                    s.scan = Some(trf("Scanning… {count} files", &[("count", &st.count)]));
                    s.poll_scan();
                }
                Ok(st) => {
                    s.scan = None;
                    s.toast(trf("Library scanned: {count} files", &[("count", &st.count)]));
                    s.refresh();
                }
                Err(e) => {
                    s.scan = None;
                    s.toast(trf("Scan status: {e}", &[("e", &e)]));
                }
            },
        );
    }

    /// The search field changed: ask again, debounced, newest answer wins.
    pub fn search_changed(&mut self) {
        let q = self.search.text.trim().to_string();
        if q == self.search_query {
            return;
        }
        self.search_query = q.clone();
        if q.is_empty() {
            self.search_results.cancel();
            self.found = None;
            if self.route == Route::Search {
                self.go_back();
            }
            return;
        }
        if self.route != Route::Search {
            self.navigate(Route::Search);
        }
        let Some(client) = self.client.clone() else { return };
        let lyrics = self.lyric_search.searchable(self.settings.lyric_search);
        let playlists = self.playlists.ready().cloned().unwrap_or_default();
        let search = move |q: &str| -> Result<crate::subsonic::SearchResult, String> {
            let mut found = client.search(q, 8, 18, 40).map_err(|e| e.to_string())?;
            found.playlists = matching_playlists(&playlists, q);
            if let Some(index) = lyrics {
                // Songs the server found by their title come first, and only there.
                let skip: std::collections::HashSet<&str> = found.songs.iter().map(|s| s.id.as_str()).collect();
                found.lyric_hits = index.search(q, 40, &skip);
            }
            Ok(found)
        };
        if self.sync {
            self.found = search(&q).ok();
            return;
        }
        self.search_results.request(q, move |q| search(&q));
    }

    pub fn load_lyrics(&mut self, song_id: &str) {
        if self.lyrics.contains_key(song_id) {
            return;
        }
        self.lyrics.insert(song_id.to_string(), Load::Loading);
        let (key, id) = (song_id.to_string(), song_id.to_string());
        // Asked of LRCLIB when the server has none, if that's on.
        let fallback = self.settings.lrclib.then(|| self.queue.items().iter().find(|i| i.song.id == song_id).map(|i| i.song.clone())).flatten();
        self.fetch(
            move |c| {
                let found = c.lyrics(&id)?;
                Ok(found.or_else(|| fallback.as_ref().and_then(crate::lrclib::lookup)))
            },
            move |s, r| {
                s.lyrics.insert(key, Load::Ready(r.ok().flatten()));
            },
        );
    }
}

/// The playlists whose name has every word of `q`, in the order they're listed.
pub fn matching_playlists(playlists: &[crate::subsonic::Playlist], q: &str) -> Vec<crate::subsonic::Playlist> {
    let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
    if words.is_empty() {
        return Vec::new();
    }
    playlists.iter().filter(|p| super::palette::matches(&p.name, &words)).take(24).cloned().collect()
}

/// The order songs show in under `sort`: indexes into `songs`. Ties keep the playlist's order;
/// the natural direction puts the newest, most played and best rated first.
/// The songs of a playlist that show (indexes into `songs`, in the order they show): sorted as
/// `sort` says, and only those with every word of `query` in their title, artists or album.
/// `None` when that's all of them, in the playlist's own order.
fn playlist_view(songs: &[Song], sort: ListSort, query: &str, rating: impl Fn(&Song) -> u8) -> Option<Vec<usize>> {
    let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
    let view = (!sort.is_manual()).then(|| view_order(songs, sort, rating));
    if words.is_empty() {
        return view;
    }
    let all = view.unwrap_or_else(|| (0..songs.len()).collect());
    Some(all.into_iter().filter(|&i| super::palette::matches(&format!("{} {} {}", songs[i].title, songs[i].artist_line(), songs[i].album), &words)).collect())
}

pub fn view_order(songs: &[Song], sort: ListSort, rating: impl Fn(&Song) -> u8) -> Vec<usize> {
    let mut order: Vec<usize> = (0..songs.len()).collect();
    let lower = |s: &str| s.to_lowercase();
    let album_pos = |s: &Song| (s.disc_number, s.track);
    match sort.by {
        SongSort::Manual => {}
        SongSort::Title => order.sort_by_cached_key(|&i| lower(&songs[i].title)),
        SongSort::Artist => order.sort_by_cached_key(|&i| {
            let s = &songs[i];
            (lower(s.artist_line()), lower(&s.album), album_pos(s))
        }),
        SongSort::Album => order.sort_by_cached_key(|&i| {
            let s = &songs[i];
            (lower(&s.album), album_pos(s))
        }),
        SongSort::Duration => order.sort_by_key(|&i| songs[i].duration),
        SongSort::Year => order.sort_by_cached_key(|&i| {
            let s = &songs[i];
            (s.year, lower(&s.album), album_pos(s))
        }),
        SongSort::Added => order.sort_by(|&a, &b| songs[b].created.cmp(&songs[a].created)),
        SongSort::Plays => order.sort_by(|&a, &b| songs[b].play_count.cmp(&songs[a].play_count)),
        SongSort::Rating => order.sort_by(|&a, &b| rating(&songs[b]).cmp(&rating(&songs[a]))),
    }
    if sort.reverse {
        order.reverse();
    }
    order
}

#[cfg(test)]
mod sort_tests {
    use super::*;

    fn song(title: &str, artist: &str, duration: u32, plays: u64) -> Song {
        Song { id: title.into(), title: title.into(), artist: artist.into(), duration, play_count: plays, ..Default::default() }
    }

    #[test]
    fn sorts_the_view_only() {
        let songs = [song("b", "Zed", 200, 1), song("A", "amy", 100, 9), song("c", "Bob", 300, 9)];
        let by = |by, reverse| view_order(&songs, ListSort { by, reverse }, |s| s.user_rating);
        assert_eq!(by(SongSort::Manual, false), [0, 1, 2]);
        assert_eq!(by(SongSort::Manual, true), [2, 1, 0]);
        assert_eq!(by(SongSort::Title, false), [1, 0, 2]);
        assert_eq!(by(SongSort::Artist, false), [1, 2, 0]);
        assert_eq!(by(SongSort::Duration, true), [2, 0, 1]);
        // Ties keep the playlist's order.
        assert_eq!(by(SongSort::Plays, false), [1, 2, 0]);
    }

    #[test]
    fn searches_inside_a_playlist() {
        let mut songs = vec![song("Blue in Green", "Miles Davis", 200, 1), song("So What", "Miles Davis", 100, 9), song("Naima", "John Coltrane", 300, 3)];
        songs[2].album = "Giant Steps".into();
        let view = |sort: SongSort, q: &str| playlist_view(&songs, ListSort { by: sort, reverse: false }, q, |s| s.user_rating);
        assert_eq!(view(SongSort::Manual, ""), None);
        assert_eq!(view(SongSort::Manual, "  "), None);
        assert_eq!(view(SongSort::Manual, "miles"), Some(vec![0, 1]));
        // Every word, anywhere in title, artists or album; sorted as the view says.
        assert_eq!(view(SongSort::Plays, "MILES what"), Some(vec![1]));
        assert_eq!(view(SongSort::Title, "miles"), Some(vec![0, 1]));
        assert_eq!(view(SongSort::Plays, "davis"), Some(vec![1, 0]));
        assert_eq!(view(SongSort::Manual, "giant"), Some(vec![2]));
        assert_eq!(view(SongSort::Manual, "polka"), Some(vec![]));

        let pl = crate::subsonic::Playlist { songs: songs.clone(), view: view(SongSort::Plays, "davis"), ..Default::default() };
        assert_eq!(pl.shown_count(), 2);
        assert_eq!(pl.shown(0).map(|s| s.title.as_str()), Some("So What"));
        assert_eq!(pl.original_index(1), 0);
        assert!(pl.shown(2).is_none());
        assert_eq!(pl.shown_songs().len(), 2);
    }

    #[test]
    fn finds_playlists_by_name() {
        let pl = |id: &str, name: &str| crate::subsonic::Playlist { id: id.into(), name: name.into(), ..Default::default() };
        let all = [pl("1", "Road Trip 2026"), pl("2", "Morning Jazz"), pl("3", "Jazz for the road")];
        let names = |q: &str| matching_playlists(&all, q).into_iter().map(|p| p.id).collect::<Vec<_>>();
        assert_eq!(names("road"), ["1", "3"]);
        assert_eq!(names("JAZZ road"), ["3"]);
        assert_eq!(names("trip jazz"), Vec::<String>::new());
        assert_eq!(names("  "), Vec::<String>::new());
    }
}
