//! The pieces pages are built from: buttons, covers, tiles, track rows, sliders, badges and the
//! song menu.

use crate::i18n::{tr, trf};
use rune::{Color, Cursor, Drag, El, Phase, PointerPress, PopupItem, PopupMenu, SurfaceFit, Transition, Tx, col, el, icon, row, text};

use super::icons;
use super::theme::{Theme, ty};
use crate::app::{App, Load, Route};
use crate::art;
use crate::subsonic::{Album, Artist, Song, StarKind};

/// A round, borderless button around an icon.
pub fn icon_button(key: &str, ic: &'static rune::Icon, size: f32, color: Color, t: &Theme, label: &str) -> El {
    let pad = (size * 0.45).round();
    el().key(key)
        .size(size + pad * 2.0, size + pad * 2.0)
        .center()
        .radius((size + pad * 2.0) / 2.0)
        .hover(t.hover)
        .press(t.press)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label)
        .help(label)
        .focusable(true)
        .child(icon(ic, size).color(color))
}

/// A pill: the accent (primary) or a quiet fill.
pub fn pill(key: &str, label: &str, ic: Option<&'static rune::Icon>, primary: bool, t: &Theme) -> El {
    let (fill, ink) = if primary { (t.accent, t.on_accent) } else { (t.field, t.text) };
    let mut r = row().key(key).h(36.0).px(18.0).gap(7.0).center_y().radius(18.0).fill(fill).cursor(Cursor::Pointer).role("button").label(label).focusable(true);
    r = if primary { r.hover(Color::WHITE.alpha(0.12)).press(Color::BLACK.alpha(0.12)) } else { r.hover(t.hover).press(t.press) };
    if let Some(i) = ic {
        r = r.child(icon(i, 15.0).color(ink));
    }
    r.child(text(label).font(ty::BODY_STRONG).color(ink))
}

/// A cover at `pt` points: the picture once here, a tinted square with a note until then.
pub fn cover(s: &App, id: &str, pt: f32, radius: f32, t: &Theme) -> El {
    let size = art::bucket(pt, s.scale.get());
    let base = el().size(pt, pt).radius(radius).clip_rounded(radius).fill(t.placeholder_for(id));
    match s.art.get(s.client.as_ref(), id, size) {
        Some(img) if img.is_ready() => base.child(el().w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill).transition(Transition::opacity())),
        _ => base.center().child(icon(&icons::SONGS, (pt * 0.3).clamp(10.0, 64.0)).color(t.text3.alpha(0.6))),
    }
}

/// A cover filling its parent's width (for tiles whose size follows the window).
pub fn cover_fill(s: &App, id: &str, pt: f32, radius: f32, t: &Theme) -> El {
    let size = art::bucket(pt, s.scale.get());
    let base = el().w(pt).h(pt).radius(radius).clip_rounded(radius).fill(t.placeholder_for(id));
    match s.art.get(s.client.as_ref(), id, size) {
        Some(img) if img.is_ready() => base.child(el().w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill)),
        _ => base.center().child(icon(&icons::ALBUM, (pt * 0.28).clamp(12.0, 64.0)).color(t.text3.alpha(0.5))),
    }
}

fn play_fab(key: String, t: &Theme) -> El {
    el().key(key)
        .size(40.0, 40.0)
        .radius(20.0)
        .center()
        .fill(t.accent)
        .shadow(4.0, 14.0, Color::BLACK.alpha(0.35))
        .hover(Color::WHITE.alpha(0.14))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(tr("Play"))
        .child(icon(&icons::PLAY, 17.0).color(t.on_accent))
}

/// An album: cover, title, artist; a play button rises on hover.
pub fn album_tile(s: &App, a: &Album, w: f32, t: &Theme, sub: Option<String>) -> El {
    let id = a.id.clone();
    let open = id.clone();
    let play = id.clone();
    let fab = play_fab(format!("play-{id}"), t)
        .group_opacity(0.0, 1.0)
        .absolute(w - 50.0, w - 50.0)
        .on_press(move |s: &mut App| s.play_album(&play, false));
    let pic = el().size(w, w).child(cover_fill(s, &a.cover_art, w, 8.0, t)).child(fab);
    let sub = sub.unwrap_or_else(|| a.artist.clone());
    let artist_id = a.artist_id.clone();
    col()
        .key(format!("tile-{id}"))
        .w(w)
        .gap(3.0)
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| s.navigate(Route::Album(open.clone())))
        .on_secondary_press(move |s: &mut App, p: PointerPress, tx: &mut Tx| album_menu(s, &id, &artist_id, p, tx))
        .child(pic.mb(6.0))
        .child(text(a.name.clone()).font(ty::BODY_STRONG).color(t.text).truncate().w(w))
        .child(text(sub).font(ty::SMALL).color(t.text2).truncate().w(w))
}

