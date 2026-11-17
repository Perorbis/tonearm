//! Statistics: the library in numbers, what's played most, this session, memory and storage.

use rune::{Cursor, El, col, el, row, text};

use super::icons;
use super::pages::{grid_dims, page_header};
use super::settings::{fmt_bytes, fmt_mb};
use super::theme::{PAGE_PAD, TILE_GAP, Theme, ty};
use super::widgets;
use crate::app::stats::LibraryStats;
use crate::app::{App, Load, Route};
use crate::i18n::{tr, trf};

/// 12345 as "12,345".
fn group(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "1 album", "3 albums".
fn album_count(n: usize) -> String {
    if n == 1 { tr("1 album").to_string() } else { trf("{n} albums", &[("n", &group(n as u64))]) }
}

/// "1 artist", "3 artists".
fn artist_count(n: usize) -> String {
    if n == 1 { tr("1 artist").to_string() } else { trf("{n} artists", &[("n", &group(n as u64))]) }
}

/// Seconds as "3 h 12 min", "45 min" or "20 s".
fn fmt_listened(secs: f64) -> String {
    let s = secs.max(0.0) as u64;
    if s >= 3600 {
        trf("{h} h {min} min", &[("h", &(s / 3600)), ("min", &((s / 60) % 60))])
    } else if s >= 60 {
        trf("{min} min", &[("min", &(s / 60))])
    } else {
        trf("{s} s", &[("s", &s)])
    }
}

/// One number with what it counts.
fn tile(value: String, label: &str, detail: Option<String>, w: f32, t: &Theme) -> El {
    let mut c = col()
        .w(w)
        .padding(16.0)
        .gap(4.0)
        .radius(12.0)
        .fill(t.field)
        .child(text(label.to_uppercase()).font(ty::CAPTION).color(t.text3).truncate())
        .child(text(value).font(ty::DISPLAY).color(t.text).truncate());
    if let Some(d) = detail {
        c = c.child(text(d).font(ty::SMALL).color(t.text2).truncate());
    }
    c
}

fn tiles(items: Vec<El>, cols: usize) -> El {
    let mut grid = col().gap(TILE_GAP);
    let mut it = items.into_iter().peekable();
    while it.peek().is_some() {
        grid = grid.child(row().gap(TILE_GAP).children(it.by_ref().take(cols)));
    }
    grid
}

fn section(title: &str, t: &Theme) -> El {
    text(title.to_string()).font(ty::TITLE).color(t.text).mt(34.0).mb(14.0)
}

/// A labelled bar: `frac` of the widest, with the count at its end.
fn bar_row(key: String, lead: Option<El>, label: String, sub: Option<String>, frac: f32, count: String, w: f32, t: &Theme) -> El {
    let label_w = (w * 0.42).clamp(120.0, 300.0);
    let lead_w = if lead.is_some() { 48.0 } else { 0.0 };
    let bar_w = (w - label_w - lead_w - 80.0 - 24.0).max(40.0);
    let mut names = col().w(label_w).gap(1.0).child(text(label).font(ty::BODY_STRONG).color(t.text).truncate());
    if let Some(sub) = sub {
        names = names.child(text(sub).font(ty::SMALL).color(t.text2).truncate());
    }
    let mut r = row().key(key).w(w).h(44.0).gap(12.0).center_y();
    if let Some(l) = lead {
        r = r.child(l);
    }
    r.child(names)
        .child(
            el().w(bar_w)
                .h(8.0)
                .radius(4.0)
                .fill(t.line)
                .child(el().w((bar_w * frac.clamp(0.0, 1.0)).max(4.0)).h(8.0).radius(4.0).fill(t.accent)),
        )
        .child(text(count).font(ty::NUM_BODY).color(t.text2).w(80.0).align(rune::Align::End))
}

fn top_albums(s: &App, st: &LibraryStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Most played albums"), t));
    let Some(max) = st.top_albums.first().map(|a| a.play_count.max(1)) else {
        return c.child(text(tr("Nothing played yet.")).font(ty::BODY).color(t.text3));
    };
    for a in &st.top_albums {
        let id = a.id.clone();
        let cover = widgets::cover(s, &a.cover_art, 36.0, 4.0, t);
        c = c.child(
            bar_row(format!("top-album-{}", a.id), Some(cover), a.name.clone(), Some(a.artist.clone()), a.play_count as f32 / max as f32, trf("{n} plays", &[("n", &group(a.play_count))]), w, t)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut App| s.navigate(Route::Album(id.clone()))),
        );
    }
    c
}

fn top_artists(st: &LibraryStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Most played artists"), t));
    let Some(max) = st.top_artists.first().map(|a| a.plays.max(1)) else {
        return c.child(text(tr("Nothing played yet.")).font(ty::BODY).color(t.text3));
    };
    for a in &st.top_artists {
        let id = a.id.clone();
        let albums = album_count(a.albums as usize);
        let mut r = bar_row(format!("top-artist-{}", a.name), None, a.name.clone(), Some(albums), a.plays as f32 / max as f32, trf("{n} plays", &[("n", &group(a.plays))]), w, t);
        if !id.is_empty() {
            r = r.cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(Route::Artist(id.clone())));
        }
        c = c.child(r);
    }
    c
}

fn decades(st: &LibraryStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Albums by decade"), t));
    let max = st.decades.iter().map(|d| d.1).max().unwrap_or(0).max(1);
    if st.decades.is_empty() {
        return c.child(text(tr("No years in the tags.")).font(ty::BODY).color(t.text3));
    }
    for (decade, n) in &st.decades {
        c = c.child(bar_row(format!("decade-{decade}"), None, format!("{decade}s"), None, *n as f32 / max as f32, group(*n as u64), w, t).h(32.0));
    }
    c
}

