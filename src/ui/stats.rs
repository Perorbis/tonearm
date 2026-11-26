//! Statistics: what was heard on this computer (when, how much, which songs and playlists), the
//! library in numbers, what's played most on the server, this session, memory and storage.

use rune::{Cursor, El, PopupItem, PopupMenu, Tx, col, el, row, text};

use super::icons;
use super::pages::{grid_dims, page_header};
use super::settings::{fmt_bytes, fmt_mb};
use super::theme::{PAGE_PAD, TILE_GAP, Theme, ty};
use super::widgets;
use crate::app::stats::{DeviceStats, LibraryStats, Ranked};
use crate::history::{date_label, local_offset};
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

/// "1 day", "12 days".
fn day_count(n: u32) -> String {
    if n == 1 { tr("1 day").to_string() } else { trf("{n} days", &[("n", &group(u64::from(n)))]) }
}

/// "1 play", "12 plays".
fn play_count(n: u64) -> String {
    if n == 1 { tr("1 play").to_string() } else { trf("{n} plays", &[("n", &group(n))]) }
}

/// This week against the one before: "+20% on the week before".
fn week_change(now: u64, before: u64) -> String {
    if before == 0 {
        return if now == 0 { tr("Nothing yet this week").into() } else { tr("Nothing the week before").into() };
    }
    let pct = (now as f64 - before as f64) * 100.0 / before as f64;
    let sign = if pct >= 0.5 { "+" } else if pct <= -0.5 { "−" } else { "±" };
    trf("{change}% on the week before", &[("change", &format!("{sign}{:.0}", pct.abs()))])
}

/// "1994–2023", or "2016–24" within a century (to fit a tile).
fn year_span(a: u32, b: u32) -> String {
    if a == b {
        a.to_string()
    } else if a / 100 == b / 100 {
        format!("{a}–{:02}", b % 100)
    } else {
        format!("{a}–{b}")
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

/// Columns for `values`, `h` tall, each saying what it is when hovered.
fn columns(key: &str, values: &[u64], tips: Vec<String>, w: f32, h: f32, t: &Theme) -> El {
    let n = values.len().max(1) as f32;
    let gap = if w / n > 18.0 { 4.0 } else { 2.0 };
    let cw = ((w - gap * (n - 1.0)) / n).max(2.0);
    let max = values.iter().copied().max().unwrap_or(0).max(1);
    let mut r = row().key(key.to_string()).w(w).h(h).gap(gap);
    for (i, (v, tip)) in values.iter().zip(tips).enumerate() {
        let (bh, fill) = if *v == 0 { (2.0, t.line) } else { ((h * *v as f32 / max as f32).max(4.0), t.accent) };
        r = r.child(col().key(format!("{key}-{i}")).w(cw).h(h).justify_end().help(tip).child(el().w(cw).h(bh).radius(3.0_f32.min(cw / 2.0)).fill(fill)));
    }
    r
}

/// A chart with a title and labels under it, from left to right.
fn chart(title: &str, body: El, labels: &[String], w: f32, t: &Theme) -> El {
    let mut under = row().w(w).justify_between().mt(8.0);
    for l in labels {
        under = under.child(text(l.clone()).font(ty::NUM).color(t.text3));
    }
    col().w(w).child(section(title, t)).child(body).child(under)
}

fn last_days(d: &DeviceStats, w: f32, t: &Theme) -> El {
    let today = (now_secs() as i64 + local_offset()).div_euclid(86_400);
    let n = d.days.len() as i64;
    let tips = d.days.iter().enumerate().map(|(i, v)| format!("{} · {}", date_label(today - (n - 1 - i as i64)), fmt_listened(*v as f64))).collect();
    let body = columns("days-chart", &d.days, tips, w, 120.0, t);
    chart(tr("The last 30 days"), body, &[date_label(today - (n - 1)), tr("Today").to_string()], w, t)
}

fn by_hour(d: &DeviceStats, w: f32, t: &Theme) -> El {
    let tips = d.hours.iter().enumerate().map(|(h, v)| format!("{h}:00–{}:00 · {}", (h + 1) % 24, fmt_listened(*v as f64))).collect();
    let body = columns("hours-chart", &d.hours, tips, w, 120.0, t);
    chart(tr("By time of day"), body, &["0:00".into(), "6:00".into(), "12:00".into(), "18:00".into(), "23:00".into()], w, t)
}

fn by_weekday(d: &DeviceStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("By weekday"), t));
    let names = [tr("Monday"), tr("Tuesday"), tr("Wednesday"), tr("Thursday"), tr("Friday"), tr("Saturday"), tr("Sunday")];
    let max = d.weekdays.iter().copied().max().unwrap_or(0).max(1);
    for (i, secs) in d.weekdays.iter().enumerate() {
        c = c.child(bar_row(format!("weekday-{i}"), None, names[i].to_string(), None, *secs as f32 / max as f32, fmt_listened(*secs as f64), w, t).h(32.0));
    }
    c
}

