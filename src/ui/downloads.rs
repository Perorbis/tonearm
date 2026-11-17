//! Downloads: albums and playlists kept on this computer, to play without a connection.

use crate::i18n::{tr, trf};
use rune::{Cursor, El, col, el, icon, row, text};

use super::icons;
use super::pages::page_header;
use super::settings::fmt_bytes;
use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets;
use crate::app::{App, Route};
use crate::offline::List;

fn list_row(s: &App, l: &List, playlist: bool, t: &Theme) -> El {
    let (have, all) = s.offline.progress(l);
    let bytes: u64 = l.songs.iter().filter_map(|x| s.offline.index.songs.get(&x.id)).map(|x| x.bytes).sum();
    let state = if have >= all {
        format!("{} · {}", widgets::summary(all as u32, l.songs.iter().map(|x| x.duration).sum()), fmt_bytes(bytes))
    } else if s.offline.queued.is_empty() && !s.offline_mode {
        trf("{have} of {all} songs · paused", &[("have", &have), ("all", &all)])
    } else {
        trf("Downloading: {have} of {all} songs · {bytes}", &[("have", &have), ("all", &all), ("bytes", &fmt_bytes(bytes))])
    };
    let sub = if playlist { tr("Playlist").to_string() } else { l.artist.clone() };
    let (open, play, remove) = (l.id.clone(), l.id.clone(), l.id.clone());
    row()
        .key(format!("dl-{}", l.id))
        .w_full()
        .h(72.0)
        .px(12.0)
        .gap(14.0)
        .center_y()
        .radius(10.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| {
            if !s.offline_mode {
                s.navigate(if playlist { Route::Playlist(open.clone()) } else { Route::Album(open.clone()) });
            }
        })
        .on_double_press(move |s: &mut App| s.play_offline(&play, false))
        .child(widgets::cover(s, &l.cover_art, 52.0, 6.0, t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(2.0)
                .child(text(l.name.clone()).font(ty::BODY_STRONG).color(t.text).truncate())
                .child(text(sub).font(ty::SMALL).color(t.text2).truncate())
                .child(text(state).font(ty::SMALL).color(if have >= all { t.text3 } else { t.accent }).truncate()),
        )
        .child(widgets::icon_button(&format!("dl-play-{}", l.id), &icons::PLAY, 16.0, t.text, t, tr("Play")).on_press({
            let id = l.id.clone();
            move |s: &mut App| s.play_offline(&id, false)
        }))
        .child(widgets::icon_button(&format!("dl-remove-{}", l.id), &icons::CLOSE, 14.0, t.text2, t, tr("Remove download")).on_press(move |s: &mut App| {
            if playlist { s.toggle_playlist_download(&remove) } else { s.toggle_album_download(&remove) }
        }))
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let o = &s.offline;
    let detail = if o.is_empty() {
        None
    } else {
        let songs = o.index.songs.len();
        let rest = if o.queued.is_empty() { String::new() } else { trf(" · {n} to go", &[("n", &o.queued.len())]) };
        Some(trf("{bytes} on disk · {songs} songs{rest}", &[("bytes", &fmt_bytes(o.bytes())), ("songs", &songs), ("rest", &rest)]))
    };
    let mut actions = row().gap(8.0);
    let missing = o.index.albums.iter().chain(&o.index.playlists).any(|l| o.progress(l).0 < l.songs.len());
    if missing && o.queued.is_empty() && !s.offline_mode {
        actions = actions.child(widgets::pill("dl-resume", tr("Resume downloads"), Some(&icons::DOWNLOAD), false, t).on_press(|s: &mut App| s.resume_downloads()));
    }
    let mut page = col().w_full().pb(48.0).child(page_header(tr("Downloads"), detail, Some(actions), t));
    if s.offline_mode {
        page = page.child(
            row()
                .mx(PAGE_PAD)
                .mb(18.0)
                .padding(14.0)
                .gap(10.0)
                .center_y()
                .radius(10.0)
                .fill(t.accent_soft)
                .child(icon(&icons::SERVER, 15.0).color(t.accent))
                .child(text(tr("Offline: the server can't be reached, so only downloads play. Tonearm reconnects at the next launch.")).font(ty::SMALL).color(t.text).wrap().w(w - PAGE_PAD * 2.0 - 60.0)),
        );
    }
    if o.is_empty() {
        return page.child(widgets::empty(
            t,
            tr("Nothing downloaded"),
            tr("Use the download button on an album or a playlist to keep it on this computer and play it without a connection."),
        ));
    }
    let mut list = col().px(PAGE_PAD).gap(2.0);
    if !o.index.albums.is_empty() {
        list = list.child(widgets::section_title(tr("Albums"), None, t));
        for l in &o.index.albums {
            list = list.child(list_row(s, l, false, t));
        }
    }
    if !o.index.playlists.is_empty() {
        list = list.child(el().h(20.0)).child(widgets::section_title(tr("Playlists"), None, t));
        for l in &o.index.playlists {
            list = list.child(list_row(s, l, true, t));
        }
    }
    page.child(list)
}