/// A playlist: its cover, its name, and how many songs.
pub fn playlist_tile(s: &App, p: &crate::subsonic::Playlist, w: f32, t: &Theme) -> El {
    let open = p.id.clone();
    let sub = if p.song_count == 1 { tr("1 song").to_string() } else { trf("{songs} songs", &[("songs", &p.song_count)]) };
    col()
        .key(format!("pl-tile-{}", p.id))
        .w(w)
        .gap(3.0)
        .hover_group()
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| s.navigate(Route::Playlist(open.clone())))
        .child(el().size(w, w).child(cover_fill(s, &p.cover_art, w, 8.0, t)).mb(6.0))
        .child(text(p.name.clone()).font(ty::BODY_STRONG).color(t.text).truncate().w(w))
        .child(text(sub).font(ty::SMALL).color(t.text2).truncate().w(w))
}

/// An artist: a round picture (or initial) and the name.
pub fn artist_tile(s: &App, a: &Artist, w: f32, t: &Theme) -> El {
    let id = a.id.clone();
    let initial: String = a.name.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().collect()).unwrap_or_default();
    let size = art::bucket(w, s.scale.get());
    let img = (!a.cover_art.is_empty()).then(|| s.art.get(s.client.as_ref(), &a.cover_art, size)).flatten().filter(|i| i.is_ready());
    let circle = el().size(w, w).radius(w / 2.0).clip_rounded(w / 2.0).fill(t.placeholder_for(&a.id)).center();
    let circle = match img {
        Some(img) => circle.child(el().w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill)),
        None => circle.child(text(initial).font(rune::TextStyle::new(w * 0.36, 650.0)).color(t.text2)),
    };
    let albums = match a.album_count {
        0 => String::new(),
        1 => "1 album".into(),
        n => format!("{n} albums"),
    };
    col()
        .key(format!("artist-{id}"))
        .w(w)
        .gap(3.0)
        .items_center()
        .cursor(Cursor::Pointer)
        .hover_group()
        .on_press(move |s: &mut App| s.navigate(Route::Artist(id.clone())))
        .child(circle.mb(8.0))
        .child(text(a.name.clone()).font(ty::BODY_STRONG).color(t.text).truncate().max_w(w))
        .child(text(albums).font(ty::SMALL).color(t.text3))
}

/// "FLAC · 24-bit · 96 kHz", with Hi-Res marked.
pub fn quality_badge(song: &Song, t: &Theme) -> El {
    let codec = song.codec();
    let line = song.quality_line();
    let mut r = row().gap(6.0).center_y().child(
        el().px(5.0).py(2.0).radius(4.0).border(1.0, t.text3.alpha(0.6)).child(text(codec).font(ty::BADGE).color(t.text2)),
    );
    if !line.is_empty() {
        r = r.child(text(line).font(ty::NUM).color(t.text3));
    }
    if song.is_hi_res() {
        r = r.child(el().px(5.0).py(2.0).radius(4.0).fill(t.accent_soft).child(text("HI-RES").font(ty::BADGE).color(t.accent)));
    }
    r
}

/// A horizontal slider. `on_change(app, value, done)` hears each move; `done` on release.
pub fn slider(key: &str, value: f32, w: f32, t: &Theme, label: &str, on_change: impl Fn(&mut App, f32, bool) + Clone + 'static) -> El {
    let v = value.clamp(0.0, 1.0);
    let (h, bar, knob) = (18.0, 4.0, 12.0);
    let f = on_change.clone();
    el().key(key)
        .size(w, h)
        .hover_group()
        .cursor(Cursor::Pointer)
        .role("slider")
        .label(label)
        .range_value(v as f64, 0.0, 1.0)
        .range_step(0.05)
        .on_step(move |s: &mut App, steps, _| f(s, (v + steps as f32 * 0.05).clamp(0.0, 1.0), true))
        .on_drag(move |s: &mut App, d: &mut Drag, tx| {
            let x = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            match d.phase {
                Phase::Down | Phase::Move => {
                    on_change(s, x, false);
                    tx.instant();
                }
                Phase::Up => on_change(s, x, true),
            }
        })
        .child(el().size(w, bar).absolute(0.0, (h - bar) / 2.0).radius(bar / 2.0).fill(t.line.alpha(t.line.a * 2.2)))
        .child(el().size((w * v).max(0.0), bar).absolute(0.0, (h - bar) / 2.0).radius(bar / 2.0).fill(t.text2).group_color(t.accent))
        .child(
            el().size(knob, knob)
                .absolute((w * v - knob / 2.0).clamp(0.0, w - knob), (h - knob) / 2.0)
                .radius(knob / 2.0)
                .fill(Color::WHITE)
                .shadow(1.0, 4.0, Color::BLACK.alpha(0.35))
                .group_opacity(0.0, 1.0),
        )
}

