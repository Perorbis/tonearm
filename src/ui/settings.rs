//! Settings: account, playback quality, appearance and the library.

use rune::{Color, Cursor, El, PopupItem, PopupMenu, Tx, col, el, row, text};

use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets;
use crate::app::{App, SettingsTab};
use crate::i18n::{tr, trf};
use crate::config::{ART_BUDGETS_MB, CROSSFADES, PREFETCH_COUNTS, ReplayGainMode, ThemePref, Transcode};

/// "40 MB", "1 GB", "1.5 GB".
pub fn fmt_mb(mb: u32) -> String {
    if mb >= 1024 {
        let gb = mb as f32 / 1024.0;
        if gb.fract() == 0.0 { format!("{gb:.0} GB") } else { format!("{gb:.1} GB") }
    } else {
        format!("{mb} MB")
    }
}

/// Bytes as "820 KB", "12.4 MB", "1.2 GB".
pub fn fmt_bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1024.0 * 1024.0 * 1024.0 {
        format!("{:.1} GB", b / (1024.0 * 1024.0 * 1024.0))
    } else if b >= 1024.0 * 1024.0 {
        format!("{:.1} MB", b / (1024.0 * 1024.0))
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

pub fn switch(key: &str, on: bool, t: &Theme) -> El {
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

pub(super) fn setting(title: &str, detail: &str, control: El, t: &Theme) -> El {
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

/// What searching lyrics does, and while it's on, how far reading them has got.
fn lyric_search_detail(s: &App) -> String {
    use crate::app::lyric_search::IndexState;
    if !s.settings.lyric_search {
        return tr("Search also finds songs by their words. Tonearm asks the server for each song's lyrics once and keeps them on this computer, about 10 to 25 MB for 10,000 songs.").into();
    }
    match &s.lyric_search.state {
        IndexState::Idle => tr("Reads the lyrics when the server can be reached.").into(),
        IndexState::Starting => tr("Getting ready to read the lyrics…").into(),
        IndexState::Reading { done, total } => trf("Reading lyrics: {done} of {total} songs. Search finds what's read so far.", &[("done", done), ("total", total)]),
        IndexState::Ready { songs, with_lyrics } => trf("{n} of {total} songs have lyrics, {size} on this computer. New songs are read at each launch.", &[("n", with_lyrics), ("total", songs), ("size", &fmt_bytes(s.lyric_search.bytes))]),
        IndexState::Failed(e) => trf("Couldn't read the lyrics: {e}", &[("e", e)]),
    }
}

pub(super) fn section(title: &str, t: &Theme) -> El {
    text(title.to_string()).font(ty::CAPTION).color(t.text3).mt(28.0).mb(4.0)
}

/// Where updating stands, and what can be done about it.
fn update_status(s: &App, t: &Theme) -> El {
    use crate::app::updates::UpdateState;
    let have = trf("You have version {version}.", &[("version", &crate::update::CURRENT)]);
    let check = |label: &str| widgets::pill("check-update", label, None, false, t).on_press(|s: &mut App| s.check_for_update());
    let busy = |label: &str| widgets::pill("check-update", label, None, false, t).opacity(0.55);
    let (title, detail, control) = match &s.updates.state {
        UpdateState::Idle => (tr("Check for updates").to_string(), have, check(tr("Check now"))),
        UpdateState::Checking => (tr("Checking for updates…").to_string(), have, busy(tr("Checking…"))),
        UpdateState::UpToDate => (tr("Tonearm is up to date").to_string(), have, check(tr("Check now"))),
        UpdateState::Downloading { version, done, total } => (
            trf("Downloading Tonearm {version}…", &[("version", version)]),
            match total {
                Some(total) => trf("{done} of {total}", &[("done", &fmt_bytes(*done)), ("total", &fmt_bytes(*total))]),
                None => fmt_bytes(*done),
            },
            busy(tr("Downloading…")),
        ),
        UpdateState::Ready { version } => (
            trf("Tonearm {version} is ready", &[("version", version)]),
            tr("It installs when you quit Tonearm, or restart now.").to_string(),
            widgets::pill("restart-update", tr("Restart now"), None, true, t).on_press_tx(|s: &mut App, tx: &mut Tx| s.restart_to_update(tx)),
        ),
        UpdateState::Manual { version, page, why } => {
            let page = page.clone();
            (
                trf("Tonearm {version} is out", &[("version", version)]),
                blocked_text(why),
                widgets::pill("download-update", tr("Download"), None, false, t).on_press_tx(move |_: &mut App, tx: &mut Tx| {
                    let _ = tx.open_url(&page);
                }),
            )
        }
        UpdateState::Failed(e) => (tr("Couldn't check for updates").to_string(), e.clone(), check(tr("Try again"))),
    };
    setting(&title, &detail, control, t)
}

/// Why this copy can't replace itself, and what to do instead.
fn blocked_text(why: &crate::update::Blocked) -> String {
    use crate::update::Blocked;
    match why {
        Blocked::Translocated => tr("macOS runs Tonearm from a read-only copy until it's moved: drag Tonearm into Applications, and it updates itself from then on.").to_string(),
        Blocked::NotPackaged => tr("This copy of Tonearm can't replace itself: download the new version from its release page.").to_string(),
        Blocked::ReadOnly(dir) => trf(
            "Tonearm can't write to {folder}, so it can't replace itself there: download the new version, or move Tonearm to a folder you can change.",
            &[("folder", &dir.display())],
        ),
    }
}

/// The width of the settings column, centred on the page.
pub fn column_width(page_w: f32) -> f32 {
    (page_w - PAGE_PAD * 2.0).clamp(280.0, 720.0)
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = column_width(w);
    let st = &s.player.status;
    let tab = s.settings_tab;
    let mut c = col().w(inner).child(text(tr("Settings")).font(ty::DISPLAY).color(t.text).mt(8.0)).child(tabs(tab, t));

    if tab == SettingsTab::General {
        c = c.child(section(tr("SERVERS"), t));
        for a in &s.settings.accounts {
            let current = a.server == s.settings.server && a.user == s.settings.user;
            let detail = if current {
                if s.server_name.is_empty() { tr("In use").to_string() } else { trf("In use · {server}", &[("server", &s.server_name)]) }
            } else if a.name.is_empty() {
                tr("Signed in").to_string()
            } else {
                a.name.clone()
            };
            let (sv, us) = (a.server.clone(), a.user.clone());
            let control = if current {
                widgets::pill("sign-out", tr("Sign out"), None, false, t).on_press(|s: &mut App| s.sign_out())
            } else {
                widgets::pill(&format!("switch-{}", a.tag()), tr("Switch"), None, false, t).on_press(move |s: &mut App| s.switch_account(&sv, &us))
            };
            c = c.child(setting(&a.label(), &detail, control, t));
        }
        c = c.child(setting(
            tr("Another server"),
            tr("Sign in to more Navidrome servers and switch between them; each keeps its own queue on the server."),
            widgets::pill("add-server", tr("Add server"), None, false, t).on_press(|s: &mut App| s.add_account()),
            t,
        ));
    }

    if tab == SettingsTab::Playback {
        c = c.child(section(tr("PLAYBACK"), t));
        // Menu ids can't be empty: the system default gets one no device name has.
        const DEFAULT_DEVICE: &str = "@system-default";
        let mut devices: Vec<(String, String)> = vec![(DEFAULT_DEVICE.into(), tr("System default").into())];
        devices.extend(s.devices.iter().filter(|d| !d.is_empty()).map(|d| (d.clone(), d.clone())));
        let current_device = s.settings.device.clone().unwrap_or_else(|| DEFAULT_DEVICE.into());
        c = c.child(setting(
            tr("Output device"),
            &if st.output_rate > 0 { trf("Now: {device} at {rate} kHz", &[("device", &st.device), ("rate", &(st.output_rate as f32 / 1000.0))]) } else { tr("Where sound plays.").to_string() },
            row()
                .gap(8.0)
                .child(widgets::icon_button("devices-refresh", &super::icons::REFRESH, 14.0, t.text2, t, tr("Refresh devices")).on_press(|s: &mut App| s.devices = crate::audio::output::devices()))
                .child(picker("device-picker", &current_device, t, devices, |s, id| {
                    s.settings.device = (id != DEFAULT_DEVICE).then(|| id.to_string());
                    s.engine.set_device(s.settings.device.clone());
                    s.save_settings();
                })),
            t,
        ));
        let tc = s.settings.transcode;
        let mut qualities: Vec<(String, String)> = vec![("original".into(), tr("Original").into())];
        qualities.extend(Transcode::CHOICES.iter().map(|t| (t.id(), t.label())));
        c = c.child(setting(
            tr("Streaming quality"),
            &match tc {
                None => tr("Original plays every file as it is on the server, bit for bit. Pick a transcode to use less data on mobile internet or a slow connection.").to_string(),
                Some(tc) => trf(
                    "The server converts songs to {format} as they stream: about {mb} MB an hour instead of up to 300 MB for lossless files. Applies from the next song; needs the server's {server} transcoding (Navidrome has it by default).",
                    &[("format", &tc.label()), ("mb", &tc.mb_per_hour()), ("server", &tc.format.label())],
                ),
            },
            picker("quality-picker", &tc.map_or("original".to_string(), |t| t.id()), t, qualities, |s, id| s.set_transcode(Transcode::from_id(id))),
            t,
        ));
        let metered = s.settings.metered;
        let mut mq: Vec<(String, String)> = vec![("same".into(), tr("Same as above").into())];
        mq.extend(Transcode::CHOICES.iter().map(|t| (t.id(), t.label())));
        c = c.child(setting(
            tr("On mobile internet"),
            &trf(
                "Used automatically on a metered connection: a phone's hotspot, mobile data, or a network marked metered. {status}",
                &[("status", &if s.metered { tr("You're on one now.") } else { tr("You're not on one now.") })],
            ),
            picker("metered-picker", &metered.map_or("same".to_string(), |t| t.id()), t, mq, |s, id| {
                s.settings.metered = Transcode::from_id(id);
                s.save_settings();
                if s.metered {
                    s.preload_next();
                }
            }),
            t,
        ));
        let xf = s.settings.crossfade;
        c = c.child(setting(
            tr("Crossfade"),
            tr("Overlaps the end of a song with the start of the next. Never within an album, so live records and mixes stay gapless."),
            picker("crossfade-picker", &xf.to_string(), t, CROSSFADES.iter().map(|n| (n.to_string(), if *n == 0 { tr("Off").to_string() } else { trf("{n} seconds", &[("n", &n)]) })).collect(), |s, id| {
                if let Ok(n) = id.parse::<u32>() {
                    s.settings.crossfade = n;
                    s.engine.set_crossfade(n as f64);
                    s.save_settings();
                    s.preload_next();
                }
            }),
            t,
        ));
        let eq = &s.settings.eq;
        c = c.child(setting(
            tr("Headphone EQ"),
            &if eq.active() { trf("On: {name}", &[("name", &if eq.name.is_empty() { tr("custom") } else { &eq.name })]) } else if eq.filters.is_empty() { tr("Correct your headphones' sound with AutoEq's measurements.").to_string() } else { trf("Off ({name})", &[("name", &eq.name)]) },
            widgets::pill("open-eq", tr("Open EQ"), None, false, t).on_press(|s: &mut App| s.open_eq()),
            t,
        ));
        if cfg!(target_os = "windows") {
            let ex = s.settings.exclusive;
            c = c.child(setting(
                tr("Exclusive mode"),
                tr("Takes the output device for Tonearm alone and opens it at each song's sample rate, past the Windows mixer: bit-perfect, but other apps can't play sound meanwhile. Falls back to shared mode when the device refuses."),
                switch("exclusive", ex, t).on_press(|s: &mut App| {
                    s.settings.exclusive = !s.settings.exclusive;
                    s.engine.set_exclusive(s.settings.exclusive);
                    s.save_settings();
                }),
                t,
            ));
        }
        let match_rate = s.settings.match_rate;
        c = c.child(setting(
            tr("Match the device to each song's sample rate"),
            if cfg!(target_os = "macos") {
                tr("Switches your output to 44.1, 48, 96 or 192 kHz as songs change, so nothing is resampled. Off: one rate, resampled in high quality.")
            } else {
                tr("Opens the device at the song's rate when it accepts it. Windows usually mixes at one rate set in Sound settings; Tonearm resamples to it in high quality.")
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
            tr("Evens out loudness using the tags in your files. Off keeps every sample as it is in the file."),
            picker("rg-picker", rg, t, vec![("off".into(), tr("Off").into()), ("track".into(), tr("Track").into()), ("album".into(), tr("Album").into())], |s, id| {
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
            tr("Scrobble plays"),
            tr("Tells the server what you listen to, for play counts, Most played and Last.fm."),
            switch("scrobble", scrobble, t).on_press(|s: &mut App| {
                s.settings.scrobble = !s.settings.scrobble;
                s.save_settings();
            }),
            t,
        ));
        let sync = s.settings.sync_queue;
        c = c.child(setting(
            tr("Sync the queue with the server"),
            tr("Saves your queue and position, so you can pick up where you left off on another device."),
            switch("sync-queue", sync, t).on_press(|s: &mut App| {
                s.settings.sync_queue = !s.settings.sync_queue;
                s.save_settings();
            }),
            t,
        ));
    }

    if tab == SettingsTab::General {
        c = c.child(section(tr("APPEARANCE"), t));
        let theme = match s.settings.theme {
            ThemePref::System => "system",
            ThemePref::Dark => "dark",
            ThemePref::Light => "light",
        };
        c = c.child(setting(
            tr("Theme"),
            tr("Follow the system, or always dark or light."),
            picker("theme-picker", theme, t, vec![("system".into(), tr("System").into()), ("dark".into(), tr("Dark").into()), ("light".into(), tr("Light").into())], |s, id| {
                s.settings.theme = match id {
                    "dark" => ThemePref::Dark,
                    "light" => ThemePref::Light,
                    _ => ThemePref::System,
                };
                s.save_settings();
            }),
            t,
        ));
        let lang_label = |code: &str| crate::i18n::LANGUAGES.iter().find(|l| l.0 == code).map_or("English", |l| l.1);
        let mut langs: Vec<(String, String)> = vec![(String::new(), trf("System ({language})", &[("language", &lang_label(crate::i18n::system_language().unwrap_or("en")))]))];
        langs.extend(crate::i18n::LANGUAGES.iter().map(|l| (l.0.to_string(), l.1.to_string())));
        c = c.child(setting(
            tr("Language"),
            tr("The language Tonearm's menus, buttons and messages are in."),
            picker("language-picker", &s.settings.language, t, langs, |s, id| {
                s.settings.language = id.to_string();
                crate::i18n::set_language(id);
                s.save_settings();
            }),
            t,
        ));
        let tint = s.settings.accent_from_art;
        c = c.child(setting(
            tr("Colour from the artwork"),
            tr("Tints buttons and highlights with the colours of the cover that plays."),
            switch("accent-art", tint, t).on_press(|s: &mut App| {
                s.settings.accent_from_art = !s.settings.accent_from_art;
                s.save_settings();
            }),
            t,
        ));

        c = c.child(sidebar_section(s, t));
    }

    if tab == SettingsTab::Library {
        c = c.child(section(tr("LIBRARY"), t));
        c = c.child(setting(
            tr("Scan the library"),
            &s.scan.clone().unwrap_or_else(|| tr("Asks the server to look for new and changed files. Needs an admin account.").into()),
            widgets::pill("scan", if s.scan.is_some() { tr("Scanning…") } else { tr("Scan now") }, None, false, t).on_press(|s: &mut App| {
                if s.scan.is_none() {
                    s.start_scan();
                }
            }),
            t,
        ));

        let hist = s.settings.history;
        c = c.child(setting(
            tr("Listening history"),
            if s.settings.stats_sync.on() {
                tr("Keeps what you play, and when, on this computer for the History and Statistics pages, and sends it to your Tonearm Sync server.")
            } else {
                tr("Keeps what you play, and when, on this computer for the History and Statistics pages. Nothing leaves it.")
            },
            switch("history-on", hist, t).on_press(move |s: &mut App| s.set_history_enabled(!hist)),
            t,
        ));

        let lyrics_on = s.settings.lyric_search;
        c = c.child(setting(tr("Search lyrics"), &lyric_search_detail(s), switch("lyric-search-on", lyrics_on, t).on_press(move |s: &mut App| s.set_lyric_search(!lyrics_on)), t));
        if lyrics_on {
            let in_memory = s.settings.lyrics_in_memory;
            let detail = if in_memory {
                tr("Lyrics searches are instant. Off, the lyrics stay on disk and are read in only while you search.")
            } else {
                tr("The lyrics stay on disk and are read in while you search, so the first search takes a moment. On, they stay in memory for instant searches.")
            };
            c = c.child(setting(tr("Keep lyrics in memory"), detail, switch("lyrics-in-memory", in_memory, t).on_press(move |s: &mut App| s.set_lyrics_in_memory(!in_memory)), t));
        }
    }

    if tab == SettingsTab::Services {
        c = c.child(integrations_section(s, t));
        c = c.child(sync_section(s, t));
    }
    if tab == SettingsTab::Addons {
        c = c.child(super::addons::settings_section(s, t));
    }

    if tab == SettingsTab::Library {
        c = c.child(section(tr("DOWNLOADS"), t));
        let oq = s.settings.offline_quality;
        let mut oqs: Vec<(String, String)> = vec![("original".into(), tr("Original files").into())];
        oqs.extend(Transcode::CHOICES.iter().map(|t| (t.id(), t.label())));
        c = c.child(setting(
            tr("Download quality"),
            &trf(
                "What albums and playlists you download are kept as. {size} on disk now, in {kept}.",
                &[
                    ("size", &fmt_bytes(s.offline.bytes())),
                    ("kept", &if s.offline.is_empty() { tr("no downloads").to_string() } else { trf("{albums} albums and {playlists} playlists", &[("albums", &s.offline.index.albums.len()), ("playlists", &s.offline.index.playlists.len())]) }),
                ],
            ),
            picker("offline-quality", &oq.map_or("original".to_string(), |t| t.id()), t, oqs, |s, id| {
                s.settings.offline_quality = Transcode::from_id(id);
                s.save_settings();
            }),
            t,
        ));

        c = c.child(section(tr("MEMORY"), t));
        let budget = s.settings.art_memory_mb;
        let mut budgets: Vec<(String, String)> = ART_BUDGETS_MB.iter().map(|mb| (mb.to_string(), fmt_mb(*mb))).collect();
        if !ART_BUDGETS_MB.contains(&budget) {
            budgets.push((budget.to_string(), fmt_mb(budget)));
        }
        c = c.child(setting(
            tr("Cover art in memory"),
            &trf("Decoded covers kept for quick drawing: {used} of {budget} used, {count} covers.", &[("used", &fmt_bytes(s.art.memory_bytes() as u64)), ("budget", &fmt_mb(budget)), ("count", &s.art.entry_count())]),
            picker("art-budget", &budget.to_string(), t, budgets, |s, id| {
                if let Ok(mb) = id.parse::<u32>() {
                    s.settings.art_memory_mb = mb;
                    s.art.set_budget_mb(mb);
                    s.save_settings();
                }
            }),
            t,
        ));
        let mem = s.settings.stream_memory;
        c = c.child(setting(
            tr("Stream songs into memory"),
            &if mem {
                trf("The playing song and the ones downloading ahead stay in memory, never on disk. Now: {memory}.", &[("memory", &fmt_bytes(crate::audio::source::memory_bytes()))])
            } else {
                tr("Off: songs stream into temporary files on disk, so even a 200 MB hi-res file costs almost no memory.").to_string()
            },
            switch("stream-memory", mem, t).on_press(|s: &mut App| {
                s.settings.stream_memory = !s.settings.stream_memory;
                s.engine.set_memory(s.settings.stream_memory);
                s.save_settings();
            }),
            t,
        ));
        let ahead = s.settings.prefetch;
        let mut counts: Vec<(String, String)> =
            PREFETCH_COUNTS.iter().map(|n| (n.to_string(), if *n == 1 { tr("Next song").to_string() } else { trf("Next {n} songs", &[("n", &n)]) })).collect();
        if !PREFETCH_COUNTS.contains(&ahead) {
            counts.push((ahead.to_string(), trf("Next {n} songs", &[("n", &ahead)])));
        }
        c = c.child(setting(
            tr("Download ahead"),
            tr("Once a song has downloaded, the songs after it download too, one at a time, so they start at once and play gaplessly."),
            picker("prefetch", &ahead.to_string(), t, counts, |s, id| {
                if let Ok(n) = id.parse::<u32>() {
                    s.settings.prefetch = n.clamp(1, 50);
                    s.save_settings();
                    s.preload_next();
                }
            }),
            t,
        ));
    }
    if tab == SettingsTab::Shortcuts {
        c = c.child(row().w_full().justify_between().center_y().child(section(tr("KEYBOARD SHORTCUTS"), t)).child(if s.settings.shortcuts.is_empty() {
            el()
        } else {
            widgets::link("shortcuts-reset", tr("Reset to defaults"), t).mt(24.0).on_press(|s: &mut App| s.reset_shortcuts())
        }));
        c = c.child(text(tr("Click a shortcut, then press the keys you want. Backspace removes it, Escape keeps it.")).font(ty::SMALL.lh(17.0)).color(t.text3).wrap().w(inner).mb(4.0));
        for sc in crate::app::shortcuts::SHORTCUTS {
            let recording = s.recording_shortcut == Some(sc.id);
            let label = s.shortcut_label(sc.id);
            let id = sc.id;
            let key = format!("sc-{id}");
            let cap = row()
                .key(key)
                .h(28.0)
                .min_w(96.0)
                .px(10.0)
                .center()
                .radius(7.0)
                .fill(if recording { t.accent_soft } else { t.field })
                .border(1.0, if recording { t.accent } else { t.line })
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(format!("{}: {}", tr(sc.label), if label.is_empty() { tr("not set") } else { &label }))
                .on_press(move |s: &mut App| s.recording_shortcut = if s.recording_shortcut == Some(id) { None } else { Some(id) })
                .child(text(if recording { tr("Press keys…").to_string() } else if label.is_empty() { tr("Not set").to_string() } else { label }).font(ty::SMALL_STRONG).color(if recording { t.accent } else { t.text2 }));
            c = c.child(row().w_full().py(7.0).gap(24.0).center_y().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(text(tr(sc.label)).font(ty::BODY).color(t.text).grow(1.0).min_w(0.0)).child(cap));
        }
    }

    if tab == SettingsTab::General {
        if s.updates.enabled() {
            c = c.child(section(tr("UPDATES"), t));
            let auto = s.settings.auto_update;
            c = c.child(setting(
                tr("Update automatically"),
                tr("Looks for new versions, downloads them in the background and installs them when you quit Tonearm."),
                switch("auto-update", auto, t).on_press(move |s: &mut App| s.set_auto_update(!auto)),
                t,
            ));
            c = c.child(update_status(s, t));
        }

        c = c.child(section(tr("ABOUT"), t));
        c = c.child(setting(
            &format!("Tonearm {}", env!("CARGO_PKG_VERSION")),
            tr("Free software from Perorbis under the GNU General Public License, version 3: share it and change it. Here are the components it's built on, and the notices their licenses ask to show."),
            widgets::pill("licenses", tr("Open-source licenses"), None, false, t).on_press(|s: &mut App| s.navigate(crate::app::Route::Licenses)),
            t,
        ));
    }

    col().w_full().pb(48.0).px(PAGE_PAD).items_center().child(c)
}

fn tab_label(tab: SettingsTab) -> &'static str {
    match tab {
        SettingsTab::General => tr("General"),
        SettingsTab::Playback => tr("Playback"),
        SettingsTab::Library => tr("Library"),
        SettingsTab::Services => tr("Services"),
        SettingsTab::Addons => tr("Add-ons"),
        SettingsTab::Shortcuts => tr("Shortcuts"),
    }
}

/// The tabs under the title; the page shows one at a time.
fn tabs(current: SettingsTab, t: &Theme) -> El {
    let mut r = row().key("settings-tabs").w_full().gap(8.0).mt(16.0).flex_wrap();
    for tab in SettingsTab::ALL {
        r = r.child(widgets::pill(&format!("settings-tab-{tab:?}").to_lowercase(), tab_label(tab), None, tab == current, t).on_press(move |s: &mut App| s.settings_tab = tab));
    }
    r
}

/// Which pages the sidebar shows, and in what order.
fn sidebar_section(s: &App, t: &Theme) -> El {
    use crate::app::sidebar::{self, PLAYLISTS};
    let changed = !s.settings.sidebar_hidden.is_empty() || !s.settings.sidebar_order.is_empty();
    let reset = if changed { widgets::pill("sidebar-reset", tr("Reset"), None, false, t).on_press(|s: &mut App| s.reset_sidebar()) } else { el() };
    let mut c = col()
        .w_full()
        .child(row().w_full().justify_between().center_y().child(section(tr("SIDEBAR"), t)).child(reset))
        .child(text(tr("Choose what the sidebar shows, and in what order. Hidden pages stay a ⌘K or shortcut away; right-click the sidebar to hide something quickly.")).font(ty::SMALL.lh(17.0)).color(t.text3).wrap().mb(6.0));
    let order = sidebar::ordered(&s.settings.sidebar_order);
    let last = order.len() - 1;
    let arrow = |key: String, ic: &'static rune::Icon, label: &str, enabled: bool| {
        let b = widgets::icon_button(&key, ic, 13.0, if enabled { t.text2 } else { t.text3.alpha(0.4) }, t, label);
        if enabled { b } else { b.opacity(0.5) }
    };
    for (i, key) in order.iter().copied().enumerate() {
        let on = s.sidebar_shows(key);
        let up = arrow(format!("sb-up-{key}"), &super::icons::CHEVRON_UP, tr("Move Up"), i > 0);
        let down = arrow(format!("sb-down-{key}"), &super::icons::CHEVRON_DOWN, tr("Move Down"), i < last);
        let up = if i > 0 { up.on_press(move |s: &mut App| s.move_sidebar_page(key, -1)) } else { up };
        let down = if i < last { down.on_press(move |s: &mut App| s.move_sidebar_page(key, 1)) } else { down };
        c = c.child(
            row()
                .key(format!("sb-row-{key}"))
                .w_full()
                .h(42.0)
                .gap(12.0)
                .center_y()
                .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                .child(rune::icon(super::page_icon(key), 16.0).color(if on { t.text2 } else { t.text3 }))
                .child(text(sidebar::label(key).to_string()).font(ty::BODY_STRONG).color(if on { t.text } else { t.text3 }).grow(1.0).min_w(0.0))
                .child(row().gap(2.0).child(up).child(down))
                .child(switch(&format!("sb-show-{key}"), on, t).on_press(move |s: &mut App| s.set_sidebar_shown(key, !on))),
        );
    }
    let on = s.sidebar_shows(PLAYLISTS);
    c = c.child(
        row()
            .key("sb-row-playlists")
            .w_full()
            .h(42.0)
            .gap(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(rune::icon(super::page_icon(PLAYLISTS), 16.0).color(if on { t.text2 } else { t.text3 }))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(tr("Playlists")).font(ty::BODY_STRONG).color(if on { t.text } else { t.text3 }))
                    .child(text(tr("With their folders: make one with + beside PLAYLISTS, then drag playlists and folders into it.")).font(ty::SMALL).color(t.text3).wrap()),
            )
            .child(switch("sb-show-playlists", on, t).on_press(move |s: &mut App| s.set_sidebar_shown(PLAYLISTS, !on))),
    );
    // Add-ons with a page of their own: the group, then each one.
    let addons = s.sidebar_capable_addons();
    if addons.is_empty() {
        return c;
    }
    let group = s.sidebar_shows(sidebar::ADDONS);
    c = c.child(
        row()
            .key("sb-row-addons")
            .w_full()
            .min_h(42.0)
            .py(6.0)
            .gap(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            // Lines up with the icons of the rows above.
            .child(el().w(16.0))
            .child(
                col()
                    .grow(1.0)
                    .min_w(0.0)
                    .child(text(tr("Add-ons")).font(ty::BODY_STRONG).color(if group { t.text } else { t.text3 }))
                    .child(text(tr("Add-ons that have a page of their own get a link under ADD-ONS.")).font(ty::SMALL).color(t.text3).wrap()),
            )
            .child(switch("sb-show-addons", group, t).on_press(move |s: &mut App| s.set_sidebar_shown(sidebar::ADDONS, !group))),
    );
    for addon in addons {
        let key = sidebar::addon_key(addon.id());
        let on = s.sidebar_shows(&key);
        let row_el = row()
            .key(format!("sb-row-addon-{}", addon.id()))
            .w_full()
            .h(42.0)
            .pl(28.0)
            .gap(12.0)
            .center_y()
            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
            .child(rune::icon(super::addon_icon(&addon.manifest.icon), 16.0).color(if on && group { t.text2 } else { t.text3 }))
            .child(text(addon.manifest.name.clone()).font(ty::BODY_STRONG).color(if on && group { t.text } else { t.text3 }).grow(1.0).min_w(0.0))
            .child(switch(&format!("sb-show-addon-{}", addon.id()), on, t).on_press(move |s: &mut App| s.set_sidebar_shown(&key, !on)));
        // Hidden with the group, whatever its own switch says.
        c = c.child(if group { row_el } else { row_el.opacity(0.55) });
    }
    c
}

/// A password or token field.
fn secret_field(key: &'static str, edit: &rune::TextEdit, placeholder: &str, t: &Theme, access: fn(&mut App) -> &mut rune::TextEdit, submit: fn(&mut App)) -> El {
    row().w(240.0).h(34.0).px(10.0).center_y().radius(8.0).fill(t.field).border(1.0, t.line).focus_within_ring(2.0, 0.0, t.accent).child(
        rune::text_input(edit, ty::BODY).selection_color(t.selection)
            .key(key)
            .single_line()
            .on_edit(access)
            .on_submit(move |s: &mut App, _| submit(s))
            .placeholder(placeholder, t.text3)
            .color(t.text)
            .grow(1.0)
            .min_w(0.0),
    )
}

/// "just now", "12 min ago", "3 h ago", "2 days ago".
fn ago(at: u64) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let s = now.saturating_sub(at);
    if s < 60 {
        tr("just now").into()
    } else if s < 3600 {
        trf("{n} min ago", &[("n", &(s / 60))])
    } else if s < 2 * 86_400 {
        trf("{n} h ago", &[("n", &(s / 3600))])
    } else {
        trf("{n} days ago", &[("n", &(s / 86_400))])
    }
}

/// A text field for an address.
fn plain_field(key: &'static str, edit: &rune::TextEdit, placeholder: &str, t: &Theme, access: fn(&mut App) -> &mut rune::TextEdit, submit: fn(&mut App)) -> El {
    row().w(240.0).h(34.0).px(10.0).center_y().radius(8.0).fill(t.field).border(1.0, t.line).focus_within_ring(2.0, 0.0, t.accent).child(
        rune::text_input(edit, ty::BODY).selection_color(t.selection)
            .key(key)
            .single_line()
            .on_edit(access)
            .on_submit(move |s: &mut App, _| submit(s))
            .placeholder(placeholder, t.text3)
            .color(t.text)
            .grow(1.0)
            .min_w(0.0),
    )
}

/// Tonearm Sync: the statistics of every computer you use, on your sync server.
fn sync_section(s: &App, t: &Theme) -> El {
    let ss = &s.stats_sync;
    let cfg = &s.settings.stats_sync;
    let mut c = col().w_full().child(section(tr("TONEARM SYNC"), t));
    if let Some(e) = &ss.error {
        c = c.child(text(e.clone()).key("sync-error").font(ty::SMALL).color(t.danger).wrap().mt(8.0));
    }
    if !cfg.on() {
        let detail = tr("Statistics from all your computers in one place, and on the web. Enter your Tonearm Sync server and the token it gave you. Without it, the statistics count this computer.");
        let control = if ss.connecting {
            widgets::pill("sync-connect", tr("Connecting…"), None, false, t).opacity(0.55)
        } else {
            row()
                .gap(8.0)
                .center_y()
                .child(
                    col()
                        .gap(8.0)
                        .child(plain_field("sync-url", &ss.url, tr("Server address"), t, |s| &mut s.stats_sync.url, |s| s.connect_stats_sync()))
                        .child(secret_field("sync-token", &ss.token, tr("Token"), t, |s| &mut s.stats_sync.token, |s| s.connect_stats_sync())),
                )
                .child(widgets::pill("sync-connect", tr("Connect"), None, true, t).on_press(|s: &mut App| s.connect_stats_sync()))
        };
        return c.child(setting(tr("Sync statistics"), detail, control, t));
    }
    let host = cfg.url.trim_start_matches("https://").trim_start_matches("http://");
    let others = match ss.others.len() {
        0 => tr("No other computer syncs yet.").to_string(),
        1 => trf("Also counts {name}.", &[("name", &ss.others[0].name)]),
        n => trf("Also counts {n} other computers.", &[("n", &n)]),
    };
    let when = if ss.busy {
        tr("Syncing…").to_string()
    } else {
        match ss.last {
            Some(at) => trf("Last synced {when}.", &[("when", &ago(at))]),
            None => tr("Not synced yet in this session.").to_string(),
        }
    };
    let detail = trf("{account} on {host}, as {device}. {others} {when}", &[("account", &cfg.account), ("host", &host), ("device", &cfg.device_name), ("others", &others), ("when", &when)]);
    let sync_now = widgets::pill("sync-now", tr("Sync now"), None, false, t);
    let sync_now = if ss.busy { sync_now.opacity(0.55) } else { sync_now.on_press(|s: &mut App| s.sync_stats_now()) };
    let web = cfg.url.clone();
    let control = row()
        .gap(8.0)
        .center_y()
        .child(widgets::pill("sync-web", tr("Open on the Web"), Some(&super::icons::EXTERNAL), false, t).on_press_tx(move |_: &mut App, tx: &mut Tx| {
            let _ = tx.open_url(&web);
        }))
        .child(sync_now)
        .child(widgets::pill("sync-disconnect", tr("Disconnect"), None, false, t).on_press_tx(|_: &mut App, tx: &mut Tx| {
            let menu = PopupMenu::new()
                .item(PopupItem::new("keep", tr("Disconnect")))
                .item(PopupItem::new("remove", tr("Disconnect and Remove This Computer's Listens From the Server")))
                .separator()
                .item(PopupItem::new("cancel", tr("Cancel")));
            tx.popup_menu(menu, "sync-disconnect", |s: &mut App, picked, _| match picked {
                Some("keep") => s.disconnect_stats_sync(false),
                Some("remove") => s.disconnect_stats_sync(true),
                _ => {}
            });
        }));
    c = c.child(setting(tr("Sync statistics"), &detail, control, t));
    premium_settings(s, c, t)
}

/// What the Tonearm Sync account adds beyond the statistics, each when the account has it.
fn premium_settings(s: &App, mut c: El, t: &Theme) -> El {
    use crate::app::Load;
    use crate::cloud;
    if let Some(e) = &s.cloud.settings_error {
        c = c.child(text(e.clone()).font(ty::SMALL).color(t.danger).wrap().mt(8.0));
    }
    if s.has_feature(cloud::SETTINGS) {
        let on = s.settings.stats_sync.settings;
        c = c.child(setting(
            tr("Sync settings"),
            tr("Your theme, language, EQ, crossfade, ReplayGain, keyboard shortcuts, sidebar, playlist folders and sorting follow you to your other computers. The output device, memory, streaming quality and downloads stay with each computer."),
            switch("sync-settings", on, t).on_press(move |s: &mut App| s.set_settings_sync(!on)),
            t,
        ));
    }
    if s.has_feature(cloud::RECAPS) {
        match &s.cloud.recap_settings {
            Load::Ready(r) => {
                let kinds: [(&'static str, &str, &str, bool, fn(&mut cloud::RecapSettings, bool)); 3] = [
                    ("recap-weekly", tr("Weekly recap"), tr("Every Monday: last week's listening, top songs, artists and albums."), r.weekly, |r, on| r.weekly = on),
                    ("recap-monthly", tr("Monthly recap"), tr("On the first of each month: the month before, against the one before that."), r.monthly, |r, on| r.monthly = on),
                    ("recap-yearly", tr("Yearly recap"), tr("On New Year's Day: your year in music, to look back on and share."), r.yearly, |r, on| r.yearly = on),
                ];
                for (key, title, detail, on, set) in kinds {
                    c = c.child(setting(title, detail, switch(key, on, t).on_press(move |s: &mut App| s.change_recaps(|r| set(r, !on))), t));
                }
                if r.weekly || r.monthly || r.yearly {
                    let saved = r.email.clone().unwrap_or_default();
                    let typed = s.cloud.recap_email.text.trim().to_string();
                    let mut control = row().gap(8.0).center_y().child(plain_field("recap-email", &s.cloud.recap_email, tr("Email address"), t, |s| &mut s.cloud.recap_email, |s| s.change_recaps(|_| {})));
                    if typed != saved {
                        control = control.child(widgets::pill("recap-email-save", tr("Save"), None, true, t).on_press(|s: &mut App| s.change_recaps(|_| {})));
                    }
                    c = c.child(setting(tr("Email recaps"), tr("Optional: recaps also come by email. They're always on the web and on the Statistics page."), control, t));
                }
            }
            Load::Failed(e) => c = c.child(setting(tr("Recaps"), e, widgets::pill("recaps-retry", tr("Try again"), None, false, t).on_press(|s: &mut App| s.load_recaps()), t)),
            _ => {}
        }
    }
    if s.has_feature(cloud::REMOTE) {
        let on = s.settings.stats_sync.remote;
        let detail = if on {
            trf("Open {url}/remote on your phone, signed in to Tonearm Sync, to see what plays here and control it.", &[("url", &crate::stats_sync::normalize_url(&s.settings.stats_sync.url))])
        } else {
            tr("Lets your phone, or any browser signed in to Tonearm Sync, see what plays here and play, pause, skip and change the volume.").to_string()
        };
        c = c.child(setting(tr("Remote control"), &detail, switch("remote-on", on, t).on_press(move |s: &mut App| s.set_remote(!on)), t));
    }
    if s.has_feature(cloud::TOGETHER) || s.settings.stats_sync.on() {
        c = c.child(together_setting(s, t));
    }
    c
}

/// Listening together: start a session, join one, or see who's in yours.
fn together_setting(s: &App, t: &Theme) -> El {
    let cl = &s.cloud;
    if let Some(tg) = &cl.together {
        let others: Vec<&str> = tg.members.iter().filter(|m| m.device != s.settings.stats_sync.device).map(|m| m.name.as_str()).collect();
        let detail = if tg.host {
            if others.is_empty() {
                trf("Your session's code is {code}. Whoever joins with it hears what you play, where you are in it.", &[("code", &tg.code)])
            } else {
                trf("Session {code}: {names} listening with you.", &[("code", &tg.code), ("names", &others.join(", "))])
            }
        } else {
            trf("Following {name} in session {code}. Songs play from your own server.", &[("name", &tg.leader), ("code", &tg.code)])
        };
        let code = tg.code.clone();
        let mut control = row().gap(8.0).center_y();
        if tg.host {
            control = control.child(widgets::pill("together-copy", tr("Copy Code"), None, false, t).on_press(move |s: &mut App| {
                s.pending_copy = Some(code.clone());
                s.toast(tr("Code copied"));
            }));
        }
        control = control.child(widgets::pill("together-leave", if tg.host { tr("End Session") } else { tr("Leave") }, None, false, t).on_press(|s: &mut App| s.leave_together()));
        return setting(tr("Listen together"), &detail, control, t);
    }
    let detail = cl.together_error.clone().unwrap_or_else(|| tr("Start a session and share its code: friends who join hear what you play, in step, from their own Navidrome server. Joining needs a Tonearm Sync account; starting one needs the plan with Listen Together.").into());
    let busy = cl.together_busy;
    let mut control = row()
        .gap(8.0)
        .center_y()
        .child(plain_field("together-code", &cl.together_code, tr("Code"), t, |s| &mut s.cloud.together_code, |s| s.join_together()).w(110.0))
        .child(widgets::pill("together-join", tr("Join"), None, false, t).on_press(|s: &mut App| s.join_together()));
    if s.has_feature(crate::cloud::TOGETHER) {
        control = control.child(widgets::pill("together-start", tr("Start Session"), None, true, t).on_press(|s: &mut App| s.start_together()));
    }
    setting(tr("Listen together"), &detail, if busy { control.opacity(0.55) } else { control }, t)
}

/// Last.fm and ListenBrainz (through the server), and lyrics from LRCLIB.
fn integrations_section(s: &App, t: &Theme) -> El {
    use crate::app::Load;
    let i = &s.integrations;
    let mut c = col().w_full().child(section(tr("INTEGRATIONS"), t));
    if !s.settings.scrobble {
        c = c.child(text(tr("Scrobble plays is off (under Playback), so Last.fm and ListenBrainz get nothing from Tonearm.")).font(ty::SMALL).color(t.danger).wrap().mt(6.0));
    }
    match &i.native {
        None => {
            let detail = i.error.clone().unwrap_or_else(|| {
                tr("Your server scrobbles every song Tonearm reports to Last.fm and ListenBrainz once they're connected. Enter your Navidrome password to see and change the connections: it's used once to sign in and never stored.").into()
            });
            let control = if i.signing_in {
                widgets::pill("nd-sign-in", tr("Signing in…"), None, false, t).opacity(0.55)
            } else {
                row()
                    .gap(8.0)
                    .center_y()
                    .child(secret_field("nd-password", &i.password, tr("Password"), t, |s| &mut s.integrations.password, |s| s.integrations_sign_in()))
                    .child(widgets::pill("nd-sign-in", tr("Continue"), None, true, t).on_press(|s: &mut App| s.integrations_sign_in()))
            };
            c = c.child(setting(tr("Last.fm and ListenBrainz"), &detail, control, t));
        }
        Some(_) => {
            if let Some(e) = &i.error {
                c = c.child(text(e.clone()).key("integration-error").font(ty::SMALL).color(t.danger).wrap().mt(8.0));
            }
            let busy = i.busy || i.lastfm_waiting;
            let (detail, control) = match &i.lastfm {
                Load::Ready(l) if l.api_key.is_empty() => (tr("Your server isn't set up for Last.fm: its admin sets ND_LASTFM_APIKEY and ND_LASTFM_SECRET.").to_string(), el()),
                Load::Ready(l) if l.linked => (
                    tr("Connected: your server scrobbles every song you play to your Last.fm profile.").to_string(),
                    widgets::pill("lastfm-disconnect", tr("Disconnect"), None, false, t).on_press(|s: &mut App| s.disconnect_lastfm()),
                ),
                Load::Ready(_) if i.lastfm_waiting => (tr("Allow access on Last.fm's page in your browser; this updates by itself.").to_string(), widgets::pill("lastfm-connect", tr("Waiting for Last.fm…"), None, false, t).opacity(0.55)),
                Load::Ready(_) => (
                    tr("Not connected. Connecting opens Last.fm in your browser to allow your server to scrobble.").to_string(),
                    widgets::pill("lastfm-connect", tr("Connect"), None, true, t).on_press(|s: &mut App| if !s.integrations.lastfm_waiting { s.connect_lastfm() }),
                ),
                Load::Failed(e) => (e.clone(), widgets::pill("links-retry", tr("Try again"), None, false, t).on_press(|s: &mut App| s.refresh_links())),
                _ => (tr("Asking your server…").to_string(), el()),
            };
            c = c.child(setting("Last.fm", &detail, if busy && !matches!(&i.lastfm, Load::Ready(l) if !l.linked) { control.opacity(0.55) } else { control }, t));

            let (detail, control) = match (&i.listenbrainz, &i.lb_token) {
                (Load::Ready(None), _) => (tr("Your server has ListenBrainz turned off (ND_LISTENBRAINZ_ENABLED).").to_string(), el()),
                (Load::Ready(Some(true)), _) => (
                    tr("Connected: your server sends every song you play to ListenBrainz.").to_string(),
                    widgets::pill("lb-disconnect", tr("Disconnect"), None, false, t).on_press(|s: &mut App| s.disconnect_listenbrainz()),
                ),
                (Load::Ready(Some(false)), Some(edit)) => (
                    tr("Paste your user token from listenbrainz.org/settings.").to_string(),
                    row()
                        .gap(8.0)
                        .center_y()
                        .child(widgets::pill("lb-get-token", tr("Get Token"), Some(&super::icons::EXTERNAL), false, t).on_press_tx(|_: &mut App, tx: &mut Tx| {
                            let _ = tx.open_url("https://listenbrainz.org/settings/");
                        }))
                        .child(secret_field("lb-token", edit, tr("User token"), t, |s| s.integrations.lb_token.get_or_insert_with(|| rune::TextEdit::new("").secure()), |s| s.connect_listenbrainz()))
                        .child(widgets::pill("lb-save", tr("Connect"), None, true, t).on_press(|s: &mut App| s.connect_listenbrainz())),
                ),
                (Load::Ready(Some(false)), None) => (
                    tr("Not connected. ListenBrainz is open and free: connect with your user token.").to_string(),
                    widgets::pill("lb-connect", tr("Connect"), None, true, t).on_press(|s: &mut App| s.start_listenbrainz_token()),
                ),
                (Load::Failed(e), _) => (e.clone(), el()),
                _ => (tr("Asking your server…").to_string(), el()),
            };
            c = c.child(setting("ListenBrainz", &detail, if i.busy { control.opacity(0.55) } else { control }, t));
        }
    }
    let lrclib = s.settings.lrclib;
    c.child(setting(
        tr("Lyrics from LRCLIB"),
        tr("When your server has no lyrics for a song, look them up on lrclib.net, a free lyrics library (synced where it has them). Sends the song's title, artist, album and length."),
        switch("lrclib", lrclib, t).on_press(move |s: &mut App| s.set_lrclib(!lrclib)),
        t,
    ))
}
