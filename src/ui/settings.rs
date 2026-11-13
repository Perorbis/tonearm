//! Settings: account, playback quality, appearance and the library.

use rune::{Color, Cursor, El, PopupItem, PopupMenu, Tx, col, el, row, text};

use super::pages::page_header;
use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets;
use crate::app::App;
use crate::config::{ReplayGainMode, ThemePref};

fn switch(key: &str, on: bool, t: &Theme) -> El {
    el().key(key)
        .size(38.0, 22.0)
        .radius(11.0)
        .fill(if on { t.accent } else { t.line.alpha((t.line.a * 2.5).min(1.0)) })
        .role("switch")
        .checked(on)
        .focusable(true)
        .cursor(Cursor::Pointer)
        .motion(rune::tok::motion::SNAPPY)
        .child(el().size(18.0, 18.0).radius(9.0).fill(Color::WHITE).shadow(1.0, 3.0, Color::BLACK.alpha(0.25)).absolute(if on { 18.0 } else { 2.0 }, 2.0))
}

fn setting(title: &str, detail: &str, control: El, t: &Theme) -> El {
    row()
        .w_full()
        .py(14.0)
        .gap(24.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(col().grow(1.0).min_w(0.0).gap(3.0).child(text(title.to_string()).font(ty::BODY_STRONG).color(t.text)).child(text(detail.to_string()).font(ty::SMALL.lh(17.0)).color(t.text3).wrap()))
        .child(control)
}

fn picker(key: &'static str, current: &str, t: &Theme, items: Vec<(String, String)>, on_pick: fn(&mut App, &str)) -> El {
    let cur = current.to_string();
    let label = items.iter().find(|(id, _)| *id == cur).map(|(_, l)| l.clone()).unwrap_or_else(|| cur.clone());
    row()
        .key(key)
        .h(32.0)
        .px(12.0)
        .gap(6.0)
        .center_y()
        .radius(8.0)
        .fill(t.field)
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("combobox")
        .on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let menu = PopupMenu::new().items(items.iter().map(|(id, l)| PopupItem::new(id.clone(), l.clone()).checked(*id == cur)));
            tx.popup_menu(menu, key, move |s: &mut App, picked, _| {
                if let Some(p) = picked {
                    on_pick(s, p);
                }
            });
        })
        .child(text(label).font(ty::SMALL_STRONG).color(t.text).truncate().max_w(240.0))
        .child(rune::icon(&super::icons::CHEVRON_DOWN, 12.0).color(t.text2))
}

