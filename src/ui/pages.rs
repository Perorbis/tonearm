//! The library's pages: Home, Albums, Artists, Songs, Genres, Favorites and Search.

use std::borrow::Cow;

use rune::{Color, Cursor, El, GrowthSpec, PopupItem, PopupMenu, Tx, col, el, icon, oklch, row, text};

use super::icons;
use super::theme::{PAGE_PAD, ROW_H, TILE_GAP, Theme, ty};
use super::widgets::{self, ListRef, RowCtx, album_tile, artist_tile, track_row};
use crate::app::{App, Load, Route};
use crate::i18n::{tr, trf};
use crate::subsonic::{Album, AlbumListKind, Artist};

/// Gives a list getter the signature virtual rows need (the slice borrows the state).
pub fn getter<T, F: for<'a> Fn(&'a App) -> &'a [T]>(f: F) -> F {
    f
}

/// Gives a song getter (the song shown at a row) the signature a song list needs.
pub fn song_getter<F: for<'a> Fn(&'a App, usize) -> Option<&'a crate::subsonic::Song>>(f: F) -> F {
    f
}

/// Columns and tile width for a grid `w` wide with tiles at least `min` wide.
pub fn grid_dims(w: f32, min: f32) -> (usize, f32) {
    let cols = (((w + TILE_GAP) / (min + TILE_GAP)).floor() as usize).max(1);
    let tile = ((w - TILE_GAP * (cols as f32 - 1.0)) / cols as f32).floor();
    (cols, tile)
}

pub fn page_header(title: &str, detail: Option<String>, actions: Option<El>, t: &Theme) -> El {
    // A long title (a search for a whole sentence) ends in "…" rather than past the window.
    let mut left = col().grow(1.0).min_w(0.0).gap(4.0).child(text(title.to_string()).font(ty::DISPLAY).color(t.text).max_lines(1));
    if let Some(d) = detail {
        left = left.child(text(d).font(ty::SMALL).color(t.text3));
    }
    let mut r = row().w_full().px(PAGE_PAD).pt(8.0).pb(22.0).justify_between().items_end().child(left);
    if let Some(a) = actions {
        r = r.child(a);
    }
    r
}

/// A row of albums that scrolls sideways.
fn shelf(s: &App, key: &str, title: &str, albums: &Load<Vec<Album>>, t: &Theme, action: Option<El>) -> Option<El> {
    let list = match albums {
        Load::Ready(v) if !v.is_empty() => v,
        Load::Ready(_) | Load::Failed(_) => return None,
        _ => {
            return Some(
                col().w_full().px(PAGE_PAD).pb(34.0).child(widgets::section_title(title, None, t)).child(
                    row().gap(TILE_GAP).children((0..6).map(|i| {
                        col().gap(8.0).child(el().size(168.0, 168.0).radius(8.0).fill(t.placeholder).looping(rune::LoopSpec::opacity(1.6, i as f64 * 0.1, 0.5, 1.0))).child(el().size(120.0, 10.0).radius(5.0).fill(t.placeholder))
                    })),
                ),
            );
        }
    };
    let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(list.iter().map(|a| album_tile(s, a, 168.0, t, None)));
    Some(
        col().w_full().pb(34.0).child(el().px(PAGE_PAD).child(widgets::section_title(title, action, t))).child(
            el().key(key.to_string()).w_full().scroll_x().scroll_edge_fade(24.0).child(tiles),
        ),
    )
}

pub fn home(s: &App, t: &Theme) -> El {
    let refresh = widgets::icon_button("home-refresh", &icons::REFRESH, 15.0, t.text2, t, tr("Refresh")).on_press(|s: &mut App| s.load_home(true));
    let detail = (!s.server_name.is_empty()).then(|| s.server_name.clone());
    let mut page = col().w_full().pb(40.0).child(page_header(tr("Listen Now"), detail, Some(refresh), t));
    if let Some(item) = s.queue.current_item() {
        page = page.child(continue_card(s, &item.song, t));
    }
    let see_all = |key: &str, kind: AlbumListKind| {
        widgets::link(key, tr("See all"), t).on_press(move |s: &mut App| {
            s.set_album_sort(kind);
            s.navigate(Route::Albums);
        })
    };
    let shelves = [
        shelf(s, "shelf-recent", tr("Recently played"), &s.home.recent, t, Some(see_all("all-recent", AlbumListKind::Recent))),
        shelf(s, "shelf-new", tr("Recently added"), &s.home.newest, t, Some(see_all("all-new", AlbumListKind::Newest))),
        shelf(s, "shelf-frequent", tr("Most played"), &s.home.frequent, t, Some(see_all("all-frequent", AlbumListKind::Frequent))),
        shelf(s, "shelf-starred", tr("Favorite albums"), &s.home.starred, t, Some(see_all("all-starred", AlbumListKind::Starred))),
        shelf(
            s,
            "shelf-random",
            tr("Discover"),
            &s.home.random,
            t,
            Some(widgets::link("discover-more", tr("Shuffle"), t).on_press(|s: &mut App| {
                s.home.random = Load::Idle;
                s.load_home(false);
            })),
        ),
    ];
    page.children(shelves.into_iter().flatten())
}

