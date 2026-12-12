//! What opens over the window: a song's details, and questions that wait for an answer.

use rune::{Color, Cursor, El, col, el, row, text};

use super::icons;
use super::theme::{Theme, ty};
use super::widgets;
use crate::app::dialogs::{Confirm, Dialog, SongInfo, Then};
use crate::app::{App, Load};
use crate::i18n::{tr, trf};
use crate::subsonic::{Song, SongDetails};

pub fn view(s: &App, t: &Theme, win_w: f32, win_h: f32) -> El {
    let card = match &s.dialog {
        None => return el(),
        Some(Dialog::SongInfo(info)) => song_info(s, info, t, win_w, win_h),
        Some(Dialog::Confirm(c)) => confirm(c, t, win_w),
    };
    // A scrim over the window; a press outside the card closes it.
    el().key("dialog-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::BLACK.alpha(if t.dark { 0.45 } else { 0.25 }))
        .on_press(|s: &mut App| s.close_dialog())
        .child(col().w_full().h_full().center().child(card.on_press(|_: &mut App| {})))
}

fn card(key: &str, w: f32, t: &Theme) -> El {
    col().key(key).w(w).radius(14.0).fill(t.raised).border(1.0, t.line).shadow(24.0, 70.0, t.shadow).clip_rounded(14.0).role("dialog")
}

/// "Stereo", "Mono" or "6 channels".
fn channels(n: u32) -> String {
    match n {
        1 => tr("Mono").to_string(),
        2 => tr("Stereo").to_string(),
        n => trf("{n} channels", &[("n", &n)]),
    }
}

/// A gain as "−6.52 dB": a real minus sign, and a plus when it raises.
fn gain(db: f32) -> String {
    let sign = if db < 0.0 { "−" } else { "+" };
    format!("{sign}{:.2} dB", db.abs())
}

/// What a song's details list, top to bottom: the label and what it says. Lines a song has
/// nothing for are left out.
pub fn info_rows(song: &Song, more: Option<&SongDetails>) -> Vec<(&'static str, String)> {
    let mut rows = Vec::new();
    let mut put = |label: &'static str, value: String| {
        if !value.trim().is_empty() {
            rows.push((label, value));
        }
    };
    put(tr("Artist"), song.artist_line().to_string());
    if let Some(m) = more {
        if m.display_album_artist != song.artist_line() {
            put(tr("Album artist"), m.display_album_artist.clone());
        }
        put(tr("Composer"), m.display_composer.clone());
    }
    put(tr("Album"), song.album.clone());
    if song.track > 0 {
        put(tr("Track"), if song.disc_number > 1 { trf("{track} on disc {disc}", &[("track", &song.track), ("disc", &song.disc_number)]) } else { song.track.to_string() });
    }
    if song.year > 0 {
        put(tr("Year"), song.year.to_string());
    }
    put(tr("Genre"), song.genre.clone());
    if song.duration > 0 {
        put(tr("Duration"), crate::app::playback::fmt_time(song.duration as f64));
    }
    let quality = song.quality_line();
    put(tr("Format"), if quality.is_empty() { song.codec() } else { format!("{} · {quality}", song.codec()) });
    // A lossless song's quality line gives its bit depth; its bit rate is said on its own.
    if song.bit_rate > 0 && !quality.contains("kbps") {
        put(tr("Bit rate"), format!("{} kbps", song.bit_rate));
    }
    if song.channel_count > 0 {
        put(tr("Channels"), channels(song.channel_count));
    }
    if song.size > 0 {
        put(tr("Size"), super::settings::fmt_bytes(song.size));
    }
    if let Some(m) = more
        && m.bpm > 0
    {
        put(tr("Tempo"), format!("{} BPM", m.bpm));
    }
    let rg = &song.replay_gain;
    let gains: Vec<String> = [(tr("track"), rg.track_gain), (tr("album"), rg.album_gain)].into_iter().filter_map(|(what, g)| g.map(|g| format!("{} ({what})", gain(g)))).collect();
    put("ReplayGain", gains.join(" · "));
    put(tr("Plays"), song.play_count.to_string());
    if let Some(m) = more {
        put(tr("Last played"), crate::history::iso_date_label(&m.played).unwrap_or_default());
    }
    put(tr("Added"), crate::history::iso_date_label(&song.created).unwrap_or_default());
    if let Some(m) = more {
        put(tr("File"), m.path.clone());
        put(tr("Comment"), m.comment.clone());
    }
    rows
}

