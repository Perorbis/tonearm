//! The player bar, Now Playing and the queue.

use std::borrow::Cow;

use rune::{Color, Cursor, Drag, El, GrowthSpec, Phase, SurfaceFit, Transition, col, el, icon, row, text};

use super::icons;
use super::theme::{PLAYER_H, QUEUE_W, Theme, ty};
use super::widgets::{self, ListRef, RowCtx, track_row};
use crate::app::playback::{BAR_H, BIG_BAR_H, fmt_time};
use crate::app::{App, Load, Route};
use crate::art;
use crate::queue::Repeat;
use crate::subsonic::StarKind;

fn transport_button(key: &str, ic: &'static rune::Icon, size: f32, color: Color, t: &Theme, label: &str, on: bool) -> El {
    let mut b = widgets::icon_button(key, ic, size, color, t, label);
    if on {
        b = b.child(el().size(4.0, 4.0).radius(2.0).fill(t.accent).absolute(size * 0.45 + size / 2.0 - 2.0, size + size * 0.9 - 2.0));
    }
    b
}

/// The seek bar: a render-time fill, a scrub knob under the pointer, times either side.
fn seek_bar(s: &App, key: &str, big: bool, t: &Theme) -> El {
    let dur = s.player.status.duration.max(0.0);
    let h = if big { BIG_BAR_H } else { BAR_H };
    let progress = if big { &s.player.big_bar } else { &s.player.bar };
    let scrub = s.player.scrubbing;
    let fill = match scrub {
        Some(f) => el().size(progress.width * f, h).radius(h / 2.0).fill(t.accent),
        None => el().size(progress.width.max(1.0), h).radius(h / 2.0).fill(if big { t.text } else { t.text2 }).group_color(t.accent).live_rect(&progress.live),
    };
    let w_key = key.to_string();
    let track = el()
        .key(format!("{key}-track"))
        .h(h)
        .grow(1.0)
        .radius(h / 2.0)
        .fill(t.line.alpha((t.line.a * 2.4).min(1.0)))
        .clip_rounded(h / 2.0)
        .on_layout_tx(move |s: &mut App, r, _| {
            let p = if w_key.contains("big") { &mut s.player.big_bar } else { &mut s.player.bar };
            if (p.width - r[2]).abs() > 0.5 {
                p.width = r[2];
                s.paint_bars();
            }
        })
        .child(fill);
    let knob = scrub.map(|f| el().size(12.0, 12.0).radius(6.0).fill(Color::WHITE).shadow(1.0, 4.0, Color::BLACK.alpha(0.4)).absolute(progress.width * f - 6.0 + 0.0, (h - 12.0) / 2.0));
    let mut area = el().key(key.to_string()).h(16.0).grow(1.0).center_y().cursor(Cursor::Pointer).hover_group().role("slider").label("Position");
    area = area
        .range_value(s.player.position, 0.0, dur.max(1.0))
        .on_drag(move |s: &mut App, d: &mut Drag, tx| {
            let f = (d.x / d.w.max(1.0)).clamp(0.0, 1.0);
            match d.phase {
                Phase::Down | Phase::Move => {
                    s.player.scrubbing = Some(f);
                    tx.instant();
                }
                Phase::Up => {
                    s.player.scrubbing = None;
                    if !d.cancelled() {
                        let dur = s.player.status.duration;
                        s.seek_to(f as f64 * dur);
                    }
                }
            }
        })
        .child(track);
    if let Some(k) = knob {
        area = area.child(k);
    }
    let elapsed = match scrub {
        Some(f) => text(fmt_time(f as f64 * dur)),
        None => text(fmt_time(s.player.position)).live_text(&s.player.elapsed),
    };
    let font = ty::NUM;
    row()
        .w_full()
        .gap(10.0)
        .center_y()
        .child(elapsed.font(font).color(t.text3).w(40.0).align(rune::Align::End))
        .child(area)
        .child(text(fmt_time(dur)).font(font).color(t.text3).w(40.0))
}