/// The song that's queued, as a wide card at the top of Home.
fn continue_card(s: &App, song: &crate::subsonic::Song, t: &Theme) -> El {
    let playing = s.player.status.playing;
    let tint = s.art.tint(&song.cover_art);
    let album = song.album_id.clone();
    row()
        .key("continue")
        .mx(PAGE_PAD)
        .mb(34.0)
        .padding(16.0)
        .gap(18.0)
        .center_y()
        .radius(14.0)
        .linear_gradient(std::f32::consts::FRAC_PI_2, [(0.0, t.wash(tint, 0.75)), (0.6, t.wash(tint, 0.22)), (1.0, t.wash(tint, 0.08))])
        .border(1.0, t.line)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| s.navigate(Route::Album(album.clone())))
        .child(widgets::cover(s, &song.cover_art, 84.0, 8.0, t).shadow(6.0, 18.0, t.shadow))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(4.0)
                .child(text(if playing { tr("NOW PLAYING") } else { tr("CONTINUE LISTENING") }).font(ty::CAPTION).color(t.text2))
                .child(text(song.title.clone()).font(ty::TITLE).color(t.text).truncate())
                .child(text(format!("{} · {}", song.artist_line(), song.album)).font(ty::BODY).color(t.text2).truncate()),
        )
        .child(
            el().key("continue-play")
                .size(48.0, 48.0)
                .radius(24.0)
                .center()
                .fill(t.text)
                .hover(t.bg.alpha(0.12))
                .cursor(Cursor::Pointer)
                .label(if playing { tr("Pause") } else { tr("Play") })
                .on_press(|s: &mut App| s.toggle_play())
                .child(icon(if playing { &icons::PAUSE } else { &icons::PLAY }, 20.0).color(t.bg)),
        )
}

fn sort_label(k: AlbumListKind) -> &'static str {
    match k {
        AlbumListKind::Newest => tr("Recently added"),
        AlbumListKind::Recent => tr("Recently played"),
        AlbumListKind::Frequent => tr("Most played"),
        AlbumListKind::Random => tr("Random"),
        AlbumListKind::Starred => tr("Favorites"),
        AlbumListKind::Highest => tr("Top rated"),
        AlbumListKind::ByName => tr("Title"),
        AlbumListKind::ByArtist => tr("Artist"),
        AlbumListKind::ByYear => tr("Year"),
    }
}

const SORTS: [AlbumListKind; 9] = [
    AlbumListKind::Newest,
    AlbumListKind::ByName,
    AlbumListKind::ByArtist,
    AlbumListKind::ByYear,
    AlbumListKind::Recent,
    AlbumListKind::Frequent,
    AlbumListKind::Highest,
    AlbumListKind::Starred,
    AlbumListKind::Random,
];

fn sort_menu(current: AlbumListKind, t: &Theme) -> El {
    row()
        .key("album-sort")
        .h(32.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .radius(16.0)
        .fill(t.field)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("combobox")
        .label(tr("Sort albums"))
        .on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let items = SORTS.map(|k| PopupItem::new(k.param(), sort_label(k)).checked(k == current));
            tx.popup_menu(PopupMenu::new().items(items), "album-sort", |s: &mut App, picked, _| {
                if let Some(k) = picked.and_then(|p| SORTS.into_iter().find(|k| k.param() == p)) {
                    s.set_album_sort(k);
                }
            });
        })
        .child(text(sort_label(current)).font(ty::SMALL_STRONG).color(t.text))
        .child(icon(&icons::CHEVRON_DOWN, 13.0).color(t.text2))
}