fn genres(st: &LibraryStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Biggest genres"), t));
    let Some(max) = st.top_genres.first().map(|g| g.1.max(1)) else {
        return c.child(text(tr("No genres in the tags.")).font(ty::BODY).color(t.text3));
    };
    for (g, n) in &st.top_genres {
        let name = g.clone();
        c = c.child(
            bar_row(format!("genre-stat-{g}"), None, g.clone(), None, *n as f32 / max as f32, trf("{n} songs", &[("n", &group(u64::from(*n)))]), w, t)
                .h(32.0)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut App| s.navigate(Route::Genre(name.clone()))),
        );
    }
    c
}

/// Two panels side by side when there's room, else one under the other.
fn pair(a: El, b: El, wide: bool) -> El {
    if wide { row().gap(48.0).items_start().child(a).child(b) } else { col().child(a).child(b) }
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let (cols, tw) = grid_dims(inner, 170.0);
    let wide = inner >= 900.0;
    let half = if wide { (inner - 48.0) / 2.0 } else { inner };
    let refresh = widgets::icon_button("stats-refresh", &icons::REFRESH, 15.0, t.text2, t, tr("Count again")).on_press(|s: &mut App| s.load_stats(true));
    let detail = match &s.stats {
        Load::Ready(_) if s.stats_busy => Some(tr("Counting again…").to_string()),
        Load::Ready(st) if st.partial => Some(trf("The first {n} albums of your library", &[("n", &group(st.albums as u64))])),
        Load::Ready(_) => Some(tr("Your library, from your server's play counts").to_string()),
        _ => None,
    };
    let mut c = col().w(inner);

    match &s.stats {
        Load::Ready(st) => {
            let hours = st.seconds / 3600;
            let days = st.seconds as f64 / 86_400.0;
            let library = vec![
                tile(group(st.albums as u64), tr("Albums"), None, tw, t),
                tile(group(st.artists as u64), tr("Artists"), None, tw, t),
                tile(group(st.songs), tr("Songs"), None, tw, t),
                tile(trf("{h} h", &[("h", &group(hours))]), tr("Total length"), Some(trf("{days} days of music", &[("days", &format!("{days:.1}"))])), tw, t),
                tile(group(st.genres as u64), tr("Genres"), None, tw, t),
                tile(group(st.plays), tr("Plays"), Some(trf("{played} of {total} albums played", &[("played", &group(st.played_albums as u64)), ("total", &group(st.albums as u64))])), tw, t),
                tile(group(st.favorites.0 as u64), tr("Favorite songs"), Some(trf("{albums} · {artists}", &[("albums", &album_count(st.favorites.1)), ("artists", &artist_count(st.favorites.2))])), tw, t),
            ];
            c = c.child(text(tr("Library")).font(ty::TITLE).color(t.text).mb(14.0)).child(tiles(library, cols));
            c = c.child(pair(top_albums(s, st, half, t), top_artists(st, half, t), wide));
            c = c.child(pair(decades(st, half, t), genres(st, half, t), wide));
        }
        Load::Failed(e) => c = c.child(widgets::error_box(t, e)),
        _ => c = c.child(widgets::loading(t, tr("Counting your library…"))),
    }

    let st = &s.player.status;
    let session = vec![
        tile(group(u64::from(s.session.plays)), tr("Songs played"), Some(tr("Since Tonearm opened").into()), tw, t),
        tile(fmt_listened(s.session.listened), tr("Listened"), None, tw, t),
        tile(fmt_bytes(crate::audio::source::received_bytes()), tr("Streamed"), Some(tr("From your server").into()), tw, t),
        tile(group(st.underruns), tr("Stutters"), Some(if st.underruns == 0 { tr("The sound never ran dry").into() } else { tr("Times the sound ran dry").into() }), tw, t),
    ];
    c = c.child(section(tr("This session"), t)).child(tiles(session, cols));

    let budget = s.settings.art_memory_mb;
    let art = s.art.memory_bytes() as u64;
    let disk = match &s.stats {
        Load::Ready(st) => fmt_bytes(st.cover_disk),
        _ => "…".into(),
    };
    let streams = if s.settings.stream_memory { tr("Memory") } else { tr("Disk") };
    let ahead = s.settings.prefetch;
    let memory = vec![
        tile(fmt_bytes(art), tr("Cover art in memory"), Some(trf("{used}% of {budget} · {count} covers", &[("used", &format!("{:.0}", art as f64 * 100.0 / s.art.budget_bytes().max(1) as f64)), ("budget", &fmt_mb(budget)), ("count", &s.art.entry_count())])), tw, t),
        tile(fmt_bytes(crate::audio::source::memory_bytes()), tr("Songs in memory"), Some(trf("Songs stream to {place}", &[("place", &streams.to_lowercase())])), tw, t),
        tile(if ahead == 1 { tr("1 song").into() } else { trf("{n} songs", &[("n", &ahead)]) }, tr("Downloaded ahead"), Some(tr("After the one playing").into()), tw, t),
        tile(disk, tr("Cover cache on disk"), Some(tr("Covers fetched once, kept").into()), tw, t),
    ];
    c = c.child(section(tr("Memory and storage"), t)).child(tiles(memory, cols));

    col().w_full().pb(48.0).child(page_header(tr("Statistics"), detail, Some(refresh), t)).child(el().px(PAGE_PAD).child(c))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn groups_thousands() {
        assert_eq!(group(0), "0");
        assert_eq!(group(999), "999");
        assert_eq!(group(1000), "1,000");
        assert_eq!(group(1234567), "1,234,567");
        assert_eq!(fmt_listened(3725.0), "1 h 2 min");
    }
}