/// Where a list of songs comes from, so a row can play the whole list without each row holding
/// a copy of it.
#[derive(Clone, Debug, PartialEq)]
pub enum ListRef {
    Album(String),
    Playlist(String),
    ArtistTop(String),
    Songs,
    Search,
    /// Songs found by their lyrics.
    SearchLyrics,
    Favorites,
    Queue,
    History,
}

impl App {
    pub fn list_songs(&self, list: &ListRef) -> (Vec<Song>, String) {
        match list {
            ListRef::Album(id) => self.album_pages.get(id).and_then(Load::ready).map(|a| (a.songs.clone(), a.name.clone())).unwrap_or_default(),
            ListRef::Playlist(id) => self.playlist_pages.get(id).and_then(Load::ready).map(|p| (p.shown_songs(), p.name.clone())).unwrap_or_default(),
            ListRef::ArtistTop(id) => {
                self.artist_pages.get(id).and_then(Load::ready).map(|a| (a.top.clone(), trf("{artist} · Top songs", &[("artist", &a.artist.name)]))).unwrap_or_default()
            }
            ListRef::Songs => (self.songs.items.clone(), tr("Songs").into()),
            ListRef::Search => (self.found.as_ref().map(|f| f.songs.clone()).unwrap_or_default(), trf("Search · {query}", &[("query", &self.search_query)])),
            ListRef::SearchLyrics => (self.found.as_ref().map(|f| f.lyric_hits.iter().map(|h| h.song.clone()).collect()).unwrap_or_default(), trf("Search · {query}", &[("query", &self.search_query)])),
            ListRef::Favorites => (self.favorites.ready().map(|f| f.songs.clone()).unwrap_or_default(), tr("Favorites").into()),
            ListRef::Queue => (self.queue.items().iter().map(|i| i.song.clone()).collect(), self.queue.source.clone()),
            ListRef::History => (self.history_songs(), tr("History").into()),
        }
    }

    /// Plays `list` from the song `id` (at `index`, when it repeats).
    pub fn play_list_at(&mut self, list: &ListRef, index: usize, id: &str) {
        if let ListRef::Queue = list {
            if let Some(i) = self.queue.items().iter().position(|it| it.song.id == id) {
                self.play_index(if self.queue.items().get(index).is_some_and(|it| it.song.id == id) { index } else { i });
            }
            return;
        }
        let (songs, name) = self.list_songs(list);
        let at = if songs.get(index).is_some_and(|s| s.id == id) { index } else { songs.iter().position(|s| s.id == id).unwrap_or(0) };
        self.play_songs(songs, at, name, false);
        self.mark_playlist(list);
    }

    /// Plays all of `list`, shuffled or in order.
    pub fn play_list(&mut self, list: &ListRef, shuffle: bool) {
        let (songs, name) = self.list_songs(list);
        self.play_songs(songs, 0, name, shuffle);
        self.mark_playlist(list);
    }

    /// The queue just started is the playlist `list`, when it's one, for its play count.
    fn mark_playlist(&mut self, list: &ListRef) {
        if let ListRef::Playlist(id) = list {
            let name = self.queue.source.clone();
            let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
            self.queue.mark_playlist(id, &name, at);
        }
    }

    pub fn play_album(&mut self, id: &str, shuffle: bool) {
        if let Some(Load::Ready(a)) = self.album_pages.get(id) {
            let (songs, name) = (a.songs.clone(), a.name.clone());
            self.play_songs(songs, 0, name, shuffle);
            return;
        }
        let id = id.to_string();
        self.fetch(move |c| c.album(&id), move |s, r| match r {
            Ok(a) => {
                let (songs, name) = (a.songs.clone(), a.name.clone());
                s.album_pages.insert(a.id.clone(), Load::Ready(a));
                s.play_songs(songs, 0, name, shuffle);
            }
            Err(e) => s.toast(trf("Couldn't load the album: {e}", &[("e", &e)])),
        });
    }