fn section(title: &str, t: &Theme) -> El {
    text(title.to_string()).font(ty::CAPTION).color(t.text3).mt(28.0).mb(4.0)
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = (w - PAGE_PAD * 2.0).min(760.0);
    let st = &s.player.status;
    let mut c = col().w(inner).px(0.0);

    let (user, server) = s.client.as_ref().map(|c| (c.credentials().user.clone(), c.credentials().server.clone())).unwrap_or_default();
    c = c.child(section("ACCOUNT", t)).child(setting(
        &format!("{user} on {server}"),
        &if s.server_name.is_empty() { "Connected".to_string() } else { format!("Connected to {}", s.server_name) },
        widgets::pill("sign-out", "Sign out", None, false, t).on_press(|s: &mut App| s.sign_out()),
        t,
    ));

    c = c.child(section("PLAYBACK", t));
    let mut devices: Vec<(String, String)> = vec![("".into(), "System default".into())];
    devices.extend(s.devices.iter().map(|d| (d.clone(), d.clone())));
    let current_device = s.settings.device.clone().unwrap_or_default();
    c = c.child(setting(
        "Output device",
        &if st.output_rate > 0 { format!("Now: {} at {} kHz", st.device, st.output_rate as f32 / 1000.0) } else { "Where sound plays.".to_string() },
        row()
            .gap(8.0)
            .child(widgets::icon_button("devices-refresh", &super::icons::REFRESH, 14.0, t.text2, t, "Refresh devices").on_press(|s: &mut App| s.devices = crate::audio::output::devices()))
            .child(picker("device-picker", &current_device, t, devices, |s, id| {
                s.settings.device = (!id.is_empty()).then(|| id.to_string());
                s.engine.set_device(s.settings.device.clone());
                s.save_settings();
            })),
        t,
    ));
    let match_rate = s.settings.match_rate;
    c = c.child(setting(
        "Match the device to each song's sample rate",
        if cfg!(target_os = "macos") {
            "Switches your output to 44.1, 48, 96 or 192 kHz as songs change, so nothing is resampled. Off: one rate, resampled in high quality."
        } else {
            "Opens the device at the song's rate when it accepts it. Windows usually mixes at one rate set in Sound settings; Tonearm resamples to it in high quality."
        },
        switch("match-rate", match_rate, t).on_press(|s: &mut App| {
            s.settings.match_rate = !s.settings.match_rate;
            s.engine.set_match_rate(s.settings.match_rate);
            s.save_settings();
        }),
        t,
    ));
    let rg = match s.settings.replay_gain {
        ReplayGainMode::Off => "off",
        ReplayGainMode::Track => "track",
        ReplayGainMode::Album => "album",
    };
    c = c.child(setting(
        "ReplayGain",
        "Evens out loudness using the tags in your files. Off keeps every sample as it is in the file.",
        picker("rg-picker", rg, t, vec![("off".into(), "Off".into()), ("track".into(), "Track".into()), ("album".into(), "Album".into())], |s, id| {
            s.settings.replay_gain = match id {
                "track" => ReplayGainMode::Track,
                "album" => ReplayGainMode::Album,
                _ => ReplayGainMode::Off,
            };
            s.save_settings();
        }),
        t,
    ));
    let scrobble = s.settings.scrobble;
    c = c.child(setting(
        "Scrobble plays",
        "Tells the server what you listen to, for play counts, Most played and Last.fm.",
        switch("scrobble", scrobble, t).on_press(|s: &mut App| {
            s.settings.scrobble = !s.settings.scrobble;
            s.save_settings();
        }),
        t,
    ));
    let sync = s.settings.sync_queue;
    c = c.child(setting(
        "Sync the queue with the server",
        "Saves your queue and position, so you can pick up where you left off on another device.",
        switch("sync-queue", sync, t).on_press(|s: &mut App| {
            s.settings.sync_queue = !s.settings.sync_queue;
            s.save_settings();
        }),
        t,
    ));

    c = c.child(section("APPEARANCE", t));
    let theme = match s.settings.theme {
        ThemePref::System => "system",
        ThemePref::Dark => "dark",
        ThemePref::Light => "light",
    };
    c = c.child(setting(
        "Theme",
        "Follow the system, or always dark or light.",
        picker("theme-picker", theme, t, vec![("system".into(), "System".into()), ("dark".into(), "Dark".into()), ("light".into(), "Light".into())], |s, id| {
            s.settings.theme = match id {
                "dark" => ThemePref::Dark,
                "light" => ThemePref::Light,
                _ => ThemePref::System,
            };
            s.save_settings();
        }),
        t,
    ));
    let tint = s.settings.accent_from_art;
    c = c.child(setting(
        "Colour from the artwork",
        "Tints buttons and highlights with the colours of the cover that plays.",
        switch("accent-art", tint, t).on_press(|s: &mut App| {
            s.settings.accent_from_art = !s.settings.accent_from_art;
            s.save_settings();
        }),
        t,
    ));

    c = c.child(section("LIBRARY", t));
    c = c.child(setting(
        "Scan the library",
        &s.scan.clone().unwrap_or_else(|| "Asks the server to look for new and changed files. Needs an admin account.".into()),
        widgets::pill("scan", if s.scan.is_some() { "Scanning…" } else { "Scan now" }, None, false, t).on_press(|s: &mut App| {
            if s.scan.is_none() {
                s.start_scan();
            }
        }),
        t,
    ));
    c = c.child(setting(
        "Memory",
        &format!("Cover art in memory: {:.1} MB (capped at 40 MB). Songs stream to disk, not to memory.", s.art.memory_bytes() as f32 / 1_048_576.0),
        el(),
        t,
    ));
    c = c.child(text(format!("Tonearm {} · native, built with Rune", env!("CARGO_PKG_VERSION"))).font(ty::SMALL).color(t.text3).mt(28.0));

    col().w_full().pb(48.0).child(page_header("Settings", None, None, t)).child(el().px(PAGE_PAD).child(c))
}