/// Songs, albums or artists heard most here; `open` is where a row leads.
fn ranked(s: &App, title: &str, key: &str, list: &[Ranked], covers: bool, open: fn(String) -> Route, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(title, t));
    let Some(max) = list.first().map(|r| r.plays.max(1)) else {
        return c.child(text(tr("Nothing played yet.")).font(ty::BODY).color(t.text3));
    };
    for (i, r) in list.iter().enumerate() {
        let lead = covers.then(|| widgets::cover(s, &r.cover_art, 36.0, 4.0, t));
        let sub = (!r.sub.is_empty()).then(|| r.sub.clone());
        let mut row = bar_row(format!("{key}-{i}"), lead, r.name.clone(), sub, r.plays as f32 / max as f32, play_count(u64::from(r.plays)), w, t).help(fmt_listened(r.secs as f64));
        if !r.id.is_empty() {
            let id = r.id.clone();
            row = row.cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(open(id.clone())));
        }
        c = c.child(row);
    }
    c
}

fn playlists(s: &App, d: &DeviceStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Most played playlists"), t));
    let Some(max) = d.playlists.first().map(|p| p.plays.max(1)) else {
        return c.child(text(tr("No playlist played here yet.")).font(ty::BODY).color(t.text3));
    };
    let known = s.playlists.ready();
    for p in &d.playlists {
        let found = known.and_then(|l| l.iter().find(|x| x.id == p.id));
        let name = found.map_or(p.name.clone(), |x| x.name.clone());
        let lead = widgets::cover(s, found.map_or("", |x| x.cover_art.as_str()), 36.0, 4.0, t);
        let sub = trf("{n} songs played · {time}", &[("n", &group(u64::from(p.songs))), ("time", &fmt_listened(p.secs as f64))]);
        let id = p.id.clone();
        let mut r = bar_row(format!("top-playlist-{}", p.id), Some(lead), name, Some(sub), p.plays as f32 / max as f32, play_count(u64::from(p.plays)), w, t);
        if found.is_some() {
            r = r.cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(Route::Playlist(id.clone())));
        }
        c = c.child(r);
    }
    c
}

fn device_genres(d: &DeviceStats, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Genres you listen to"), t));
    let Some(max) = d.top_genres.first().map(|g| g.1.max(1)) else {
        return c.child(text(tr("No genres in the tags.")).font(ty::BODY).color(t.text3));
    };
    for (g, secs) in &d.top_genres {
        let name = g.clone();
        c = c.child(
            bar_row(format!("device-genre-{g}"), None, g.clone(), None, *secs as f32 / max as f32, fmt_listened(*secs as f64), w, t)
                .h(32.0)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut App| s.navigate(Route::Genre(name.clone()))),
        );
    }
    c
}

