//! One album, artist, playlist or genre.

use rune::{Color, Cursor, El, PointerPress, PopupItem, PopupMenu, SurfaceFit, Tx, col, el, icon, row, text, text_input};

use super::icons;
use super::pages::{album_grid, grid_dims, list_header, page_header, song_list};
use super::theme::{PAGE_PAD, TILE_GAP, Theme, ty};
use super::widgets::{self, ListRef, RowCtx, album_tile, artist_tile, track_row};
use crate::app::{App, Load, Route};
use crate::i18n::{tr, trf};
use crate::art;
use crate::config::{ListSort, SongSort};
use crate::subsonic::{Album, StarKind};

/// The cover, huge and blurred, washing the top of a page in its colours.
fn backdrop(s: &App, cover_id: &str, h: f32, t: &Theme) -> El {
    let tint = s.art.tint(cover_id);
    // From the window's top, under the frosted bar.
    let top = super::theme::TOPBAR_H;
    let base = el().pin(Some(0.0), Some(-top), Some(0.0), None).h(h + top).clip_rounded(0.0);
    let img = s.art.get(s.client.as_ref(), cover_id, art::BACKDROP).filter(|i| i.is_ready());
    let wash = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).linear_gradient(std::f32::consts::PI, [
        (0.0, t.wash(tint, 0.5)),
        (0.55, t.bg.alpha(0.55)),
        (1.0, t.bg),
    ]);
    match img {
        Some(img) => base
            .child(el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(img.pixels(), SurfaceFit::Fill).opacity(if t.dark { 0.55 } else { 0.45 }))
            .child(wash),
        None => base.child(wash),
    }
}

fn hero(s: &App, cover: El, caption: &str, title: &str, lines: Vec<El>, buttons: El, cover_id: &str, t: &Theme) -> El {
    let mut info = col().grow(1.0).min_w(0.0).gap(6.0).justify_end().child(text(caption.to_string()).font(ty::CAPTION).color(t.text2));
    info = info.child(text(title.to_string()).font(ty::HERO).color(t.text).max_lines(2));
    for l in lines {
        info = info.child(l);
    }
    info = info.child(buttons.mt(14.0));
    el().w_full()
        .child(backdrop(s, cover_id, 360.0, t))
        .child(row().w_full().px(PAGE_PAD).pt(16.0).pb(30.0).gap(28.0).items_end().child(cover.shadow(18.0, 44.0, t.shadow)).child(info))
}

fn heart_button(key: &str, starred: bool, t: &Theme) -> El {
    el().key(key)
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .fill(t.field)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .label(if starred { tr("Remove from Favorites") } else { tr("Add to Favorites") })
        .help(if starred { tr("Remove from Favorites") } else { tr("Add to Favorites") })
        .child(icon(if starred { &icons::HEART_FILL } else { &icons::HEART }, 16.0).color(if starred { t.accent } else { t.text }))
}

/// Download (or remove) a list for offline listening; shows how far a download has got.
fn download_button(s: &App, key: &str, id: &str, playlist: bool, t: &Theme) -> El {
    let list = if playlist { s.offline.index.playlists.iter().find(|l| l.id == id) } else { s.offline.index.albums.iter().find(|l| l.id == id) };
    let (ic, color, label) = match list {
        None => (&icons::DOWNLOAD, t.text, tr("Download").to_string()),
        Some(l) => {
            let (have, all) = s.offline.progress(l);
            if have >= all { (&icons::DOWNLOADED, t.accent, tr("Downloaded · click to remove").to_string()) } else { (&icons::DOWNLOAD, t.accent, trf("Downloading: {have} of {all}", &[("have", &have), ("all", &all)])) }
        }
    };
    let id = id.to_string();
    el().key(key)
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .fill(t.field)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(label.clone())
        .help(label)
        .on_press(move |s: &mut App| if playlist { s.toggle_playlist_download(&id) } else { s.toggle_album_download(&id) })
        .child(icon(ic, 17.0).color(color))
}

fn round_more(key: &str, t: &Theme) -> El {
    el().key(key).size(36.0, 36.0).radius(18.0).center().fill(t.field).hover(t.hover).cursor(Cursor::Pointer).label(tr("More")).help(tr("More")).child(icon(&icons::MORE, 16.0).color(t.text))
}