fn transport(s: &App, t: &Theme, big: bool) -> El {
    let playing = s.player.status.playing;
    let shuffle = s.queue.shuffled();
    let repeat = s.queue.repeat;
    let ink = t.text;
    let main = if big { 64.0 } else { 38.0 };
    let play = el()
        .key(if big { "np-play" } else { "play" })
        .size(main, main)
        .radius(main / 2.0)
        .center()
        .fill(ink)
        .hover(t.bg.alpha(0.1))
        .press(t.bg.alpha(0.2))
        .cursor(Cursor::Pointer)
        .role("button")
        .label(if playing { "Pause" } else { "Play" })
        .on_press(|s: &mut App| s.toggle_play())
        .child(icon(if playing { &icons::PAUSE } else { &icons::PLAY }, main * 0.44).color(t.bg).ml(if playing { 0.0 } else { main * 0.05 }));
    let small = if big { 20.0 } else { 15.0 };
    let skip = if big { 26.0 } else { 19.0 };
    row()
        .gap(if big { 22.0 } else { 10.0 })
        .center_y()
        .child(
            transport_button(if big { "np-shuffle" } else { "shuffle" }, &icons::SHUFFLE, small, if shuffle { t.accent } else { t.text2 }, t, if shuffle { "Shuffle on" } else { "Shuffle off" }, shuffle)
                .on_press(|s: &mut App| s.toggle_shuffle()),
        )
        .child(widgets::icon_button(if big { "np-prev" } else { "prev" }, &icons::PREV, skip, ink, t, "Previous").on_press(|s: &mut App| s.previous()))
        .child(play)
        .child(widgets::icon_button(if big { "np-next" } else { "next" }, &icons::NEXT, skip, ink, t, "Next").on_press(|s: &mut App| s.next()))
        .child(
            transport_button(
                if big { "np-repeat" } else { "repeat" },
                if repeat == Repeat::One { &icons::REPEAT_ONE } else { &icons::REPEAT },
                small,
                if repeat == Repeat::Off { t.text2 } else { t.accent },
                t,
                repeat.label(),
                repeat != Repeat::Off,
            )
            .on_press(|s: &mut App| s.cycle_repeat()),
        )
}

/// What reaches the speakers: the file's format, and whether it arrives untouched.
pub fn signal_path(s: &App, t: &Theme) -> El {
    let Some(item) = s.queue.current_item() else { return el() };
    let st = &s.player.status;
    let song = &item.song;
    let rg = s.settings.replay_gain != crate::config::ReplayGainMode::Off;
    let vol = if s.player.muted { 0.0 } else { s.player.volume };
    let perfect = st.token.is_some() && st.bit_perfect(vol, rg);
    if s.player.loading {
        return row().key("signal").gap(6.0).center_y().px(8.0).h(24.0).child(text("Loading…").font(ty::NUM).color(t.text3).looping(rune::LoopSpec::opacity(1.2, 0.0, 0.35, 1.0)));
    }
    let (dot, label) = if st.token.is_none() {
        (t.text3, String::new())
    } else if perfect {
        (t.good, "Bit-perfect".to_string())
    } else if st.resampling {
        (t.text3, format!("Resampled to {} kHz", st.output_rate as f32 / 1000.0))
    } else if vol < 0.999 {
        (t.text3, "Volume below 100%".to_string())
    } else if rg {
        (t.text3, "ReplayGain applied".to_string())
    } else {
        (t.text3, String::new())
    };
    let mut detail = song.quality_line();
    if st.output_rate > 0 && !st.device.is_empty() {
        detail = format!("{detail}\nOutput: {} at {} Hz, {} ch", st.device, st.output_rate, st.output_channels);
    }
    if !label.is_empty() {
        detail = format!("{detail}\n{label}");
    }
    row()
        .key("signal")
        .gap(6.0)
        .center_y()
        .px(8.0)
        .h(24.0)
        .radius(12.0)
        .help(detail)
        .child(el().size(6.0, 6.0).radius(3.0).fill(dot))
        .child(text(song.codec()).font(ty::BADGE).color(t.text2))
        .child(text(short_quality(song)).font(ty::NUM).color(t.text3))
}

fn short_quality(song: &crate::subsonic::Song) -> String {
    if song.is_lossless() && song.bit_depth > 0 && song.sampling_rate > 0 {
        let k = song.sampling_rate as f32 / 1000.0;
        if k.fract() == 0.0 { format!("{}/{}", song.bit_depth, k as u32) } else { format!("{}/{:.1}", song.bit_depth, k) }
    } else if song.bit_rate > 0 {
        format!("{}k", song.bit_rate)
    } else {
        String::new()
    }
}