    /// The songs of an album, then `f` with them.
    pub fn with_album_songs(&mut self, id: &str, f: impl FnOnce(&mut App, Vec<Song>) + Send + 'static) {
        if let Some(Load::Ready(a)) = self.album_pages.get(id) {
            let songs = a.songs.clone();
            f(self, songs);
            return;
        }
        let id = id.to_string();
        self.fetch(move |c| c.album(&id), move |s, r| match r {
            Ok(a) => {
                let songs = a.songs.clone();
                s.album_pages.insert(a.id.clone(), Load::Ready(a));
                f(s, songs);
            }
            Err(e) => s.toast(trf("Couldn't load the album: {e}", &[("e", &e)])),
        });
    }
}

/// Where a track row sits.
#[derive(Clone)]
pub struct RowCtx {
    pub list: ListRef,
    pub index: usize,
    /// The number shown (track number on an album, position elsewhere).
    pub number: Option<u32>,
    pub show_cover: bool,
    pub show_album: bool,
    pub queue_id: Option<u64>,
}

/// The bars that mark the song playing: they dance while it plays (see `app::wave`).
fn playing_bars(s: &App, color: Color) -> El {
    use crate::app::wave;
    el().size(wave::SIZE, wave::SIZE).children((0..wave::BARS).map(|i| {
        let [x, y, w, h] = wave::rest(i);
        el().size(w, h).absolute(x, y).radius(w / 2.0).fill(color).live_rect(s.wave.bars[i].smooth(wave::SPRING))
    }))
}

