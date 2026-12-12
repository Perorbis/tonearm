//! The player bar, Now Playing and the queue.

use std::borrow::Cow;

use rune::{Color, Cursor, Drag, El, GrowthSpec, Phase, SurfaceFit, Transition, col, el, icon, row, text};

use super::icons;
use super::theme::{PLAYER_H, QUEUE_W, Theme, ty};
use super::widgets::{self, ListRef, RowCtx, track_row};
use crate::app::playback::{BAR_H, BIG_BAR_H, fmt_time};
use crate::app::{App, KNOB, Load, Progress, Route, SEEK_AREA_H};
use crate::art;
use crate::queue::Repeat;
use crate::i18n::{tr, trf};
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
    // The knob sits on the bar, centred in the taller strip: shown while hovering, and under the
    // pointer while scrubbing.
    let knob_base = el().size(KNOB, KNOB).radius(KNOB / 2.0).fill(Color::WHITE).shadow(1.0, 4.0, Color::BLACK.alpha(0.4));
    let knob = match scrub {
        Some(f) => {
            let [x, y, _, _] = Progress::knob_at(progress.width * f, progress.width);
            knob_base.absolute(x, y)
        }
        None if dur > 0.0 => knob_base.absolute(0.0, 0.0).live_rect(&progress.knob).group_opacity(0.0, 1.0),
        None => el(),
    };
    let mut area = el().key(key.to_string()).h(SEEK_AREA_H).grow(1.0).center_y().cursor(Cursor::Pointer).hover_group().role("slider").label(tr("Position"));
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
        .child(track)
        .child(knob);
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
        .label(if playing { tr("Pause") } else { tr("Play") })
        .on_press(|s: &mut App| s.toggle_play())
        .child(icon(if playing { &icons::PAUSE } else { &icons::PLAY }, main * 0.44).color(t.bg));
    let small = if big { 20.0 } else { 15.0 };
    let skip = if big { 26.0 } else { 19.0 };
    row()
        .gap(if big { 22.0 } else { 10.0 })
        .center_y()
        .child(
            transport_button(if big { "np-shuffle" } else { "shuffle" }, &icons::SHUFFLE, small, if shuffle { t.accent } else { t.text2 }, t, if shuffle { tr("Shuffle on") } else { tr("Shuffle off") }, shuffle)
                .on_press(|s: &mut App| s.toggle_shuffle()),
        )
        .child(widgets::icon_button(if big { "np-prev" } else { "prev" }, &icons::PREV, skip, ink, t, tr("Previous")).on_press(|s: &mut App| s.previous()))
        .child(play)
        .child(widgets::icon_button(if big { "np-next" } else { "next" }, &icons::NEXT, skip, ink, t, tr("Next")).on_press(|s: &mut App| s.next()))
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
    let transcode = st.token.and_then(|tok| s.player.transcodes.get(&tok)).copied();
    let eq = s.settings.eq.active();
    let perfect = st.token.is_some() && transcode.is_none() && !eq && st.bit_perfect(vol, rg);
    if s.player.loading {
        return row().key("signal").gap(6.0).center_y().px(8.0).h(24.0).child(text(tr("Loading…")).font(ty::NUM).color(t.text3).looping(rune::LoopSpec::opacity(1.2, 0.0, 0.35, 1.0)));
    }
    if s.casting_remote() {
        let name = s.cast_name().unwrap_or("").to_string();
        return row()
            .key("signal")
            .gap(6.0)
            .center_y()
            .px(8.0)
            .h(24.0)
            .help(format!("{}\n{}", song.quality_line(), trf("Playing on {name}: the speaker fetches the song from the server and decodes it itself.", &[("name", &name)])))
            .child(icon(&icons::CAST, 12.0).color(t.accent))
            .child(text(name).font(ty::SMALL_STRONG).color(t.accent).truncate().max_w(140.0));
    }
    let (dot, label) = if st.token.is_none() {
        (t.text3, String::new())
    } else if let Some(tc) = transcode {
        (t.text3, trf("Transcoded by the server to {format} (Settings → Streaming quality)", &[("format", &tc.label())]))
    } else if eq {
        let name: &str = if s.settings.eq.name.is_empty() { tr("on") } else { &s.settings.eq.name };
        (t.text3, trf("Headphone EQ: {name}", &[("name", &name)]))
    } else if perfect {
        (t.good, tr("Bit-perfect").to_string())
    } else if st.resampling {
        (t.text3, trf("Resampled to {rate} kHz", &[("rate", &(st.output_rate as f32 / 1000.0))]))
    } else if vol < 0.999 {
        (t.text3, tr("Volume below 100%").to_string())
    } else if rg {
        (t.text3, tr("ReplayGain applied").to_string())
    } else {
        (t.text3, String::new())
    };
    let mut detail = song.quality_line();
    if st.output_rate > 0 && !st.device.is_empty() {
        detail = format!("{detail}\n{}", trf("Output: {device} at {rate} Hz, {channels} ch", &[("device", &st.device), ("rate", &st.output_rate), ("channels", &st.output_channels)]));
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
        .child(text(transcode.map_or_else(|| song.codec(), |tc| tc.format.label().to_uppercase())).font(ty::BADGE).color(t.text2))
        .child(text(transcode.map_or_else(|| short_quality(song), |tc| format!("{}k", tc.bit_rate))).font(ty::NUM).color(t.text3))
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

fn volume(s: &App, t: &Theme, slider_w: f32) -> El {
    let v = if s.player.muted { 0.0 } else { s.player.volume };
    let ic = if v == 0.0 { &icons::MUTE } else if v < 0.5 { &icons::VOLUME_LOW } else { &icons::VOLUME };
    row()
        .gap(4.0)
        .center_y()
        .child(widgets::icon_button("mute", ic, 15.0, t.text2, t, if s.player.muted { tr("Unmute") } else { tr("Mute") }).on_press(|s: &mut App| s.toggle_mute()))
        .child(widgets::slider("volume", v, slider_w, t, tr("Volume"), |s: &mut App, v, done| s.set_volume(v, done)))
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
                        .help(tr("Now Playing"))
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
                    widgets::icon_button("bar-heart", if starred { &icons::HEART_FILL } else { &icons::HEART }, 15.0, if starred { t.accent } else { t.text2 }, t, if starred { tr("Unfavorite") } else { tr("Favorite") })
                        .on_press(move |s: &mut App| s.toggle_star(StarKind::Song, &sid, starred)),
                )
        }
        None => row().gap(12.0).center_y().child(el().size(54.0, 54.0).radius(6.0).fill(t.field).center().child(icon(&icons::SONGS, 20.0).color(t.text3))).child(text(tr("Nothing playing")).font(ty::BODY).color(t.text3)),
    };
    // Narrow windows drop the format readout (Now Playing still shows it) and shorten the
    // volume slider before anything gets squeezed.
    let side = ((w - 520.0) / 2.0).clamp(180.0, 360.0);
    let center = col().grow(1.0).min_w(240.0).max_w(640.0).gap(4.0).items_center().child(transport(s, t, false)).child(seek_bar(s, "seek", false, t));
    let mut right = row().w(side).gap(2.0).center_y().justify_end();
    if side >= 300.0 {
        right = right.child(signal_path(s, t));
    }
    let right = right
        .child(sleep_button(s, t, side >= 300.0))
        .child(super::cast::button(s, t))
        .child(widgets::icon_button("lyrics", &icons::LYRICS, 15.0, if s.show_lyrics && s.now_playing { t.accent } else { t.text2 }, t, tr("Lyrics")).on_press(|s: &mut App| {
            s.show_lyrics = !(s.show_lyrics && s.now_playing);
            s.now_playing = true;
            if let Some(id) = s.queue.current_item().map(|i| i.song.id.clone()) {
                s.load_lyrics(&id);
            }
        }))
        .child(widgets::icon_button("queue-toggle", &icons::QUEUE, 15.0, if s.show_queue { t.accent } else { t.text2 }, t, tr("Queue")).on_press(|s: &mut App| {
            s.show_queue = !s.show_queue;
            s.settings.show_queue = s.show_queue;
            s.save_settings();
        }))
        .child(volume(s, t, if side >= 250.0 { 96.0 } else { 64.0 }));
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