fn song_info(s: &App, info: &SongInfo, t: &Theme, win_w: f32, win_h: f32) -> El {
    let w = (win_w - 48.0).min(500.0);
    let song = &info.song;
    let head = row()
        .w_full()
        .px(20.0)
        .pt(20.0)
        .pb(16.0)
        .gap(16.0)
        .center_y()
        .child(widgets::cover(s, &song.cover_art, 64.0, 8.0, t))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(3.0)
                .child(text(tr("SONG INFO")).font(ty::CAPTION).color(t.text3))
                .child(text(song.title.clone()).font(ty::TITLE).color(t.text).max_lines(2)),
        )
        .child(widgets::icon_button("info-close", &icons::CLOSE, 14.0, t.text2, t, tr("Close")).on_press(|s: &mut App| s.close_dialog()));
    let more = info.more.ready();
    let mut list = col().w_full().px(20.0).pb(6.0);
    for (i, (label, value)) in info_rows(song, more).into_iter().enumerate() {
        list = list.child(
            row()
                .key(format!("info-{i}"))
                .w_full()
                .py(7.0)
                .gap(16.0)
                .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
                .child(text(label).font(ty::SMALL).color(t.text3).w(132.0))
                .child(text(value).font(ty::SMALL).color(t.text).wrap().grow(1.0).min_w(0.0).selectable(true).selection_color(t.selection)),
        );
    }
    let mut foot = row().w_full().px(20.0).pt(8.0).pb(16.0).gap(16.0).center_y();
    foot = match &info.more {
        Load::Ready(m) if !m.path.is_empty() => {
            let path = m.path.clone();
            foot.child(widgets::link("info-copy-path", tr("Copy File Path"), t).on_press(move |s: &mut App| {
                s.pending_copy = Some(path.clone());
                s.toast(tr("File path copied"));
            }))
        }
        Load::Loading => foot.child(text(tr("Loading more…")).font(ty::SMALL).color(t.text3)),
        Load::Failed(e) if !e.is_empty() => foot.child(text(trf("Couldn't load every detail: {e}", &[("e", &e)])).font(ty::SMALL).color(t.text3).wrap().grow(1.0).min_w(0.0)),
        _ => foot,
    };
    card("song-info", w, t).label(tr("Song Info")).child(head).child(col().w_full().max_h((win_h - 260.0).max(160.0)).scroll(rune::ScrollSpec { stick_bottom: false }).child(list)).child(foot)
}

/// A pill for an answer: the accent, the danger colour, or quiet.
fn answer(key: &str, label: &str, primary: bool, danger: bool, t: &Theme) -> El {
    let (fill, ink) = match (primary, danger) {
        (true, true) => (t.danger, Color::WHITE),
        (true, false) => (t.accent, t.on_accent),
        _ => (t.field, t.text),
    };
    let r = row().key(key).h(34.0).px(16.0).center_y().radius(17.0).fill(fill).cursor(Cursor::Pointer).role("button").label(label).focusable(true);
    let r = if primary { r.hover(Color::WHITE.alpha(0.12)).press(Color::BLACK.alpha(0.12)) } else { r.hover(t.hover).press(t.press) };
    r.child(text(label).font(ty::BODY_STRONG).color(ink))
}