/// One song in a list: number (or what plays), title and artist, album, favourite, length.
pub fn track_row(s: &App, song: &Song, ctx: RowCtx, t: &Theme, w: f32) -> El {
    let current = s.queue.current_item().map(|i| i.song.id.as_str()) == Some(song.id.as_str());
    let playing = current && s.player.status.playing;
    let starred = s.is_starred(&song.id, song.is_starred());
    let key = match ctx.queue_id {
        Some(q) => format!("q-{q}"),
        None => format!("row-{}-{}", ctx.index, song.id),
    };
    let id = song.id.clone();
    let lead_w = if ctx.show_cover { 40.0 } else { 28.0 };
    // What the row starts with, and over it on hover, a button that plays it (or pauses it).
    let on_cover = ctx.show_cover && !current;
    let lead: El = if current {
        playing_bars(s, t.accent).opacity(if playing { 1.0 } else { 0.55 }).group_opacity(1.0, 0.0)
    } else if ctx.show_cover {
        cover(s, &song.cover_art, 36.0, 4.0, t)
    } else {
        text(ctx.number.map(|n| n.to_string()).unwrap_or_default()).font(ty::NUM_BODY).color(t.text3).group_opacity(1.0, 0.0)
    };
    let (pid, pctx) = (id.clone(), ctx.clone());
    let play_size = if on_cover { 36.0 } else { 28.0 };
    let play = el()
        .key("row-play")
        .size(play_size, play_size)
        .absolute((lead_w - play_size) / 2.0, (36.0 - play_size) / 2.0)
        .radius(if on_cover { 4.0 } else { play_size / 2.0 })
        .center()
        .fill(if on_cover { Color::BLACK.alpha(0.45) } else { Color::TRANSPARENT })
        .hover(if on_cover { Color::BLACK.alpha(0.15) } else { t.hover })
        .cursor(Cursor::Pointer)
        .role("button")
        .label(if playing { tr("Pause") } else { tr("Play") })
        .group_opacity(0.0, 1.0)
        .on_press(move |s: &mut App| {
            if current {
                s.toggle_play();
            } else {
                s.play_list_at(&pctx.list, pctx.index, &pid);
            }
        })
        .child(icon(if playing { &icons::PAUSE } else { &icons::PLAY }, 15.0).color(if on_cover { Color::WHITE } else if current { t.accent } else { t.text }));
    let title_color = if current { t.accent } else { t.text };
    let mut titles = col().grow(1.0).min_w(0.0).gap(1.0).child(text(song.title.clone()).font(ty::BODY_STRONG).color(title_color).truncate());
    let artist_id = song.artist_id.clone();
    let artist = text(song.artist_line().to_string())
        .font(ty::SMALL)
        .color(t.text2)
        .truncate()
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| {
            if !artist_id.is_empty() {
                s.navigate(Route::Artist(artist_id.clone()))
            }
        });
    // A song found by its lyrics shows the line that matched after the artist.
    let quote = match ctx.list {
        ListRef::SearchLyrics => s.found.as_ref().and_then(|f| f.lyric_hits.get(ctx.index)).filter(|h| h.song.id == song.id).map(|h| h.line.clone()),
        _ => None,
    };
    titles = titles.child(match quote {
        Some(line) => row().w_full().min_w(0.0).gap(6.0).child(artist.max_w((w * 0.22).max(90.0))).child(text(format!("“{line}”")).font(ty::SMALL).color(t.text3).truncate().grow(1.0).min_w(0.0)),
        None => artist,
    });
    // A grip at the row's start, on hover: drag the song to a playlist, into the queue, or (in
    // the queue and a playlist in its own order) to another place. A queue entry also drags from
    // anywhere on its row, once the pointer has moved a little.
    let (gsong, gctx) = (song.clone(), ctx.clone());
    let drag_song = move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx, slop: f32| {
        let (song, ctx) = (gsong.clone(), gctx.clone());
        s.drag_songs(d, tx, slop, move |s: &App| crate::app::drag::Dragging {
                label: song.title.clone(),
                queue_id: ctx.queue_id,
                playlist_row: match &ctx.list {
                    ListRef::Playlist(id) if s.playlist_reorderable(id) => Some((id.clone(), s.playlist_pages.get(id).and_then(Load::ready).map_or(ctx.index, |p| p.original_index(ctx.index)))),
                    _ => None,
                },
                songs: vec![song],
                at: [0.0, 0.0],
                target: None,
                item: None,
            })
    };
    let row_drag = drag_song.clone();
    let grip = el()
        .key("grip")
        .size(12.0, 26.0)
        .absolute(0.0, (super::theme::ROW_H - 26.0) / 2.0)
        .center()
        .cursor(Cursor::Grab)
        .label(tr("Drag"))
        .group_opacity(0.0, 0.7)
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| drag_song(s, d, tx, 0.0))
        .child(icon(&icons::GRIP, 12.0).color(t.text3));
    // Where a dragged song would land: a line above this row.
    let drop_here = s.drag.as_ref().and_then(|d| d.target.as_ref()).is_some_and(|tg| match (tg, &ctx.list) {
        (crate::app::drag::Target::QueueRow(q), _) => ctx.queue_id == Some(*q),
        (crate::app::drag::Target::PlaylistRow(i), ListRef::Playlist(id)) => s.playlist_pages.get(id).and_then(Load::ready).is_some_and(|p| p.original_index(ctx.index) == *i),
        _ => false,
    });
    let mut r = row()
        .key(key)
        .h(super::theme::ROW_H)
        .px(12.0)
        .gap(12.0)
        .center_y()
        .radius(8.0)
        .hover(t.hover)
        .hover_group()
        .fill(if current { t.accent_soft.alpha(t.accent_soft.a * 0.55) } else { Color::TRANSPARENT })
        .role("row")
        .label(format!("{} by {}", song.title, song.artist_line()))
        .child(grip)
        .child(el().size(lead_w, 36.0).center().child(lead).child(play))
        .child(titles);
    if ctx.queue_id.is_some() {
        r = r.on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| row_drag(s, d, tx, 4.0));
    }
    if drop_here {
        r = r.child(el().absolute(0.0, -1.0).size(w - 4.0, 2.0).radius(1.0).fill(t.accent));
    }
    if ctx.show_album && w > 640.0 {
        let album_id = song.album_id.clone();
        r = r.child(
            text(song.album.clone())
                .font(ty::SMALL)
                .color(t.text2)
                .truncate()
                .w((w * 0.28).min(280.0))
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut App| s.navigate(Route::Album(album_id.clone()))),
        );
    }
    // In mixed lists, a fixed slot keeps the columns lined up; an album page says it once.
    if ctx.show_album && w > 520.0 {
        let badge = song.is_hi_res().then(|| el().px(5.0).py(2.0).radius(4.0).fill(t.accent_soft).child(text("HI-RES").font(ty::BADGE).color(t.accent)));
        r = r.child(el().w(52.0).center().children(badge));
    }
    // Wide lists offer the queue's two ends on hover (the queue itself has its own menu).
    if w > 520.0 && ctx.queue_id.is_none() {
        let (first, last) = (song.clone(), song.clone());
        r = r
            .child(row_button("queue-first", &icons::QUEUE_FIRST, tr("Add to Front of Queue"), t).on_press(move |s: &mut App| s.play_next(vec![first.clone()])))
            .child(row_button("queue-last", &icons::QUEUE_LAST, tr("Add to End of Queue"), t).on_press(move |s: &mut App| s.add_to_queue(vec![last.clone()])));
    }
    let star_id = id.clone();
    let heart = el()
        .key("heart")
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .label(if starred { tr("Unfavorite") } else { tr("Favorite") })
        .on_press(move |s: &mut App| s.toggle_star(StarKind::Song, &star_id, starred))
        .child(icon(if starred { &icons::HEART_FILL } else { &icons::HEART }, 15.0).color(if starred { t.accent } else { t.text2 }));
    let heart = if starred { heart } else { heart.group_opacity(0.0, 1.0) };
    let more_ctx = ctx.clone();
    let more_song = song.clone();
    let more = el()
        .key("more")
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .label(tr("More"))
        .group_opacity(0.0, 1.0)
        .on_press_tx(move |s: &mut App, tx: &mut Tx| {
            let key = match more_ctx.queue_id {
                Some(q) => format!("q-{q}/more"),
                None => format!("row-{}-{}/more", more_ctx.index, more_song.id),
            };
            song_menu(s, &more_song, &more_ctx, key.as_str(), tx);
        })
        .child(icon(&icons::MORE, 15.0).color(t.text2));
    r = r.child(heart).child(text(crate::app::playback::fmt_time(song.duration as f64)).font(ty::NUM_BODY).color(t.text3).w(44.0)).child(more);
    let play_ctx = ctx.clone();
    let menu_ctx = ctx;
    let menu_song = song.clone();
    r.on_double_press(move |s: &mut App| s.play_list_at(&play_ctx.list, play_ctx.index, &id))
        .on_secondary_press(move |s: &mut App, p: PointerPress, tx: &mut Tx| song_menu(s, &menu_song, &menu_ctx, p, tx))
}