fn now_secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// What was heard on this computer: numbers, charts and what's played most.
fn device(s: &App, d: &DeviceStats, inner: f32, half: f32, wide: bool, cols: usize, tw: f32, t: &Theme) -> El {
    let offset = local_offset();
    let since = date_label((d.since as i64 + offset).div_euclid(86_400));
    let everywhere = s.stats_everywhere();
    let mut note = if d.listens == 0 { tr("Nothing heard here yet: what you play shows up here.").to_string() } else { trf("Since {date}", &[("date", &since)]) };
    if everywhere {
        note = format!("{note} · {}", trf("This computer and {n} more, through Tonearm Sync", &[("n", &s.stats_sync.others.len())]));
    }
    if !s.settings.history {
        note = format!("{note} · {}", tr("History is paused, so nothing new is counted."));
    }
    let title = text(if everywhere { tr("On all your computers") } else { tr("On this computer") }).font(ty::TITLE).color(t.text);
    let heading = if s.settings.stats_sync.on() && !s.stats_sync.others.is_empty() {
        let here = widgets::pill("stats-scope-here", tr("This computer"), None, !everywhere, t).on_press(|s: &mut App| s.set_stats_everywhere(false));
        let all = widgets::pill("stats-scope-all", tr("All computers"), None, everywhere, t).on_press(|s: &mut App| s.set_stats_everywhere(true));
        row().w(inner).justify_between().center_y().gap(12.0).child(title).child(row().gap(6.0).center_y().child(here).child(all))
    } else {
        row().w(inner).child(title)
    };
    let mut c = col().w(inner).child(heading).child(text(note).font(ty::SMALL).color(t.text3).mt(4.0).mb(14.0).wrap().max_w(inner));
    if d.listens == 0 {
        return c;
    }
    let per_day = d.secs as f64 / f64::from(d.active_days.max(1));
    let skipped = trf("{n} skipped", &[("n", &group(d.skips))]);
    let peak = d.hours.iter().enumerate().max_by_key(|(_, v)| **v).map_or(0, |(h, _)| h);
    let busiest = d.busiest_day.map_or((String::new(), 0), |(day, secs)| (date_label(day), secs));
    let items = vec![
        tile(fmt_listened(d.secs as f64), tr("Listened"), Some(trf("{days} days of music", &[("days", &format!("{:.1}", d.secs as f64 / 86_400.0))])), tw, t),
        tile(fmt_listened(d.week_secs as f64), tr("This week"), Some(week_change(d.week_secs, d.last_week_secs)), tw, t),
        tile(group(d.plays), tr("Songs played"), Some(skipped), tw, t),
        tile(day_count(d.streak), tr("Day streak"), Some(trf("Longest: {n}", &[("n", &day_count(d.best_streak))])), tw, t),
        tile(group(u64::from(d.active_days)), tr("Days with music"), Some(trf("{time} a day on average", &[("time", &fmt_listened(per_day))])), tw, t),
        tile(fmt_listened(d.longest_session as f64), tr("Longest session"), Some(tr("Without a 15-minute break").into()), tw, t),
        tile(fmt_listened(busiest.1 as f64), tr("Busiest day"), Some(busiest.0), tw, t),
        tile(format!("{peak}:00"), tr("Favorite hour"), Some(tr("When you listen most").into()), tw, t),
        tile(group(d.songs_heard as u64), tr("Different songs"), Some(trf("{albums} · {artists}", &[("albums", &album_count(d.albums_heard)), ("artists", &artist_count(d.artists_heard))])), tw, t),
        tile(group(d.new_songs as u64), tr("New to you"), Some(tr("In the last 30 days").into()), tw, t),
    ];
    c = c.child(tiles(items, cols));
    c = c.child(last_days(d, inner, t));
    c = c.child(pair(by_hour(d, half, t), by_weekday(d, half, t), wide));
    c = c.child(pair(ranked(s, tr("Most played songs"), "device-song", &d.top_songs, true, Route::Album, half, t), playlists(s, d, half, t), wide));
    c = c.child(pair(
        ranked(s, tr("Most played albums"), "device-album", &d.top_albums, true, Route::Album, half, t),
        ranked(s, tr("Most played artists"), "device-artist", &d.top_artists, false, Route::Artist, half, t),
        wide,
    ));
    c.child(pair(device_genres(d, half, t), el().w(half), wide))
}

/// What a recap covers: "Week of 17 November 2026", "November 2026", "2026".
fn recap_label(r: &crate::cloud::Recap) -> String {
    let day = (r.start + local_offset()).div_euclid(86_400);
    match r.kind.as_str() {
        "week" => trf("Week of {date}", &[("date", &date_label(day))]),
        "month" => crate::history::month_label(day),
        _ => crate::history::year_of(day).to_string(),
    }
}