fn confirm(c: &Confirm, t: &Theme, win_w: f32) -> El {
    let w = (win_w - 48.0).min(400.0);
    let mut answers = row().w_full().gap(10.0).center_y().justify_end().pt(6.0);
    // "Cancel" unless the primary answer already changes nothing.
    if c.primary.1 != Then::Nothing {
        answers = answers.child(widgets::link("dialog-cancel", tr("Cancel"), t).on_press(|s: &mut App| s.close_dialog())).child(el().grow(1.0));
    }
    if let Some((label, _)) = &c.secondary {
        answers = answers.child(answer("dialog-secondary", label, false, false, t).on_press(|s: &mut App| s.answer_dialog(1)));
    }
    answers = answers.child(answer("dialog-primary", &c.primary.0, true, c.danger, t).on_press(|s: &mut App| s.answer_dialog(0)));
    card("confirm", w, t)
        .label(c.title.clone())
        .padding(20.0)
        .gap(10.0)
        .child(text(c.title.clone()).font(ty::HEADING).color(t.text).wrap())
        .child(text(c.text.clone()).font(ty::BODY.lh(19.0)).color(t.text2).wrap().w(w - 40.0))
        .child(answers)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subsonic::ReplayGain;

    fn value<'a>(rows: &'a [(&'static str, String)], label: &str) -> Option<&'a str> {
        rows.iter().find(|r| r.0 == label).map(|r| r.1.as_str())
    }

    #[test]
    fn a_songs_details_say_what_it_has_and_skip_what_it_lacks() {
        let song = Song {
            title: "So What".into(),
            artist: "Miles Davis".into(),
            album: "Kind of Blue".into(),
            track: 1,
            disc_number: 1,
            year: 1959,
            duration: 562,
            suffix: "flac".into(),
            bit_rate: 2890,
            bit_depth: 24,
            sampling_rate: 96_000,
            channel_count: 2,
            size: 203 * 1024 * 1024,
            play_count: 12,
            created: "2024-05-03T18:20:11Z".into(),
            replay_gain: ReplayGain { track_gain: Some(-6.5), album_gain: Some(1.25), ..Default::default() },
            ..Default::default()
        };
        let rows = info_rows(&song, None);
        assert_eq!(value(&rows, "Artist"), Some("Miles Davis"));
        assert_eq!(value(&rows, "Track"), Some("1"));
        assert_eq!(value(&rows, "Format"), Some("FLAC · 24-bit · 96 kHz"));
        assert_eq!(value(&rows, "Bit rate"), Some("2890 kbps"));
        assert_eq!(value(&rows, "Channels"), Some("Stereo"));
        assert_eq!(value(&rows, "Size"), Some("203.0 MB"));
        assert_eq!(value(&rows, "Duration"), Some("9:22"));
        assert_eq!(value(&rows, "ReplayGain"), Some("−6.50 dB (track) · +1.25 dB (album)"));
        assert_eq!(value(&rows, "Added"), Some("3 May 2024"));
        // No genre, and nothing from the server yet: no such lines.
        assert_eq!(value(&rows, "Genre"), None);
        assert_eq!(value(&rows, "File"), None);

        let more = SongDetails { song: song.clone(), path: "Miles Davis/Kind of Blue/01 So What.flac".into(), played: "2026-12-01T08:00:00Z".into(), bpm: 136, display_album_artist: "Miles Davis".into(), display_composer: "Miles Davis".into(), ..Default::default() };
        let rows = info_rows(&song, Some(&more));
        assert_eq!(value(&rows, "File"), Some("Miles Davis/Kind of Blue/01 So What.flac"));
        assert_eq!(value(&rows, "Last played"), Some("1 December 2026"));
        assert_eq!(value(&rows, "Tempo"), Some("136 BPM"));
        assert_eq!(value(&rows, "Composer"), Some("Miles Davis"));
        // The album's artist is said only when it isn't the song's.
        assert_eq!(value(&rows, "Album artist"), None);
    }

    #[test]
    fn lossy_songs_say_their_bit_rate_once() {
        let song = Song { suffix: "mp3".into(), bit_rate: 320, sampling_rate: 44_100, disc_number: 2, track: 7, ..Default::default() };
        let rows = info_rows(&song, None);
        assert_eq!(value(&rows, "Format"), Some("MP3 · 320 kbps · 44.1 kHz"));
        assert_eq!(value(&rows, "Bit rate"), None);
        assert_eq!(value(&rows, "Track"), Some("7 on disc 2"));
    }
}