/// A small round button that shows while its row is hovered.
fn row_button(key: &str, ic: &'static rune::Icon, label: &str, t: &Theme) -> El {
    el().key(key)
        .size(28.0, 28.0)
        .center()
        .radius(14.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label)
        .help(label)
        .group_opacity(0.0, 1.0)
        .child(icon(ic, 15.0).color(t.text2))
}

/// The song menu: play, the queue's front or end, radio, go to, playlists, favourite, rating,
/// remove.
pub fn song_menu(s: &mut App, song: &Song, ctx: &RowCtx, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    let starred = s.is_starred(&song.id, song.is_starred());
    let rating = s.rating(&song.id, song.user_rating);
    let mut lists = PopupMenu::new().item(PopupItem::new("pl-new", tr("New Playlist…"))).separator();
    if let Some(pls) = s.playlists.ready() {
        for p in pls.iter().filter(|p| p.editable(&s.settings.user)) {
            lists = lists.item(PopupItem::new(format!("pl:{}", p.id), p.name.clone()));
        }
    }
    let mut stars = PopupMenu::new();
    for n in 0..=5u8 {
        let label = if n == 0 { tr("No rating").to_string() } else { "★".repeat(n as usize) };
        stars = stars.item(PopupItem::new(format!("rate:{n}"), label).checked(rating == n));
    }
    let in_queue = ctx.queue_id.is_some();
    let mut menu = PopupMenu::new()
        .item(PopupItem::new("play", tr("Play")))
        .item(PopupItem::new("next", if in_queue { tr("Move to Front of Queue") } else { tr("Add to Front of Queue") }))
        .item(PopupItem::new("queue", if in_queue { tr("Move to End of Queue") } else { tr("Add to End of Queue") }))
        .separator()
        .item(PopupItem::new("radio", tr("Start Radio")))
        .separator()
        .item(PopupItem::new("album", tr("Go to Album")).enabled(!song.album_id.is_empty()))
        .item(PopupItem::new("artist", tr("Go to Artist")).enabled(!song.artist_id.is_empty()))
        .separator()
        .submenu(tr("Add to Playlist"), lists)
        .item(PopupItem::new("star", if starred { tr("Remove from Favorites") } else { tr("Add to Favorites") }))
        .submenu(tr("Rating"), stars)
        .separator()
        .item(PopupItem::new("share", tr("Copy Share Link")))
        .item(PopupItem::new("info", tr("Song Info")));
    if let ListRef::Playlist(p) = &ctx.list
        && s.playlist_editable(p)
    {
        menu = menu.separator().item(PopupItem::new("remove-pl", tr("Remove from Playlist")));
    }
    if ctx.queue_id.is_some() {
        menu = menu.separator().item(PopupItem::new("remove-q", tr("Remove from Queue")));
    }
    let song = song.clone();
    let ctx = ctx.clone();
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| {
        let Some(id) = picked else { return };
        match id {
            "play" => s.play_list_at(&ctx.list, ctx.index, &song.id),
            "next" => match ctx.queue_id {
                Some(q) => s.move_up_next(q),
                None => s.play_next(vec![song.clone()]),
            },
            "queue" => match ctx.queue_id {
                Some(q) => s.move_to_end(q),
                None => s.add_to_queue(vec![song.clone()]),
            },
            "radio" => s.start_radio(song.clone()),
            "album" => s.navigate(Route::Album(song.album_id.clone())),
            "artist" => s.navigate(Route::Artist(song.artist_id.clone())),
            "pl-new" => s.new_playlist(vec![song.clone()]),
            "star" => s.toggle_star(StarKind::Song, &song.id, starred),
            "share" => s.share(&song.id, &song.title),
            "info" => s.show_song_info(song.clone()),
            "remove-pl" => {
                if let ListRef::Playlist(p) = &ctx.list {
                    // The row's place in the view; the server counts in the playlist's own order.
                    let index = s.playlist_pages.get(p).and_then(Load::ready).map_or(ctx.index, |pl| pl.original_index(ctx.index));
                    s.remove_from_playlist(p, index);
                }
            }
            "remove-q" => {
                if let Some(q) = ctx.queue_id {
                    s.remove_from_queue(q);
                }
            }
            other => {
                if let Some(p) = other.strip_prefix("pl:") {
                    s.add_to_playlist(p, vec![song.clone()]);
                } else if let Some(n) = other.strip_prefix("rate:").and_then(|n| n.parse().ok()) {
                    s.set_rating(&song.id, n);
                }
            }
        }
    });
}