pub fn album(s: &App, id: &str, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let a = match s.album_pages.get(id) {
        Some(Load::Ready(a)) => a,
        Some(Load::Failed(e)) => return widgets::error_box(t, e),
        _ => return widgets::loading(t, tr("Loading…")),
    };
    let cover_pt = if w > 900.0 { 232.0 } else { 180.0 };
    let starred = s.is_starred(&a.id, a.starred.is_some());
    let first = a.songs.first();
    let caption = if a.songs.iter().all(|x| x.is_hi_res()) && !a.songs.is_empty() { tr("HI-RES ALBUM") } else { tr("ALBUM") };
    let artist_id = a.artist_id.clone();
    let artist = text(a.artist.clone()).font(ty::HEADING).color(t.text).cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(Route::Artist(artist_id.clone())));
    let mut meta = vec![];
    if a.year > 0 {
        meta.push(a.year.to_string());
    }
    if !a.genre.is_empty() {
        meta.push(a.genre.clone());
    }
    meta.push(widgets::summary(a.song_count.max(a.songs.len() as u32), a.duration));
    let mut lines = vec![artist, text(meta.join(" · ")).font(ty::SMALL).color(t.text2)];
    let mut badges = row().gap(14.0).center_y().mt(4.0);
    if let Some(f) = first {
        badges = badges.child(widgets::quality_badge(f, t));
    }
    lines.push(badges.child(widgets::rating_stars("album-rating", &a.id, s.rating(&a.id, a.user_rating), t)));
    let (pid, sid, hid) = (a.id.clone(), a.id.clone(), a.id.clone());
    let (mid, martist) = (a.id.clone(), a.artist_id.clone());
    let buttons = row()
        .gap(10.0)
        .center_y()
        .child(widgets::pill("album-play", tr("Play"), Some(&icons::PLAY), true, t).on_press(move |s: &mut App| s.play_album(&pid, false)))
        .child(widgets::pill("album-shuffle", tr("Shuffle"), Some(&icons::SHUFFLE), false, t).on_press(move |s: &mut App| s.play_album(&sid, true)))
        .child(heart_button("album-heart", starred, t).on_press(move |s: &mut App| s.toggle_star(StarKind::Album, &hid, starred)))
        .child(download_button(s, "album-download", &a.id, false, t))
        .child(round_more("album-more", t).on_press_tx(move |s: &mut App, tx: &mut Tx| widgets::album_menu(s, &mid, &martist, "album-more", tx)));
    // Drag the cover onto a playlist or the queue to add the whole album.
    let (dsongs, dname) = (a.songs.clone(), a.name.clone());
    let cover = widgets::cover(s, &a.cover_art, cover_pt, 10.0, t).key("album-cover").cursor(Cursor::Grab).help(tr("Drag to a playlist or the queue")).on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| {
        let (songs, label) = (dsongs.clone(), dname.clone());
        s.on_drag_songs(d, tx, move |_| crate::app::drag::Dragging { songs, label, queue_id: None, playlist_row: None, at: [0.0, 0.0], target: None, item: None })
    });
    let mut page = col().w_full().pb(48.0).child(hero(s, cover, caption, &a.name, lines, buttons, &a.cover_art, t));
    let discs: std::collections::BTreeSet<u32> = a.songs.iter().map(|x| x.disc_number.max(1)).collect();
    let mut list = col().px(PAGE_PAD).child(list_header(inner, false, t));
    for (i, song) in a.songs.iter().enumerate() {
        if discs.len() > 1 && (i == 0 || a.songs[i - 1].disc_number != song.disc_number) {
            list = list.child(
                row().h(40.0).px(12.0).gap(10.0).center_y().mt(if i == 0 { 0.0 } else { 12.0 }).child(icon(&icons::ALBUM, 14.0).color(t.text3)).child(text(trf("Disc {n}", &[("n", &song.disc_number.max(1))])).font(ty::SMALL_STRONG).color(t.text2)),
            );
        }
        let number = (song.track > 0).then_some(song.track).or(Some(i as u32 + 1));
        list = list.child(track_row(s, song, RowCtx { list: ListRef::Album(a.id.clone()), index: i, number, show_cover: false, show_album: false, queue_id: None }, t, inner));
    }
    page = page.child(list);
    if let Some(Load::Ready(artist)) = s.artist_pages.get(&a.artist_id) {
        let more: Vec<&Album> = artist.artist.albums.iter().filter(|x| x.id != a.id).collect();
        if !more.is_empty() {
            let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(more.into_iter().map(|x| album_tile(s, x, 158.0, t, Some(if x.year > 0 { x.year.to_string() } else { String::new() }))));
            page = page.child(
                col().w_full().pt(36.0).child(el().px(PAGE_PAD).child(widgets::section_title(&trf("More by {artist}", &[("artist", &a.artist)]), None, t))).child(el().key("more-by").w_full().scroll_x().child(tiles)),
            );
        }
    }
    page
}