/// The sleep timer: a menu of when to stop, and the time left while it runs.
fn sleep_button(s: &App, t: &Theme, room: bool) -> El {
    use crate::config::SleepAt;
    let label = s.sleep_label();
    let on = label.is_some();
    let mut b = row()
        .key("sleep")
        .h(28.0)
        .px(6.0)
        .gap(4.0)
        .center_y()
        .radius(14.0)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(tr("Sleep timer"))
        .help(label.clone().map_or(tr("Sleep timer").to_string(), |l| trf("Sleep timer: {label}", &[("label", &l)])))
        .on_press_tx(|s: &mut App, tx: &mut rune::Tx| {
            let mut menu = rune::PopupMenu::new();
            for (id, l) in [("15", tr("15 minutes")), ("30", tr("30 minutes")), ("45", tr("45 minutes")), ("60", tr("1 hour")), ("90", tr("1½ hours")), ("song", tr("End of this song")), ("album", tr("End of this album"))] {
                menu = menu.item(rune::PopupItem::new(id, l));
            }
            if s.sleep.is_some() {
                menu = menu.separator().item(rune::PopupItem::new("off", tr("Turn off")));
            }
            tx.popup_menu(menu, "sleep", |s: &mut App, picked, _| match picked {
                Some("off") => s.set_sleep(None),
                Some("song") => s.set_sleep(Some(SleepAt::EndOfSong)),
                Some("album") => s.set_sleep(Some(SleepAt::EndOfAlbum)),
                Some(m) => {
                    if let Ok(m) = m.parse::<f64>() {
                        let at = s.clock + m * 60.0;
                        s.set_sleep(Some(SleepAt::Time(at)));
                    }
                }
                None => {}
            });
        })
        .child(icon(&icons::MOON, 15.0).color(if on { t.accent } else { t.text2 }));
    if let (Some(l), true) = (label, room) {
        b = b.child(text(l).font(ty::NUM).color(t.accent));
    }
    b
}