/// The album menu, from a tile or a header.
pub fn album_menu(s: &mut App, id: &str, artist_id: &str, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    let mut lists = PopupMenu::new().item(PopupItem::new("pl-new", tr("New Playlist…"))).separator();
    if let Some(pls) = s.playlists.ready() {
        for p in pls.iter().filter(|p| p.editable(&s.settings.user)) {
            lists = lists.item(PopupItem::new(format!("pl:{}", p.id), p.name.clone()));
        }
    }
    let server_rating = s.album_pages.get(id).and_then(Load::ready).map_or(0, |a| a.user_rating);
    let rating = s.rating(id, server_rating);
    let mut stars = PopupMenu::new();
    for n in 0..=5u8 {
        let label = if n == 0 { tr("No rating").to_string() } else { "★".repeat(n as usize) };
        stars = stars.item(PopupItem::new(format!("rate:{n}"), label).checked(rating == n));
    }
    let menu = PopupMenu::new()
        .item(PopupItem::new("play", tr("Play")))
        .item(PopupItem::new("shuffle", tr("Shuffle")))
        .item(PopupItem::new("next", tr("Add to Front of Queue")))
        .item(PopupItem::new("queue", tr("Add to End of Queue")))
        .separator()
        .item(PopupItem::new("radio", tr("Start Radio")))
        .item(PopupItem::new("artist", tr("Go to Artist")).enabled(!artist_id.is_empty()))
        .separator()
        .submenu(tr("Add to Playlist"), lists)
        .submenu(tr("Rating"), stars)
        .item(PopupItem::new("download", if s.offline.has_album(id) { tr("Remove Download") } else { tr("Download") }))
        .item(PopupItem::new("share", tr("Copy Share Link")));
    let menu = match s.album_pages.get(id).and_then(Load::ready) {
        Some(a) if !a.artist.is_empty() => menu.submenu(tr("Open On"), web_links(&a.artist, Some(&a.name), &a.music_brainz_id)),
        _ => menu,
    };
    let (id, artist_id) = (id.to_string(), artist_id.to_string());
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, tx| {
        let Some(pick) = picked else { return };
        match pick {
            "play" => s.play_album(&id, false),
            "shuffle" => s.play_album(&id, true),
            "next" => s.with_album_songs(&id, |s, songs| s.play_next(songs)),
            "queue" => s.with_album_songs(&id, |s, songs| s.add_to_queue(songs)),
            "radio" => s.with_album_songs(&id, |s, songs| {
                if let Some(first) = songs.into_iter().next() {
                    s.start_radio(first);
                }
            }),
            "artist" => s.navigate(Route::Artist(artist_id.clone())),
            "share" => {
                let name = s.album_pages.get(&id).and_then(Load::ready).map_or_else(|| tr("this album").to_string(), |a| a.name.clone());
                s.share(&id, &name)
            }
            "download" => s.toggle_album_download(&id),
            "pl-new" => s.with_album_songs(&id, |s, songs| s.new_playlist(songs)),
            other => {
                if let Some(url) = other.strip_prefix("open:") {
                    let _ = tx.open_url(url);
                } else if let Some(p) = other.strip_prefix("pl:").map(str::to_string) {
                    s.with_album_songs(&id, move |s, songs| s.add_to_playlist(&p, songs));
                } else if let Some(n) = other.strip_prefix("rate:").and_then(|n| n.parse().ok()) {
                    s.set_rating(&id, n);
                }
            }
        }
    });
}