/// Last.fm biographies come as HTML with a "Read more" link: plain text, without it.
fn plain(bio: &str) -> String {
    let mut out = String::with_capacity(bio.len());
    let mut in_tag = false;
    for c in bio.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'");
    out.split("Read more on Last.fm").next().unwrap_or("").trim().to_string()
}

pub fn artist(s: &App, id: &str, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let page_data = match s.artist_pages.get(id) {
        Some(Load::Ready(a)) => a,
        Some(Load::Failed(e)) => return widgets::error_box(t, e),
        _ => return widgets::loading(t, tr("Loading…")),
    };
    let a = &page_data.artist;
    let starred = s.is_starred(&a.id, a.starred.is_some());
    let pic_pt = 196.0;
    let cover_id = if a.cover_art.is_empty() { a.albums.first().map(|x| x.cover_art.clone()).unwrap_or_default() } else { a.cover_art.clone() };
    let size = art::bucket(pic_pt, s.scale.get());
    let pic = el().size(pic_pt, pic_pt).radius(pic_pt / 2.0).clip_rounded(pic_pt / 2.0).fill(t.placeholder_for(&a.id)).center();
    let pic = match s.art.get(s.client.as_ref(), &cover_id, size).filter(|i| i.is_ready()) {
        Some(img) => pic.child(el().w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill)),
        None => pic.child(icon(&icons::ARTIST, 64.0).color(t.text3)),
    };
    let songs_n: u32 = a.albums.iter().map(|x| x.song_count).sum();
    let lines = vec![
        text(trf("{albums} albums · {songs} songs", &[("albums", &a.albums.len()), ("songs", &songs_n)])).font(ty::SMALL).color(t.text2),
        widgets::rating_stars("artist-rating", &a.id, s.rating(&a.id, a.user_rating), t).mt(4.0),
    ];
    let (rid, rname, hid) = (a.id.clone(), a.name.clone(), a.id.clone());
    let top_id = a.id.clone();
    let buttons = row()
        .gap(10.0)
        .center_y()
        .child(widgets::pill("artist-play", tr("Play"), Some(&icons::PLAY), true, t).on_press(move |s: &mut App| {
            let (songs, name) = s.list_songs(&ListRef::ArtistTop(top_id.clone()));
            s.play_songs(songs, 0, name, false);
        }))
        .child(widgets::pill("artist-radio", tr("Radio"), Some(&icons::RADIO), false, t).on_press(move |s: &mut App| s.artist_radio(&rid, &rname)))
        .child(heart_button("artist-heart", starred, t).on_press(move |s: &mut App| s.toggle_star(StarKind::Artist, &hid, starred)))
        .child(round_more("artist-more", t).on_press_tx({
            let (name, mbid) = (a.name.clone(), a.music_brainz_id.clone());
            move |_: &mut App, tx: &mut Tx| {
                let menu = PopupMenu::new().submenu(tr("Open On"), widgets::web_links(&name, None, &mbid));
                tx.popup_menu(menu, "artist-more", |_: &mut App, picked, tx| {
                    if let Some(url) = picked.and_then(|p| p.strip_prefix("open:")) {
                        let _ = tx.open_url(url);
                    }
                });
            }
        }));
    let mut page = col().w_full().pb(48.0).child(hero(s, pic, tr("ARTIST"), &a.name, lines, buttons, &cover_id, t));
    if !page_data.top.is_empty() {
        let mut list = col().px(PAGE_PAD).pb(30.0).child(widgets::section_title(if page_data.top_is_popular { tr("Top songs") } else { tr("Songs") }, None, t));
        for (i, song) in page_data.top.iter().take(5).enumerate() {
            list = list.child(track_row(s, song, RowCtx { list: ListRef::ArtistTop(a.id.clone()), index: i, number: Some(i as u32 + 1), show_cover: true, show_album: true, queue_id: None }, t, inner));
        }
        page = page.child(list);
    }
    if !a.albums.is_empty() {
        let (cols, tile) = grid_dims(inner, 158.0);
        let mut grid = col().gap(26.0);
        for chunk in a.albums.chunks(cols) {
            grid = grid.child(row().gap(TILE_GAP).children(chunk.iter().map(|x| album_tile(s, x, tile, t, Some(if x.year > 0 { x.year.to_string() } else { String::new() })))));
        }
        page = page.child(col().px(PAGE_PAD).pb(30.0).child(widgets::section_title(tr("Albums"), None, t)).child(grid));
    }
    if !page_data.info.similar.is_empty() {
        let tiles = row().gap(TILE_GAP).px(PAGE_PAD).children(page_data.info.similar.iter().filter(|x| !x.id.is_empty()).map(|x| artist_tile(s, x, 128.0, t)));
        page = page.child(col().w_full().pb(30.0).child(el().px(PAGE_PAD).child(widgets::section_title(tr("Similar artists"), None, t))).child(el().key("similar").w_full().scroll_x().child(tiles)));
    }
    let bio = plain(&page_data.info.biography);
    if !bio.is_empty() {
        page = page.child(
            col().px(PAGE_PAD).child(widgets::section_title(tr("About"), None, t)).child(text(bio).font(ty::BODY.lh(21.0)).color(t.text2).wrap().max_lines(6).max_w(760.0)),
        );
    }
    page
}