/// A virtual grid of albums: rows of tiles, built only near the viewport.
pub fn album_grid(key: &str, count: usize, w: f32, t: &Theme, get: impl for<'a> Fn(&'a App) -> &'a [Album] + Clone + 'static, more: Option<fn(&mut App)>) -> El {
    let (cols, tile) = grid_dims(w, 158.0);
    let rows = count.div_ceil(cols);
    let tt = *t;
    let get2 = get.clone();
    let mut grid = col()
        .key(key.to_string())
        .w(w)
        .growth(GrowthSpec::default())
        .virtual_rows(
            rows,
            tile + 70.0,
            move |s: &App, i| Cow::Owned(format!("r{i}-{}", get2(s).get(i * cols).map_or("", |a| a.id.as_str()))),
            move |s: &App, i| {
                let items = get(s);
                let start = i * cols;
                let end = (start + cols).min(items.len());
                row().w(w).gap(TILE_GAP).pb(26.0).children(items[start..end].iter().map(|a| album_tile(s, a, tile, &tt, None)))
            },
        );
    if let Some(more) = more {
        grid = grid.on_visible_rows(move |s: &mut App, r| {
            if r.end + 3 >= rows {
                more(s);
            }
            false
        });
    }
    grid
}

pub fn albums(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let detail = if s.albums.done { Some(trf("{n} albums", &[("n", &s.albums.items.len())])) } else { None };
    let mut page = col().w_full().pb(40.0).child(page_header(tr("Albums"), detail, Some(sort_menu(s.album_sort, t)), t));
    if let Some(e) = &s.albums.error {
        return page.child(widgets::error_box(t, e));
    }
    if s.albums.items.is_empty() {
        return page.child(if s.albums.loading || !s.albums.done { widgets::loading(t, tr("Loading albums…")) } else { widgets::empty(t, tr("No albums"), tr("Your library is empty.")) });
    }
    page = page.child(el().px(PAGE_PAD).child(album_grid("album-grid", s.albums.items.len(), inner, t, |s| &s.albums.items, Some(|s: &mut App| s.load_more_albums()))));
    page
}

pub fn artists(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let mut page = col().w_full().pb(40.0);
    let list = match &s.artists {
        Load::Ready(l) => l,
        Load::Failed(e) => return page.child(page_header(tr("Artists"), None, None, t)).child(widgets::error_box(t, e)),
        _ => return page.child(page_header(tr("Artists"), None, None, t)).child(widgets::loading(t, tr("Loading artists…"))),
    };
    page = page.child(page_header(tr("Artists"), Some(trf("{n} artists", &[("n", &list.len())])), None, t));
    let (cols, tile) = grid_dims(inner, 140.0);
    let rows = list.len().div_ceil(cols);
    let tt = *t;
    let get = super::pages::getter(|s: &App| -> &[Artist] { s.artists.ready().map_or(&[], |v| v.as_slice()) });
    page.child(
        el().px(PAGE_PAD).child(
            col().key("artist-grid").w(inner).growth(GrowthSpec::default()).virtual_rows(
                rows,
                tile + 60.0,
                move |s: &App, i| Cow::Owned(format!("a{i}-{}", get(s).get(i * cols).map_or("", |a| a.id.as_str()))),
                move |s: &App, i| {
                    let items = get(s);
                    let (a, b) = (i * cols, ((i + 1) * cols).min(items.len()));
                    row().w(inner).gap(TILE_GAP).pb(28.0).children(items[a..b].iter().map(|x| artist_tile(s, x, tile, &tt)))
                },
            ),
        ),
    )
}

/// A virtual list of songs; `get` is the song shown at a row.
#[allow(clippy::too_many_arguments)]
pub fn song_list(
    key: &str,
    list: ListRef,
    count: usize,
    w: f32,
    t: &Theme,
    get: impl for<'a> Fn(&'a App, usize) -> Option<&'a crate::subsonic::Song> + Clone + 'static,
    show_album: bool,
    more: Option<fn(&mut App)>,
) -> El {
    let tt = *t;
    let l2 = list.clone();
    let get2 = get.clone();
    let mut c = col().key(key.to_string()).w(w).growth(GrowthSpec::default()).virtual_rows(
        count,
        ROW_H,
        // The row's own key (`track_row`'s), which the ⋯ menu anchors to: a virtual row takes
        // this key in place of the one its view gives it.
        move |s: &App, i| Cow::Owned(format!("row-{i}-{}", get2(s, i).map_or("", |x| x.id.as_str()))),
        move |s: &App, i| {
            let Some(song) = get(s, i) else { return el() };
            track_row(s, song, RowCtx { list: l2.clone(), index: i, number: Some(i as u32 + 1), show_cover: true, show_album, queue_id: None }, &tt, w)
        },
    );
    if let Some(more) = more {
        c = c.on_visible_rows(move |s: &mut App, r| {
            if r.end + 40 >= count {
                more(s);
            }
            false
        });
    }
    c
}