/// Where an album (`album` given) or an artist is on the web: Last.fm, and MusicBrainz (its page
/// when the tags name it, a search when they don't). Items are `open:<address>`.
pub fn web_links(artist: &str, album: Option<&str>, mbid: &str) -> PopupMenu {
    use crate::subsonic::encode;
    let lastfm = match album {
        Some(a) => format!("https://www.last.fm/music/{}/{}", encode(artist), encode(a)),
        None => format!("https://www.last.fm/music/{}", encode(artist)),
    };
    let mb = match (album, mbid.is_empty()) {
        (Some(_), false) => format!("https://musicbrainz.org/release/{}", encode(mbid)),
        (None, false) => format!("https://musicbrainz.org/artist/{}", encode(mbid)),
        (Some(a), true) => format!("https://musicbrainz.org/search?type=release&query={}", encode(&format!("{a} {artist}"))),
        (None, true) => format!("https://musicbrainz.org/search?type=artist&query={}", encode(artist)),
    };
    PopupMenu::new().item(PopupItem::new(format!("open:{lastfm}"), "Last.fm")).item(PopupItem::new(format!("open:{mb}"), "MusicBrainz"))
}

/// Five stars to rate an album or artist (`id`) by; the lit star again clears the rating.
pub fn rating_stars(key: &str, id: &str, rating: u8, t: &Theme) -> El {
    let mut r = row().key(key).gap(2.0).center_y().role("group").label(if rating == 0 { tr("Not rated").to_string() } else { trf("Rated {rating} of 5", &[("rating", &rating)]) });
    for n in 1..=5u8 {
        let lit = n <= rating;
        let id = id.to_string();
        r = r.child(
            el().key(format!("{key}-{n}"))
                .size(22.0, 22.0)
                .center()
                .cursor(Cursor::Pointer)
                .role("button")
                .label(format!("{n} stars"))
                .help(if n == rating { tr("Clear the rating").to_string() } else { trf("Rate {n} of 5", &[("n", &n)]) })
                .hover_group()
                .on_press(move |s: &mut App| s.set_rating(&id, if n == rating { 0 } else { n }))
                .child(icon(if lit { &icons::STAR_FILL } else { &icons::STAR }, 15.0).color(if lit { t.accent } else { t.text3 }).group_color(if lit { t.accent } else { t.text })),
        );
    }
    r
}

/// A section's title with an optional action on the right.
pub fn section_title(title: &str, action: Option<El>, t: &Theme) -> El {
    let mut r = row().w_full().center_y().justify_between().mb(14.0).child(text(title).font(ty::TITLE).color(t.text));
    if let Some(a) = action {
        r = r.child(a);
    }
    r
}

/// A small text link ("See all").
pub fn link(key: &str, label: &str, t: &Theme) -> El {
    text(label).key(key).font(ty::SMALL_STRONG).color(t.text2).cursor(Cursor::Pointer).hover_group().group_color(t.text)
}

/// A spinner stand-in: a soft pulsing line of text.
pub fn loading(t: &Theme, what: &str) -> El {
    row().w_full().py(60.0).center().child(text(what).font(ty::BODY).color(t.text3).looping(rune_motion_pulse()))
}

fn rune_motion_pulse() -> rune::LoopSpec {
    rune::LoopSpec::opacity(1.4, 0.0, 0.35, 1.0)
}

pub fn error_box(t: &Theme, msg: &str) -> El {
    col().w_full().py(60.0).gap(6.0).items_center().child(text(tr("Something went wrong")).font(ty::HEADING).color(t.text)).child(text(msg.to_string()).font(ty::SMALL).color(t.text3))
}

pub fn empty(t: &Theme, title: &str, detail: &str) -> El {
    col().w_full().py(70.0).gap(6.0).items_center().child(text(title.to_string()).font(ty::HEADING).color(t.text2)).child(text(detail.to_string()).font(ty::SMALL).color(t.text3))
}

/// "12 songs, 48 min"
pub fn summary(songs: u32, secs: u32) -> String {
    let n = if songs == 1 { tr("1 song").to_string() } else { trf("{songs} songs", &[("songs", &songs)]) };
    let m = secs / 60;
    if m >= 60 { trf("{n}, {h} hr {m} min", &[("n", &n), ("h", &(m / 60)), ("m", &(m % 60))]) } else { trf("{n}, {m} min", &[("n", &n), ("m", &m)]) }
}