pub fn playlist(s: &App, id: &str, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let p = match s.playlist_pages.get(id) {
        Some(Load::Ready(p)) => p,
        Some(Load::Failed(e)) => return widgets::error_box(t, e),
        _ => return widgets::loading(t, tr("Loading…")),
    };
    let cover_pt = if w > 900.0 { 232.0 } else { 180.0 };
    let cover = if p.cover_art.is_empty() {
        el().size(cover_pt, cover_pt).radius(10.0).fill(t.placeholder_for(&p.id)).center().child(icon(&icons::PLAYLIST, 64.0).color(t.text3))
    } else {
        widgets::cover(s, &p.cover_art, cover_pt, 10.0, t)
    };
    let renaming = s.renaming.as_ref().filter(|(rid, _)| rid == &p.id);
    let title: El = match renaming {
        Some((_, edit)) => text_input(edit, ty::DISPLAY).selection_color(t.selection)
            .key("rename")
            .single_line()
            .on_edit(|s: &mut App| match s.renaming.as_mut() {
                Some((_, e)) => e,
                None => &mut s.search,
            })
            .on_submit(|s: &mut App, _| s.commit_rename())
            .color(t.text)
            .w(inner.min(560.0))
            .px(8.0)
            .radius(8.0)
            .fill(t.field)
            .focus_within_ring(2.0, 0.0, t.accent),
        None => text(p.name.clone()).font(ty::HERO).color(t.text).max_lines(2),
    };
    let smart = p.is_smart(&s.settings.user);
    let caption = if smart { tr("SMART PLAYLIST") } else { tr("PLAYLIST") };
    let mut info = col().grow(1.0).min_w(0.0).gap(6.0).justify_end().child(text(caption).font(ty::CAPTION).color(t.text2)).child(title);
    if !p.comment.is_empty() {
        info = info.child(text(p.comment.clone()).font(ty::BODY).color(t.text2).max_lines(2));
    }
    let owner = if p.owner.is_empty() || p.owner == s.settings.user { tr("You").to_string() } else { p.owner.clone() };
    info = info.child(text(trf("{owner} · {summary}", &[("owner", &owner), ("summary", &widgets::summary(p.song_count.max(p.songs.len() as u32), p.duration))])).font(ty::SMALL).color(t.text2));
    if smart {
        info = info.child(
            row()
                .gap(6.0)
                .center_y()
                .child(icon(&icons::SMART, 13.0).color(t.accent))
                .child(text(tr("Updates by itself from rules on the server. Its songs can't be edited here.")).font(ty::SMALL).color(t.text3).wrap().max_w(460.0)),
        );
    } else if !p.editable(&s.settings.user) {
        info = info.child(text(tr("Read-only: only its owner can change it.")).font(ty::SMALL).color(t.text3));
    }
    let (play_id, shuf_id, more_id, more_name) = (p.id.clone(), p.id.clone(), p.id.clone(), p.name.clone());
    let buttons = row()
        .gap(10.0)
        .center_y()
        .child(widgets::pill("pl-play", tr("Play"), Some(&icons::PLAY), true, t).on_press(move |s: &mut App| s.play_list(&ListRef::Playlist(play_id.clone()), false)))
        .child(widgets::pill("pl-shuffle", tr("Shuffle"), Some(&icons::SHUFFLE), false, t).on_press(move |s: &mut App| s.play_list(&ListRef::Playlist(shuf_id.clone()), true)))
        .child(download_button(s, "pl-download", &p.id, true, t))
        .child(round_more("pl-more", t).on_press_tx(move |s: &mut App, tx: &mut Tx| playlist_menu(s, &more_id, &more_name, "pl-more", tx)))
        .child(el().w(6.0))
        .child(sort_picker(&p.id, s.playlist_sort(&p.id), t))
        .child(reverse_button(&p.id, s.playlist_sort(&p.id), t));
    info = info.child(buttons.mt(14.0));
    let head = el().w_full().child(backdrop(s, &p.cover_art, 360.0, t)).child(row().w_full().px(PAGE_PAD).pt(16.0).pb(30.0).gap(28.0).items_end().child(cover.shadow(18.0, 44.0, t.shadow)).child(info));
    let mut page = col().w_full().pb(48.0).child(head);
    if p.songs.is_empty() {
        return page.child(if smart { widgets::empty(t, tr("No songs match yet"), tr("Its rules pick songs as your library grows.")) } else { widgets::empty(t, tr("This playlist is empty"), tr("Add songs from their ⋯ menu.")) });
    }
    let query = s.playlist_query(&p.id);
    let mut bar = row().w_full().px(PAGE_PAD).pb(12.0).gap(12.0).center_y().child(find_field(s, inner.min(320.0), t));
    if !query.is_empty() {
        let found = trf("{shown} of {total} songs", &[("shown", &p.shown_count().to_string()), ("total", &p.songs.len().to_string())]);
        bar = bar.child(text(found).font(ty::SMALL).color(t.text2));
    }
    page = page.child(bar);
    if p.shown_count() == 0 {
        return page.child(widgets::empty(t, tr("No songs found"), &trf("Nothing in this playlist matches “{query}”.", &[("query", &query)])));
    }
    let key = p.id.clone();
    let get = super::pages::song_getter(move |s: &App, i| s.playlist_pages.get(&key).and_then(Load::ready).and_then(|p| p.shown(i)));
    page = page.child(col().px(PAGE_PAD).child(list_header(inner, true, t)).child(song_list("pl-songs", ListRef::Playlist(p.id.clone()), p.shown_count(), inner, t, get, true, None)));
    page
}