pub fn list_header(w: f32, show_album: bool, t: &Theme) -> El {
    let mut r = row().w(w).h(30.0).px(12.0).gap(12.0).center_y().mb(4.0).child(el().w(40.0)).child(text(tr("TITLE")).font(ty::CAPTION).color(t.text3).grow(1.0));
    if show_album && w > 640.0 {
        r = r.child(text(tr("ALBUM")).font(ty::CAPTION).color(t.text3).w((w * 0.28).min(280.0)));
    }
    if show_album && w > 520.0 {
        r = r.child(el().w(52.0));
    }
    // The queue buttons rows show on hover.
    if w > 520.0 {
        r = r.child(el().w(28.0)).child(el().w(28.0));
    }
    r.child(el().w(28.0)).child(el().w(44.0).child(icon(&icons::CLOCK, 13.0).color(t.text3))).child(el().w(28.0))
}

pub fn songs(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let shuffle = widgets::pill("songs-shuffle", tr("Shuffle all"), Some(&icons::SHUFFLE), true, t).on_press(|s: &mut App| {
        s.fetch(|c| c.random_songs(200, None), |s, r| match r {
            Ok(songs) => s.play_songs(songs, 0, tr("Shuffle all"), false),
            Err(e) => s.toast(e),
        })
    });
    let detail = s.songs.done.then(|| trf("{n} songs", &[("n", &s.songs.items.len())]));
    let mut page = col().w_full().pb(40.0).child(page_header(tr("Songs"), detail, Some(shuffle), t));
    if let Some(e) = &s.songs.error {
        return page.child(widgets::error_box(t, e));
    }
    if s.songs.items.is_empty() {
        return page.child(widgets::loading(t, tr("Loading songs…")));
    }
    page = page.child(
        col()
            .px(PAGE_PAD)
            .child(list_header(inner, true, t))
            .child(song_list("song-list", ListRef::Songs, s.songs.items.len(), inner, t, song_getter(|s: &App, i| s.songs.items.get(i)), true, Some(|s: &mut App| s.load_more_songs()))),
    );
    page
}

pub fn genres(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let page = col().w_full().pb(40.0).child(page_header(tr("Genres"), None, None, t));
    let list = match &s.genres {
        Load::Ready(l) => l,
        Load::Failed(e) => return page.child(widgets::error_box(t, e)),
        _ => return page.child(widgets::loading(t, tr("Loading genres…"))),
    };
    let (cols, tile) = grid_dims(inner, 200.0);
    let cards: Vec<El> = list
        .iter()
        .map(|g| {
            let h = g.value.bytes().fold(11u32, |a, b| a.wrapping_mul(33).wrapping_add(b as u32)) % 360;
            let (a, b) = if t.dark { (oklch(0.45, 0.13, h as f32), oklch(0.3, 0.09, (h + 40) as f32)) } else { (oklch(0.78, 0.11, h as f32), oklch(0.66, 0.12, (h + 40) as f32)) };
            let name = g.value.clone();
            col()
                .key(format!("genre-{}", g.value))
                .w(tile)
                .h(96.0)
                .padding(16.0)
                .radius(12.0)
                .linear_gradient(2.3, [(0.0, a), (1.0, b)])
                .justify_between()
                .cursor(Cursor::Pointer)
                .hover(Color::WHITE.alpha(0.08))
                .on_press(move |s: &mut App| s.navigate(Route::Genre(name.clone())))
                .child(text(g.value.clone()).font(ty::HEADING).color(Color::WHITE).truncate())
                .child(text(trf("{albums} albums · {songs} songs", &[("albums", &g.album_count), ("songs", &g.song_count)])).font(ty::SMALL).color(Color::WHITE.alpha(0.8)))
        })
        .collect();
    let mut grid = col().px(PAGE_PAD).gap(TILE_GAP);
    let mut it = cards.into_iter().peekable();
    while it.peek().is_some() {
        grid = grid.child(row().gap(TILE_GAP).children(it.by_ref().take(cols)));
    }
    page.child(grid)
}