fn volume(s: &App, t: &Theme) -> El {
    let v = if s.player.muted { 0.0 } else { s.player.volume };
    let ic = if v == 0.0 { &icons::MUTE } else if v < 0.5 { &icons::VOLUME_LOW } else { &icons::VOLUME };
    row()
        .gap(4.0)
        .center_y()
        .child(widgets::icon_button("mute", ic, 15.0, t.text2, t, if s.player.muted { "Unmute" } else { "Mute" }).on_press(|s: &mut App| s.toggle_mute()))
        .child(widgets::slider("volume", v, 96.0, t, "Volume", |s: &mut App, v, done| s.set_volume(v, done)))
}

pub fn player_bar(s: &App, t: &Theme, w: f32) -> El {
    let item = s.queue.current_item();
    let left: El = match item {
        Some(item) => {
            let song = &item.song;
            let starred = s.is_starred(&song.id, song.is_starred());
            let sid = song.id.clone();
            let artist_id = song.artist_id.clone();
            row()
                .gap(12.0)
                .center_y()
                .min_w(0.0)
                .child(
                    widgets::cover(s, &song.cover_art, 54.0, 6.0, t)
                        .key("bar-cover")
                        .cursor(Cursor::Pointer)
                        .help("Now Playing")
                        .on_press(|s: &mut App| s.now_playing = !s.now_playing),
                )
                .child(
                    col()
                        .min_w(0.0)
                        .shrink()
                        .gap(2.0)
                        .child(text(song.title.clone()).font(ty::BODY_STRONG).color(t.text).truncate())
                        .child(text(song.artist_line().to_string()).font(ty::SMALL).color(t.text2).truncate().cursor(Cursor::Pointer).on_press(move |s: &mut App| {
                            if !artist_id.is_empty() {
                                s.navigate(Route::Artist(artist_id.clone()))
                            }
                        })),
                )
                .child(
                    widgets::icon_button("bar-heart", if starred { &icons::HEART_FILL } else { &icons::HEART }, 15.0, if starred { t.accent } else { t.text2 }, t, if starred { "Unfavorite" } else { "Favorite" })
                        .on_press(move |s: &mut App| s.toggle_star(StarKind::Song, &sid, starred)),
                )
        }
        None => row().gap(12.0).center_y().child(el().size(54.0, 54.0).radius(6.0).fill(t.field).center().child(icon(&icons::SONGS, 20.0).color(t.text3))).child(text("Nothing playing").font(ty::BODY).color(t.text3)),
    };
    let side = ((w - 560.0) / 2.0).clamp(220.0, 360.0);
    let center = col().grow(1.0).min_w(260.0).max_w(640.0).gap(4.0).items_center().child(transport(s, t, false)).child(seek_bar(s, "seek", false, t));
    let right = row()
        .w(side)
        .gap(2.0)
        .center_y()
        .justify_end()
        .child(signal_path(s, t))
        .child(widgets::icon_button("lyrics", &icons::LYRICS, 15.0, if s.show_lyrics && s.now_playing { t.accent } else { t.text2 }, t, "Lyrics").on_press(|s: &mut App| {
            s.show_lyrics = !(s.show_lyrics && s.now_playing);
            s.now_playing = true;
            if let Some(id) = s.queue.current_item().map(|i| i.song.id.clone()) {
                s.load_lyrics(&id);
            }
        }))
        .child(widgets::icon_button("queue-toggle", &icons::QUEUE, 15.0, if s.show_queue { t.accent } else { t.text2 }, t, "Queue").on_press(|s: &mut App| {
            s.show_queue = !s.show_queue;
            s.settings.show_queue = s.show_queue;
            s.save_settings();
        }))
        .child(volume(s, t));
    row()
        .key("player")
        .w_full()
        .h(PLAYER_H)
        .px(18.0)
        .gap(16.0)
        .center_y()
        .fill(t.sidebar)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(el().w(side).min_w(0.0).child(left))
        .child(row().grow(1.0).justify_center().child(center))
        .child(right)
}