/// Looks for songs in the playlist shown, by their title, artists or album.
fn find_field(s: &App, w: f32, t: &Theme) -> El {
    let mut field = row()
        .key("pl-find-box")
        .w(w)
        .h(34.0)
        .pl(10.0)
        .pr(4.0)
        .gap(8.0)
        .center_y()
        .radius(9.0)
        .fill(t.field)
        .focus_within_ring(2.0, 0.0, t.accent)
        .child(icon(&icons::SEARCH, 14.0).color(t.text3))
        .child(
            text_input(&s.playlist_find, ty::BODY).selection_color(t.selection)
                .key("pl-find")
                .single_line()
                .on_edit(|s: &mut App| &mut s.playlist_find)
                .on_input_change(|s: &mut App, _| s.playlist_find_changed())
                .placeholder(tr("Search in Playlist"), t.text3)
                .label(tr("Search in Playlist"))
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        );
    if !s.playlist_find.text.is_empty() {
        field = field.child(widgets::icon_button("pl-find-clear", &icons::CLOSE, 12.0, t.text2, t, tr("Clear Search")).on_press(|s: &mut App| s.clear_playlist_find()));
    }
    field
}

/// How the playlist shows its songs: its own order or sorted (the view only).
fn sort_picker(id: &str, sort: ListSort, t: &Theme) -> El {
    let id = id.to_string();
    row()
        .key("pl-sort")
        .h(36.0)
        .px(14.0)
        .gap(7.0)
        .center_y()
        .radius(18.0)
        .fill(t.field)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("combobox")
        .label(tr("Sort songs"))
        .help(tr("Sort the songs shown (the playlist itself keeps its order)"))
        .on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let items = SongSort::ALL.map(|k| PopupItem::new(k.id(), k.label()).checked(k == sort.by));
            let id = id.clone();
            tx.popup_menu(PopupMenu::new().items(items), "pl-sort", move |s: &mut App, picked, _| {
                if let Some(by) = picked.and_then(|p| SongSort::ALL.into_iter().find(|k| k.id() == p)) {
                    let reverse = s.playlist_sort(&id).reverse;
                    s.set_playlist_sort(&id, ListSort { by, reverse });
                }
            });
        })
        .child(text(sort.by.label()).font(ty::SMALL_STRONG).color(t.text))
        .child(icon(&icons::CHEVRON_DOWN, 12.0).color(t.text2))
}