pub fn favorites(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let mut page = col().w_full().pb(40.0);
    let fav = match &s.favorites {
        Load::Ready(f) => f,
        Load::Failed(e) => return page.child(page_header(tr("Favorites"), None, None, t)).child(widgets::error_box(t, e)),
        _ => return page.child(page_header(tr("Favorites"), None, None, t)).child(widgets::loading(t, tr("Loading favorites…"))),
    };
    let play = widgets::pill("fav-play", tr("Play"), Some(&icons::PLAY), true, t).on_press(|s: &mut App| {
        let (songs, name) = s.list_songs(&ListRef::Favorites);
        s.play_songs(songs, 0, name, false);
    });
    let shuffle = widgets::pill("fav-shuffle", tr("Shuffle"), Some(&icons::SHUFFLE), false, t).on_press(|s: &mut App| {
        let (songs, name) = s.list_songs(&ListRef::Favorites);
        s.play_songs(songs, 0, name, true);
    });
    let detail = trf("{songs} songs · {albums} albums · {artists} artists", &[("songs", &fav.songs.len()), ("albums", &fav.albums.len()), ("artists", &fav.artists.len())]);
    page = page.child(page_header(tr("Favorites"), Some(detail), Some(row().gap(10.0).child(play).child(shuffle)), t));
    if fav.songs.is_empty() && fav.albums.is_empty() && fav.artists.is_empty() {
        return page.child(widgets::empty(t, tr("Nothing here yet"), tr("Tap the heart on songs, albums and artists you love.")));
    }
    if !fav.albums.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(fav.albums.iter().map(|a| album_tile(s, a, 168.0, t, None)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Albums"), None, t))).child(el().key("fav-albums").w_full().scroll_x().child(tiles)));
    }
    if !fav.artists.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(fav.artists.iter().map(|a| artist_tile(s, a, 128.0, t)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Artists"), None, t))).child(el().key("fav-artists").w_full().scroll_x().child(tiles)));
    }
    if !fav.songs.is_empty() {
        let get = song_getter(|s: &App, i| s.favorites.ready().and_then(|f| f.songs.get(i)));
        page = page.child(
            col()
                .px(PAGE_PAD)
                .child(widgets::section_title(tr("Songs"), None, t))
                .child(list_header(inner, true, t))
                .child(song_list("fav-songs", ListRef::Favorites, fav.songs.len(), inner, t, get, true, None)),
        );
    }
    page
}

pub fn search(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let q = s.search_query.clone();
    let mut page = col().w_full().pb(40.0).child(page_header(&format!("“{q}”"), Some(tr("Search results").into()), None, t));
    let Some(found) = &s.found else {
        return page.child(widgets::loading(t, tr("Searching…")));
    };
    let addons = super::addons::search_sections(s, t, w);
    if found.songs.is_empty() && found.albums.is_empty() && found.artists.is_empty() && found.lyric_hits.is_empty() && found.playlists.is_empty() {
        let none = if addons.is_some() { widgets::empty(t, tr("Not in your library"), tr("Try another spelling, or ask an add-on below.")) } else { widgets::empty(t, tr("No results"), tr("Try another spelling, or fewer words.")) };
        return page.child(none).children(addons);
    }
    if !found.artists.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(found.artists.iter().map(|a| artist_tile(s, a, 128.0, t)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Artists"), None, t))).child(el().key("found-artists").w_full().scroll_x().child(tiles)));
    }
    if !found.albums.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(found.albums.iter().map(|a| album_tile(s, a, 168.0, t, None)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Albums"), None, t))).child(el().key("found-albums").w_full().scroll_x().child(tiles)));
    }
    if !found.playlists.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(found.playlists.iter().map(|p| widgets::playlist_tile(s, p, 168.0, t)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Playlists"), None, t))).child(el().key("found-playlists").w_full().scroll_x().child(tiles)));
    }
    if !found.songs.is_empty() {
        let get = song_getter(|s: &App, i| s.found.as_ref().and_then(|f| f.songs.get(i)));
        page = page.child(
            col()
                .px(PAGE_PAD)
                .child(widgets::section_title(tr("Songs"), None, t))
                .child(song_list("found-songs", ListRef::Search, found.songs.len(), inner, t, get, true, None)),
        );
    }
    if !found.lyric_hits.is_empty() {
        let get = song_getter(|s: &App, i| s.found.as_ref().and_then(|f| f.lyric_hits.get(i)).map(|h| &h.song));
        page = page.child(
            col()
                .px(PAGE_PAD)
                .pt(if found.songs.is_empty() { 0.0 } else { 30.0 })
                .child(widgets::section_title(tr("In the lyrics"), None, t))
                .child(song_list("found-lyrics", ListRef::SearchLyrics, found.lyric_hits.len(), inner, t, get, true, None)),
        );
    }
    page.children(addons)
}