/// Now Playing: the cover large on a wash of its colours, the controls, and lyrics or what's next.
pub fn now_playing(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let Some(item) = s.queue.current_item() else {
        return col().key("now-playing").w_full().h_full().center().fill(t.bg).child(widgets::empty(t, "Nothing playing", "Pick an album or a song to start."));
    };
    let song = &item.song;
    let tint = s.art.tint(&song.cover_art);
    let size = ((h - 330.0).min(w * 0.4)).clamp(200.0, 540.0);
    let px = art::bucket(size, s.scale.get()).min(800);
    let backdrop = match s.art.get(s.client.as_ref(), &song.cover_art, art::BACKDROP).filter(|i| i.is_ready()) {
        Some(img) => el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).pixels_fit(img.pixels(), SurfaceFit::Fill).opacity(if t.dark { 0.6 } else { 0.5 }),
        None => el(),
    };
    let wash = el().pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).linear_gradient(std::f32::consts::PI, [(0.0, t.wash(tint, 0.35)), (1.0, t.bg.alpha(0.92))]);
    let big_cover = {
        let base = el().key("np-cover").size(size, size).radius(14.0).clip_rounded(14.0).fill(t.placeholder_for(&song.cover_art)).shadow(26.0, 70.0, Color::BLACK.alpha(0.5));
        match s.art.get(s.client.as_ref(), &song.cover_art, px).filter(|i| i.is_ready()) {
            Some(img) => base.child(el().w_full().h_full().pixels_fit(img.pixels(), SurfaceFit::Fill)),
            None => base.center().child(icon(&icons::SONGS, 64.0).color(t.text3)),
        }
    };
    let album_id = song.album_id.clone();
    let artist_id = song.artist_id.clone();
    let starred = s.is_starred(&song.id, song.is_starred());
    let sid = song.id.clone();
    let info = col()
        .w(size)
        .gap(4.0)
        .child(
            row()
                .w(size)
                .center_y()
                .gap(10.0)
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(3.0)
                        .child(text(song.title.clone()).font(ty::DISPLAY).color(t.text).truncate())
                        .child(text(song.artist_line().to_string()).font(ty::HEADING).color(t.text2).truncate().cursor(Cursor::Pointer).on_press(move |s: &mut App| {
                            if !artist_id.is_empty() {
                                s.navigate(Route::Artist(artist_id.clone()))
                            }
                        })),
                )
                .child(
                    widgets::icon_button("np-heart", if starred { &icons::HEART_FILL } else { &icons::HEART }, 20.0, if starred { t.accent } else { t.text2 }, t, "Favorite")
                        .on_press(move |s: &mut App| s.toggle_star(StarKind::Song, &sid, starred)),
                ),
        )
        .child(
            text(song.album.clone()).font(ty::BODY).color(t.text3).truncate().cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(Route::Album(album_id.clone()))),
        )
        .child(el().h(14.0))
        .child(seek_bar(s, "big-seek", true, t))
        .child(row().w(size).justify_center().mt(10.0).child(transport(s, t, true)))
        .child(row().w(size).justify_center().mt(12.0).child(widgets::quality_badge(song, t)));
    let left = col().gap(28.0).items_center().child(big_cover).child(info);
    let side_w = (w - size - 160.0).clamp(0.0, 520.0);
    let mut stage = row().w_full().h_full().px(56.0).pt(36.0).gap(72.0).center();
    stage = stage.child(left);
    if side_w >= 300.0 {
        stage = stage.child(if s.show_lyrics { lyrics_panel(s, t, side_w, h - 120.0) } else { up_next(s, t, side_w, h - 120.0) });
    }
    let close = widgets::icon_button("np-close", &icons::CHEVRON_DOWN, 20.0, t.text2, t, "Close Now Playing").on_press(|s: &mut App| s.now_playing = false);
    let tabs = row()
        .gap(6.0)
        .child(widgets::pill("np-tab-next", "Up Next", None, !s.show_lyrics, t).on_press(|s: &mut App| s.show_lyrics = false))
        .child(widgets::pill("np-tab-lyrics", "Lyrics", None, s.show_lyrics, t).on_press(|s: &mut App| {
            s.show_lyrics = true;
            if let Some(id) = s.queue.current_item().map(|i| i.song.id.clone()) {
                s.load_lyrics(&id);
            }
        }));
    el().key("now-playing")
        .w_full()
        .h_full()
        .fill(t.bg)
        .clip_rounded(0.0)
        .transition(Transition::offset(0.0, 40.0).combined(Transition::opacity()))
        .child(backdrop)
        .child(wash)
        .child(stage)
        .child(row().pin(Some(20.0), Some(12.0), Some(20.0), None).justify_between().child(close).child(tabs))
}