/// Shows the songs back to front (the view only).
fn reverse_button(id: &str, sort: ListSort, t: &Theme) -> El {
    let id = id.to_string();
    let label = if sort.reverse { tr("Reversed: show in order") } else { tr("Reverse the order") };
    el().key("pl-reverse")
        .size(36.0, 36.0)
        .radius(18.0)
        .center()
        .fill(if sort.reverse { t.accent_soft } else { t.field })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("switch")
        .checked(sort.reverse)
        .label(label)
        .help(label)
        .on_press(move |s: &mut App| {
            let cur = s.playlist_sort(&id);
            s.set_playlist_sort(&id, ListSort { reverse: !cur.reverse, ..cur });
        })
        .child(icon(&icons::SORT, 16.0).color(if sort.reverse { t.accent } else { t.text }))
}

pub fn playlist_menu(s: &mut App, id: &str, name: &str, anchor: impl Into<rune::PopupAnchor>, tx: &mut Tx) {
    let editable = s.playlist_editable(id);
    let mut menu = PopupMenu::new()
        .item(PopupItem::new("next", tr("Add to Front of Queue")))
        .item(PopupItem::new("queue", tr("Add to End of Queue")))
        .separator()
        .item(PopupItem::new("download", if s.offline.has_playlist(id) { tr("Remove Download") } else { tr("Download") }))
        .item(PopupItem::new("share", tr("Copy Share Link")));
    let current = s.folder_of(id).map(|f| f.id.clone());
    menu = menu.submenu(tr("Move to Folder"), move_to_folder_menu(s, None, current.as_deref()));
    if editable {
        menu = menu
            .separator()
            .item(PopupItem::new("dedupe", tr("Remove Duplicates")))
            .item(PopupItem::new("rename", tr("Rename…")))
            .item(PopupItem::new("delete", trf("Delete “{name}”…", &[("name", &name)])));
    }
    let id = id.to_string();
    let name = name.to_string();
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| match picked {
        Some("next") => {
            let (songs, _) = s.list_songs(&ListRef::Playlist(id.clone()));
            s.play_next(songs);
        }
        Some("queue") => {
            let (songs, _) = s.list_songs(&ListRef::Playlist(id.clone()));
            s.add_to_queue(songs);
        }
        Some("share") => s.share(&id, &name),
        Some("download") => s.toggle_playlist_download(&id),
        Some("rename") => {
            let mut e = rune::TextEdit::new(&name);
            e.focused = true;
            s.renaming = Some((id.clone(), e));
            if s.route != Route::Playlist(id.clone()) {
                s.navigate(Route::Playlist(id.clone()));
            }
        }
        Some("dedupe") => s.remove_duplicates(&id),
        Some("delete") => s.ask_delete_playlist(&id, &name),
        Some("folder-new") => drop(s.new_folder(Some(&id), None)),
        Some("folder-none") => s.move_to_folder(&id, None),
        Some(other) => {
            if let Some(folder) = other.strip_prefix("folder:") {
                s.move_to_folder(&id, Some(folder));
            }
        }
        _ => {}
    });
}