/// Now Playing: the cover large on a wash of its colours, the controls, and lyrics or what's next.
/// `chrome` is what the window's own controls take of the top-right corner (the Windows caption
/// buttons), kept clear.
pub fn now_playing(s: &App, t: &Theme, w: f32, h: f32, chrome: rune::ChromeInsets) -> El {
    let Some(item) = s.queue.current_item() else {
        return col().key("now-playing").w_full().h_full().center().fill(t.bg).child(widgets::empty(t, tr("Nothing playing"), tr("Pick an album or a song to start.")));
    };
    let song = &item.song;
    let tint = s.art.tint(&song.cover_art);
    // The cover takes what the controls under it and the bar above leave, so everything fits a
    // short window; the details under it keep a readable width even when the cover is small.
    let compact = h < 620.0;
    let below = if compact { 250.0 } else { 288.0 };
    let size = (h - below - 100.0).min(w * 0.4).clamp(120.0, 540.0);
    let info_w = size.max(300.0).min(w - 112.0);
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
        .w(info_w)
        .gap(4.0)
        .child(
            row()
                .w(info_w)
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
                    widgets::icon_button("np-heart", if starred { &icons::HEART_FILL } else { &icons::HEART }, 20.0, if starred { t.accent } else { t.text2 }, t, tr("Favorite"))
                        .on_press(move |s: &mut App| s.toggle_star(StarKind::Song, &sid, starred)),
                ),
        )
        .child(
            text(song.album.clone()).font(ty::BODY).color(t.text3).truncate().cursor(Cursor::Pointer).on_press(move |s: &mut App| s.navigate(Route::Album(album_id.clone()))),
        )
        .child(el().h(if compact { 6.0 } else { 14.0 }))
        .child(seek_bar(s, "big-seek", true, t))
        .child(row().w(info_w).justify_center().mt(if compact { 4.0 } else { 10.0 }).child(transport(s, t, true)))
        .child(row().w(info_w).justify_center().mt(if compact { 6.0 } else { 12.0 }).child(widgets::quality_badge(song, t)))
        .child(match s.player.status.token.and_then(|tok| s.player.transcodes.get(&tok)) {
            Some(tc) => row().w(info_w).justify_center().mt(4.0).child(text(trf("Streaming as {format}", &[("format", &tc.label())])).font(ty::SMALL).color(t.text3)),
            None => el(),
        })
        .child(if s.cast.is_some() { row().w(info_w).justify_center().mt(8.0).child(super::cast::banner(s, t)) } else { el() });
    let left = col().gap(if compact { 18.0 } else { 28.0 }).items_center().child(big_cover).child(info);
    let side_w = (w - info_w - 160.0).clamp(0.0, 520.0);
    // Below the close button and the tabs.
    let mut stage = row().w_full().h_full().px(56.0).pt(64.0).pb(16.0).gap(72.0).center();
    if side_w < 300.0 && s.show_lyrics {
        // No room beside the cover: the lyrics take its place until Up Next brings it back.
        stage = stage.child(lyrics_panel(s, t, (w - 112.0).min(640.0), h - 96.0));
    } else {
        stage = stage.child(left);
    }
    if side_w >= 300.0 {
        stage = stage.child(if s.show_lyrics { lyrics_panel(s, t, side_w, h - 96.0) } else { up_next(s, t, side_w, h - 96.0) });
    }
    let close = widgets::icon_button("np-close", &icons::CHEVRON_DOWN, 20.0, t.text2, t, tr("Close Now Playing")).on_press(|s: &mut App| s.now_playing = false);
    let tabs = row()
        .gap(6.0)
        .child(widgets::pill("np-tab-next", tr("Up Next"), None, !s.show_lyrics, t).on_press(|s: &mut App| s.show_lyrics = false))
        .child(widgets::pill("np-tab-lyrics", tr("Lyrics"), None, s.show_lyrics, t).on_press(|s: &mut App| {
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
        .child(row().pin(Some(20.0), Some(12.0), Some(20.0 + chrome.trailing), None).justify_between().child(close).child(tabs))
}

fn up_next(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let upcoming = s.queue.upcoming();
    let mut c = col().w(w).max_h(h).gap(2.0).child(
        row().w(w).justify_between().center_y().mb(10.0).child(text(tr("Up Next")).font(ty::TITLE).color(t.text)).child(text(s.queue.source.clone()).font(ty::SMALL).color(t.text3).truncate().max_w(w * 0.5)),
    );
    if upcoming.is_empty() {
        return c.child(text(tr("Nothing queued after this song.")).font(ty::BODY).color(t.text3));
    }
    let start = s.queue.current.map_or(0, |c| c + 1);
    for (k, item) in upcoming.iter().take(9).enumerate() {
        c = c.child(track_row(s, &item.song, RowCtx { list: ListRef::Queue, index: start + k, number: None, show_cover: true, show_album: false, queue_id: Some(item.id) }, t, w));
    }
    if upcoming.len() > 9 {
        c = c.child(text(trf("and {count} more", &[("count", &(upcoming.len() - 9))])).font(ty::SMALL).color(t.text3).mt(8.0).ml(12.0));
    }
    c
}

fn lyrics_panel(s: &App, t: &Theme, w: f32, h: f32) -> El {
    let Some(item) = s.queue.current_item() else { return el() };
    let body: El = match s.lyrics.get(&item.song.id) {
        Some(Load::Ready(Some(l))) if !l.line.is_empty() => {
            let current = s.lyric_line;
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
        Some(Load::Loading) | None => widgets::loading(t, tr("Loading lyrics…")),
        _ => widgets::empty(t, tr("No lyrics"), tr("The server has no lyrics for this song.")),
    };
    col().w(w).child(body)
}

/// The queue beside the page: what plays, then what's next, with clear and remove.
/// At the window's right edge, the header moves below the band the Windows caption buttons take.
pub fn queue_panel(s: &App, t: &Theme, chrome: rune::ChromeInsets) -> El {
    let w = QUEUE_W - 24.0;
    let items = s.queue.items();
    let under_caption = chrome.trailing > 0.0;
    let mut head = row().w_full().px(20.0).pt(if under_caption { 6.0 } else { 18.0 }).pb(10.0).justify_between().center_y().child(text(tr("Queue")).font(ty::TITLE).color(t.text));
    let mut links = row().gap(16.0).center_y();
    if !items.is_empty() && s.client.is_some() {
        links = links.child(widgets::link("queue-save", tr("Save as Playlist"), t).on_press(|s: &mut App| s.save_queue_as_playlist()));
    }
    if !s.queue.upcoming().is_empty() {
        links = links.child(widgets::link("queue-clear", tr("Clear"), t).on_press(|s: &mut App| s.clear_queue()));
    }
    head = head.child(links);
    let mut panel = col().key("queue-panel").w(QUEUE_W).h_full().fill(t.panel).border_sides([0.0, 0.0, 0.0, 1.0], t.line).transition(Transition::offset(40.0, 0.0).combined(Transition::opacity()));
    if under_caption {
        // The caption buttons' band: empty, and it moves the window like any titlebar.
        panel = panel.child(el().w_full().h(chrome.height.max(32.0)).window_drag());
    }
    let mut panel = panel.child(head);
    if items.is_empty() {
        return panel.child(widgets::empty(t, tr("Queue is empty"), tr("Songs you play show up here.")));
    }
    if !s.queue.source.is_empty() {
        panel = panel.child(text(trf("Playing from {source}", &[("source", &s.queue.source)])).font(ty::SMALL).color(t.text3).px(20.0).pb(8.0).truncate());
    }
    let tt = *t;
    let rows = col().key("queue-rows").w(w).growth(GrowthSpec::default()).virtual_rows(
        items.len(),
        super::theme::ROW_H,
        |s: &App, i| Cow::Owned(format!("q{}", s.queue.items().get(i).map_or(0, |x| x.id))),
        move |s: &App, i| {
            let Some(item) = s.queue.items().get(i) else { return el() };
            let label = if Some(i) == s.queue.current { Some(tr("Now playing")) } else if Some(i) == s.queue.current.map(|c| c + 1) { Some(tr("Next up")) } else { None };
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