fn up_next(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let upcoming = s.queue.upcoming();
    let mut c = col().w(w).max_h(h).gap(2.0).child(
        row().w(w).justify_between().center_y().mb(10.0).child(text("Up Next").font(ty::TITLE).color(t.text)).child(text(s.queue.source.clone()).font(ty::SMALL).color(t.text3).truncate().max_w(w * 0.5)),
    );
    if upcoming.is_empty() {
        return c.child(text("Nothing queued after this song.").font(ty::BODY).color(t.text3));
    }
    let start = s.queue.current.map_or(0, |c| c + 1);
    for (k, item) in upcoming.iter().take(9).enumerate() {
        c = c.child(track_row(s, &item.song, RowCtx { list: ListRef::Queue, index: start + k, number: None, show_cover: true, show_album: false, queue_id: Some(item.id) }, t, w));
    }
    if upcoming.len() > 9 {
        c = c.child(text(format!("and {} more", upcoming.len() - 9)).font(ty::SMALL).color(t.text3).mt(8.0).ml(12.0));
    }
    c
}

fn lyrics_panel(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let Some(item) = s.queue.current_item() else { return el() };
    let body: El = match s.lyrics.get(&item.song.id) {
        Some(Load::Ready(Some(l))) if !l.line.is_empty() => {
            let current = s.current_lyric_line();
            let mut c = col().w(w).gap(12.0).pb(h * 0.4);
            for (i, line) in l.line.iter().enumerate() {
                let now = Some(i) == current;
                let color = if !l.synced || now { t.text } else { t.text3 };
                let start = line.start;
                let mut row_el = text(if line.value.is_empty() { "♪".to_string() } else { line.value.clone() })
                    .key(format!("lyric-{i}"))
                    .font(rune::TextStyle::new(22.0, 700.0).tracking(-0.3).lh(30.0))
                    .color(color)
                    .wrap()
                    .w(w);
                if let Some(ms) = start {
                    row_el = row_el.cursor(Cursor::Pointer).on_press(move |s: &mut App| s.seek_to(ms as f64 / 1000.0));
                }
                c = c.child(row_el);
            }
            col().key("lyrics-scroll").w(w).h(h).scroll(rune::ScrollSpec { stick_bottom: false }).scroll_edge_fade(40.0).child(c)
        }
        Some(Load::Loading) | None => widgets::loading(t, "Loading lyrics…"),
        _ => widgets::empty(t, "No lyrics", "The server has no lyrics for this song."),
    };
    col().w(w).child(body)
}

/// The queue beside the page: what plays, then what's next, with clear and remove.
pub fn queue_panel(s: &App, t: &Theme) -> El {
    let w = QUEUE_W - 24.0;
    let items = s.queue.items();
    let mut head = row().w_full().px(20.0).pt(18.0).pb(10.0).justify_between().center_y().child(text("Queue").font(ty::TITLE).color(t.text));
    if !s.queue.upcoming().is_empty() {
        head = head.child(widgets::link("queue-clear", "Clear", t).on_press(|s: &mut App| s.clear_queue()));
    }
    let mut panel = col().key("queue-panel").w(QUEUE_W).h_full().fill(t.panel).border_sides([0.0, 0.0, 0.0, 1.0], t.line).transition(Transition::offset(40.0, 0.0).combined(Transition::opacity())).child(head);
    if items.is_empty() {
        return panel.child(widgets::empty(t, "Queue is empty", "Songs you play show up here."));
    }
    if !s.queue.source.is_empty() {
        panel = panel.child(text(format!("Playing from {}", s.queue.source)).font(ty::SMALL).color(t.text3).px(20.0).pb(8.0).truncate());
    }
    let tt = *t;
    let rows = col().key("queue-rows").w(w).growth(GrowthSpec::default()).virtual_rows(
        items.len(),
        super::theme::ROW_H,
        |s: &App, i| Cow::Owned(format!("q{}", s.queue.items().get(i).map_or(0, |x| x.id))),
        move |s: &App, i| {
            let Some(item) = s.queue.items().get(i) else { return el() };
            let label = if Some(i) == s.queue.current { Some("Now playing") } else if Some(i) == s.queue.current.map(|c| c + 1) { Some("Next up") } else { None };
            let row_el = track_row(s, &item.song, RowCtx { list: ListRef::Queue, index: i, number: None, show_cover: true, show_album: false, queue_id: Some(item.id) }, &tt, w);
            let id = item.id;
            let row_el = row_el.on_double_press(move |s: &mut App| {
                if let Some(ix) = s.queue.index_of(id) {
                    s.play_index(ix);
                }
            });
            match label {
                Some(l) => col().w(w).child(text(l.to_uppercase()).font(ty::CAPTION).color(tt.text3).px(12.0).pt(if i == 0 { 0.0 } else { 10.0 }).pb(4.0)).child(row_el),
                None => col().w(w).child(row_el),
            }
        },
    );
    panel.child(col().grow(1.0).min_h(0.0).px(12.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(rows))
}