/// "Move to Folder": every folder (by its path, `current` checked) but `except` and the
/// folders in it, then a new folder, and out of the folder.
fn move_to_folder_menu(s: &App, except: Option<&str>, current: Option<&str>) -> PopupMenu {
    let mut folders = PopupMenu::new();
    let choices = s.folder_choices(except);
    for (id, path) in &choices {
        folders = folders.item(PopupItem::new(format!("folder:{id}"), path.clone()).checked(current == Some(id.as_str())));
    }
    if !choices.is_empty() {
        folders = folders.separator();
    }
    folders.item(PopupItem::new("folder-new", tr("New Folder…"))).item(PopupItem::new("folder-none", tr("Out of the Folder")).enabled(current.is_some()))
}

/// A playlist folder's menu: a playlist or folder in it, move it, rename, delete.
pub fn folder_menu(s: &mut App, id: &str, anchor: PointerPress, tx: &mut Tx) {
    let parent = s.folder_parent(id).map(str::to_string);
    let menu = PopupMenu::new()
        .item(PopupItem::new("new", tr("New Playlist in Folder")))
        .item(PopupItem::new("new-folder", tr("New Folder in Folder")))
        .submenu(tr("Move to Folder"), move_to_folder_menu(s, Some(id), parent.as_deref()))
        .item(PopupItem::new("rename", tr("Rename…")))
        .separator()
        .item(PopupItem::new("delete", tr("Delete Folder (Keeps Its Playlists)")));
    let id = id.to_string();
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| match picked {
        Some("new") => {
            s.pending_folder = Some(id.clone());
            s.new_playlist(vec![]);
        }
        Some("new-folder") => drop(s.new_folder(None, Some(&id))),
        Some("folder-new") => {
            let made = s.new_folder(None, parent.as_deref());
            s.move_folder(&id, Some(&made));
        }
        Some("folder-none") => drop(s.move_folder(&id, None)),
        Some("rename") => s.start_folder_rename(&id),
        Some("delete") => s.delete_folder(&id),
        Some(other) => {
            if let Some(folder) = other.strip_prefix("folder:") {
                s.move_folder(&id, Some(folder));
            }
        }
        _ => {}
    });
}

pub fn genre(s: &App, g: &str, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let name = g.to_string();
    let shuffle = widgets::pill("genre-shuffle", tr("Shuffle"), Some(&icons::SHUFFLE), true, t).on_press(move |s: &mut App| {
        let g = name.clone();
        let label = name.clone();
        s.fetch(move |c| c.random_songs(150, Some(&g)), move |s, r| match r {
            Ok(songs) => s.play_songs(songs, 0, label, false),
            Err(e) => s.toast(e),
        });
    });
    let page = col().w_full().pb(40.0);
    match s.genre_pages.get(g) {
        Some(Load::Ready(list)) => {
            let key = g.to_string();
            let get = super::pages::getter(move |s: &App| -> &[Album] { s.genre_pages.get(&key).and_then(Load::ready).map_or(&[], |v| v.as_slice()) });
            page.child(page_header(g, Some(trf("{n} albums", &[("n", &list.len())])), Some(shuffle), t)).child(el().px(PAGE_PAD).child(album_grid("genre-grid", list.len(), inner, t, get, None)))
        }
        Some(Load::Failed(e)) => page.child(page_header(g, None, None, t)).child(widgets::error_box(t, e)),
        _ => page.child(page_header(g, None, None, t)).child(widgets::loading(t, tr("Loading…"))),
    }
}

/// Right-click on a playlist in the sidebar.
pub fn sidebar_playlist_menu(s: &mut App, id: &str, name: &str, p: PointerPress, tx: &mut Tx) {
    playlist_menu(s, id, name, p, tx);
}

#[allow(dead_code)]
fn _keep(c: Color) -> Color {
    c
}