/// The recaps Tonearm Sync wrote: each opens on the web, and can be shared.
fn recaps(s: &App, w: f32, t: &Theme) -> El {
    let mut c = col().w(w).child(section(tr("Recaps"), t));
    let list = match &s.cloud.recaps {
        Load::Ready(l) => l,
        Load::Failed(e) => return c.child(text(e.clone()).font(ty::SMALL).color(t.text3).wrap()),
        _ => return c.child(widgets::loading(t, tr("Asking Tonearm Sync…"))),
    };
    let wanted = matches!(&s.cloud.recap_settings, Load::Ready(r) if r.weekly || r.monthly || r.yearly);
    if list.is_empty() {
        let note = if wanted { tr("Your first recap comes when the week, month or year you chose is over.") } else { tr("Turn on weekly, monthly or yearly recaps in Settings → Tonearm Sync.") };
        return c.child(text(note).font(ty::BODY).color(t.text3).wrap());
    }
    for r in list.iter().take(8) {
        let (open, share) = (r.id.clone(), r.id.clone());
        let numbers = format!("{} · {}", fmt_listened(r.secs as f64), play_count(r.plays));
        c = c.child(
            row()
                .key(format!("recap-{}", r.id))
                .w(w)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .child(col().grow(1.0).min_w(0.0).gap(2.0).child(text(recap_label(r)).font(ty::BODY_STRONG).color(t.text).truncate()).child(text(numbers).font(ty::SMALL).color(t.text3)))
                .child(widgets::pill(&format!("recap-share-{}", r.id), tr("Copy Link"), None, false, t).on_press(move |s: &mut App| s.share_recap(&share)))
                .child(widgets::pill(&format!("recap-open-{}", r.id), tr("Open"), Some(&icons::EXTERNAL), false, t).on_press(move |s: &mut App| s.open_recap(&open))),
        );
    }
    c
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
    let refresh = widgets::icon_button("stats-refresh", &icons::REFRESH, 15.0, t.text2, t, tr("Count again")).on_press(|s: &mut App| {
        s.load_stats(true);
        s.load_device_stats();
    });
    let more = widgets::icon_button("stats-more", &icons::MORE, 16.0, t.text2, t, tr("More")).on_press_tx(|s: &mut App, tx: &mut Tx| {
        let on = s.settings.history;
        let menu = PopupMenu::new()
            .item(PopupItem::new("toggle", if on { tr("Pause History") } else { tr("Resume History") }))
            .separator()
            .item(PopupItem::new("clear", tr("Clear Statistics on This Computer…")));
        tx.popup_menu(menu, "stats-more", |s: &mut App, picked, tx| match picked {
            Some("toggle") => s.set_history_enabled(!s.settings.history),
            Some("clear") => {
                let confirm = PopupMenu::new().item(PopupItem::new("yes", tr("Clear Statistics"))).item(PopupItem::new("no", tr("Cancel")));
                tx.popup_menu(confirm, "stats-more", |s: &mut App, picked, _| {
                    if picked == Some("yes") {
                        s.clear_device_stats();
                    }
                });
            }
            _ => {}
        });
    });
    let actions = row().gap(6.0).center_y().child(refresh).child(more);
    let detail = match &s.stats {
        Load::Ready(_) if s.stats_busy => Some(tr("Counting again…").to_string()),
        Load::Ready(st) if st.partial => Some(trf("The first {n} albums of your library", &[("n", &group(st.albums as u64))])),
        Load::Ready(_) => Some(tr("What you play here, and your library from your server's play counts").to_string()),
        _ => None,
    };
    let mut c = col().w(inner);

    match &s.device_stats {
        Load::Ready(d) => c = c.child(device(s, d, inner, half, wide, cols, tw, t)),
        _ => c = c.child(widgets::loading(t, tr("Counting what you played…"))),
    }
    if s.has_feature(crate::cloud::RECAPS) {
        c = c.child(recaps(s, inner, t));
    }

    let st = &s.player.status;
    let session = vec![
        tile(group(u64::from(s.session.plays)), tr("Songs played"), Some(tr("Since Tonearm opened").into()), tw, t),
        tile(fmt_listened(s.session.listened), tr("Listened"), None, tw, t),
        tile(fmt_bytes(crate::audio::source::received_bytes()), tr("Streamed"), Some(tr("From your server").into()), tw, t),
        tile(group(st.underruns), tr("Stutters"), Some(if st.underruns == 0 { tr("The sound never ran dry").into() } else { tr("Times the sound ran dry").into() }), tw, t),
    ];
    c = c.child(section(tr("This session"), t)).child(tiles(session, cols));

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
                tile(
                    st.years.map_or("–".into(), |(a, b)| year_span(a, b)),
                    tr("Years"),
                    Some(tr("Oldest to newest album").into()),
                    tw,
                    t,
                ),
                tile(fmt_listened(st.seconds as f64 / st.albums.max(1) as f64), tr("Average album"), Some(trf("{n} songs", &[("n", &format!("{:.0}", st.songs as f64 / st.albums.max(1) as f64))])), tw, t),
                tile(group(st.favorites.0 as u64), tr("Favorite songs"), Some(trf("{albums} · {artists}", &[("albums", &album_count(st.favorites.1)), ("artists", &artist_count(st.favorites.2))])), tw, t),
            ];
            c = c
                .child(section(tr("Library"), t).mb(4.0))
                .child(text(tr("From your server, so plays on all your devices count")).font(ty::SMALL).color(t.text3).mb(14.0))
                .child(tiles(library, cols));
            c = c.child(pair(top_albums(s, st, half, t), top_artists(st, half, t), wide));
            c = c.child(pair(decades(st, half, t), genres(st, half, t), wide));
        }
        Load::Failed(e) => c = c.child(widgets::error_box(t, e)),
        _ => c = c.child(widgets::loading(t, tr("Counting your library…"))),
    }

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

    col().w_full().pb(48.0).child(page_header(tr("Statistics"), detail, Some(actions), t)).child(el().px(PAGE_PAD).child(c))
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
        assert_eq!(week_change(120, 100), "+20% on the week before");
        assert_eq!(week_change(50, 100), "−50% on the week before");
        assert_eq!(week_change(10, 0), "Nothing the week before");
        assert_eq!((year_span(2016, 2024).as_str(), year_span(1994, 2023).as_str()), ("2016–24", "1994–2023"));
    }
}
