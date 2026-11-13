//! The window: sidebar, page, queue and player, or the sign-in card.

pub mod detail;
pub mod icons;
pub mod pages;
pub mod player;
pub mod settings;
pub mod stats;
pub mod theme;
pub mod widgets;

use rune::{Color, Cursor, Cx, El, Key, KeyEvent, PointerPress, ScrollSpec, Transition, Tx, col, el, icon, row, text, text_input};

use crate::app::{App, Load, Route, Screen};
use crate::config::ThemePref;
use theme::{PAGE_PAD, QUEUE_W, SIDEBAR_W, TOPBAR_H, Theme, ty};

pub fn view(s: &App, cx: &mut Cx<App>) -> El {
    let dark = match s.settings.theme {
        ThemePref::System => cx.system_dark(),
        ThemePref::Dark => true,
        ThemePref::Light => false,
    };
    let t = Theme::new(dark, s.now_tint());
    cx.caption_color(t.text2);
    match s.screen {
        Screen::Main => main(s, cx, &t),
        Screen::Connecting => connecting(&t),
        Screen::Login => login(s, &t),
    }
}

fn wordmark(t: &Theme, size: f32) -> El {
    // A tonearm over a record: the logo, drawn from the icon set's shapes.
    row()
        .gap(9.0)
        .center_y()
        .child(
            el().size(size, size)
                .radius(size / 2.0)
                .linear_gradient(2.4, [(0.0, t.accent), (1.0, t.accent.mix(Color::BLACK, 0.35))])
                .center()
                .child(el().size(size * 0.34, size * 0.34).radius(size * 0.17).fill(t.bg.alpha(0.85))),
        )
        .child(text("Tonearm").font(if size > 30.0 { ty::TITLE } else { ty::WORDMARK }).color(t.text))
}

fn connecting(t: &Theme) -> El {
    col().key("connecting").w_full().h_full().fill(t.bg).center().gap(18.0).window_drag().child(wordmark(t, 40.0)).child(widgets::loading(t, "Connecting to your server…"))
}

fn field(key: &str, label: &str, edit: &rune::TextEdit, placeholder: &str, t: &Theme, access: fn(&mut App) -> &mut rune::TextEdit) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(label.to_string()).font(ty::SMALL_STRONG).color(t.text2))
        .child(
            row().w_full().h(38.0).px(12.0).center_y().radius(9.0).fill(t.field).border(1.0, t.line).focus_within_ring(2.0, 0.0, t.accent).child(
                text_input(edit, ty::BODY)
                    .key(key)
                    .single_line()
                    .on_edit(access)
                    .on_submit(|s: &mut App, _| s.sign_in())
                    .placeholder(placeholder, t.text3)
                    .color(t.text)
                    .grow(1.0),
            ),
        )
}

fn login(s: &App, t: &Theme) -> El {
    let f = &s.login;
    let mut card = col()
        .key("login-card")
        .w(380.0)
        .padding(32.0)
        .gap(16.0)
        .radius(18.0)
        .fill(t.raised)
        .border(1.0, t.line)
        .shadow(24.0, 60.0, t.shadow)
        .child(wordmark(t, 34.0).mb(4.0))
        .child(text("Sign in to your Navidrome server to play your library in its original quality.").font(ty::BODY.lh(19.0)).color(t.text2).wrap().w_full())
        .child(field("server", "Server", &f.server, "music.example.com", t, |s| &mut s.login.server))
        .child(field("user", "Username", &f.user, "you", t, |s| &mut s.login.user))
        .child(field("password", "Password", &f.password, "••••••••", t, |s| &mut s.login.password));
    if let Some(e) = &f.error {
        card = card.child(text(e.clone()).key("login-error").font(ty::SMALL).color(t.danger).wrap().w_full());
    }
    let button = row()
        .key("sign-in")
        .w_full()
        .h(40.0)
        .center()
        .radius(10.0)
        .fill(t.accent)
        .hover(Color::WHITE.alpha(0.12))
        .cursor(Cursor::Pointer)
        .role("button")
        .label("Sign in")
        .focusable(true)
        .on_press(|s: &mut App| s.sign_in())
        .child(text(if f.busy { "Connecting…" } else { "Sign in" }).font(ty::BODY_STRONG).color(t.on_accent));
    card = card.child(button.mt(4.0)).child(text("Your password isn't stored: only a salted token, in the system keychain.").font(ty::SMALL).color(t.text3).wrap().w_full());
    col().w_full().h_full().center().window_drag().radial_gradient([0.5, 0.0], [900.0, 700.0], [(0.0, t.wash(None, 0.6)), (1.0, t.bg)]).fill(t.bg).child(card)
}

fn nav_item(s: &App, key: &str, label: &str, ic: &'static rune::Icon, route: Route, t: &Theme) -> El {
    let active = s.route == route && !s.now_playing;
    let r = route.clone();
    row()
        .key(key)
        .h(34.0)
        .px(10.0)
        .gap(11.0)
        .center_y()
        .radius(8.0)
        .fill(if active { t.selected } else { Color::TRANSPARENT })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("link")
        .label(label)
        .on_press(move |s: &mut App| {
            if s.route == r {
                s.now_playing = false;
                s.refresh();
            } else {
                s.navigate(r.clone());
            }
        })
        .child(icon(ic, 17.0).color(if active { t.accent } else { t.text2 }))
        .child(text(label.to_string()).font(ty::NAV).color(if active { t.text } else { t.text2 }))
}

fn sidebar(s: &App, cx: &mut Cx<App>, t: &Theme) -> El {
    let insets = cx.chrome_insets();
    let top = TOPBAR_H.max(insets.height);
    let search = row()
        .key("search-box")
        .w_full()
        .h(34.0)
        .px(10.0)
        .gap(8.0)
        .center_y()
        .radius(9.0)
        .fill(t.field)
        .focus_within_ring(2.0, 0.0, t.accent)
        .child(icon(&widgets_icons::SEARCH, 14.0).color(t.text3))
        .child(
            text_input(&s.search, ty::BODY)
                .key("search")
                .single_line()
                .on_edit(|s: &mut App| &mut s.search)
                .on_input_change(|s: &mut App, _| s.search_changed())
                .placeholder("Search", t.text3)
                .color(t.text)
                .grow(1.0),
        );
    let mut nav = col()
        .gap(2.0)
        .child(nav_item(s, "nav-home", "Home", &icons::HOME, Route::Home, t))
        .child(nav_item(s, "nav-albums", "Albums", &icons::ALBUM, Route::Albums, t))
        .child(nav_item(s, "nav-artists", "Artists", &icons::ARTIST, Route::Artists, t))
        .child(nav_item(s, "nav-songs", "Songs", &icons::SONGS, Route::Songs, t))
        .child(nav_item(s, "nav-genres", "Genres", &icons::GENRES, Route::Genres, t))
        .child(nav_item(s, "nav-favorites", "Favorites", &icons::HEART, Route::Favorites, t))
        .child(nav_item(s, "nav-stats", "Statistics", &icons::CHART, Route::Stats, t));
    nav = nav.child(
        row()
            .mt(22.0)
            .mb(4.0)
            .px(10.0)
            .justify_between()
            .center_y()
            .child(text("PLAYLISTS").font(ty::CAPTION).color(t.text3))
            .child(widgets::icon_button("new-playlist", &icons::PLUS, 13.0, t.text2, t, "New Playlist").on_press(|s: &mut App| s.new_playlist(vec![]))),
    );
    let mut lists = col().gap(1.0);
    match &s.playlists {
        Load::Ready(pls) if !pls.is_empty() => {
            for p in pls {
                let active = s.route == Route::Playlist(p.id.clone()) && !s.now_playing;
                let id = p.id.clone();
                let (mid, mname) = (p.id.clone(), p.name.clone());
                lists = lists.child(
                    row()
                        .key(format!("pl-{}", p.id))
                        .h(32.0)
                        .px(10.0)
                        .gap(10.0)
                        .center_y()
                        .radius(8.0)
                        .fill(if active { t.selected } else { Color::TRANSPARENT })
                        .hover(t.hover)
                        .cursor(Cursor::Pointer)
                        .on_press(move |s: &mut App| s.navigate(Route::Playlist(id.clone())))
                        .on_secondary_press(move |s: &mut App, pp: PointerPress, tx: &mut Tx| detail::sidebar_playlist_menu(s, &mid, &mname, pp, tx))
                        .child(icon(&icons::PLAYLIST, 15.0).color(if active { t.accent } else { t.text3 }))
                        .child(text(p.name.clone()).font(ty::NAV).color(if active { t.text } else { t.text2 }).truncate().grow(1.0).min_w(0.0)),
                );
            }
        }
        Load::Ready(_) => lists = lists.child(text("No playlists yet").font(ty::SMALL).color(t.text3).px(10.0).py(6.0)),
        _ => {}
    }
    let foot = row()
        .w_full()
        .px(10.0)
        .py(12.0)
        .gap(8.0)
        .center_y()
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(nav_item(s, "nav-settings", "Settings", &icons::SETTINGS, Route::Settings, t).grow(1.0));
    col()
        .key("sidebar")
        .w(SIDEBAR_W)
        .h_full()
        .fill(t.sidebar)
        .border_sides([0.0, 1.0, 0.0, 0.0], t.line)
        .child(el().w_full().h(top).window_drag().pl(insets.leading.max(16.0) + 8.0).center_y().child(if insets.leading > 0.0 { el() } else { wordmark(t, 22.0) }))
        .child(el().px(12.0).pb(14.0).child(search))
        .child(col().grow(1.0).min_h(0.0).px(10.0).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(16.0).child(nav.child(lists).pb(16.0)))
        .child(foot)
}

mod widgets_icons {
    pub use super::icons::SEARCH;
}

fn topbar(s: &App, cx: &mut Cx<App>, t: &Theme) -> El {
    let insets = cx.chrome_insets();
    let can_back = !s.back.is_empty();
    let can_fwd = !s.forward.is_empty();
    let nav = row()
        .gap(4.0)
        .child(widgets::icon_button("back", &icons::BACK, 16.0, if can_back { t.text } else { t.text3 }, t, "Back").on_press(|s: &mut App| s.go_back()))
        .child(widgets::icon_button("forward", &icons::FORWARD, 16.0, if can_fwd { t.text } else { t.text3 }, t, "Forward").on_press(|s: &mut App| s.go_forward()));
    let mut right = row().gap(8.0).center_y().pr(insets.trailing + 12.0);
    if let Some(scan) = &s.scan {
        right = right.child(text(scan.clone()).font(ty::SMALL).color(t.text3));
    }
    row()
        .key("topbar")
        .pin(Some(0.0), Some(0.0), Some(0.0), None)
        .h(TOPBAR_H.max(insets.height))
        .pl(16.0)
        .center_y()
        .justify_between()
        .window_drag()
        .backdrop_blur(18.0)
        .fill(t.bg.alpha(0.62))
        .child(nav)
        .child(right)
}

fn page(s: &App, t: &Theme, w: f32) -> El {
    match &s.route {
        Route::Home => pages::home(s, t),
        Route::Albums => pages::albums(s, t, w),
        Route::Artists => pages::artists(s, t, w),
        Route::Songs => pages::songs(s, t, w),
        Route::Genres => pages::genres(s, t, w),
        Route::Favorites => pages::favorites(s, t, w),
        Route::Search => pages::search(s, t, w),
        Route::Album(id) => detail::album(s, id, t, w),
        Route::Artist(id) => detail::artist(s, id, t, w),
        Route::Playlist(id) => detail::playlist(s, id, t, w),
        Route::Genre(g) => detail::genre(s, g, t, w),
        Route::Settings => settings::view(s, t, w),
        Route::Stats => stats::view(s, t, w),
    }
}

fn toasts(s: &App, t: &Theme) -> El {
    let mut c = col().pin(None, None, Some(0.0), Some(PAGE_PAD)).w_full().items_center().gap(8.0);
    for toast in &s.toasts {
        c = c.child(
            row()
                .key(format!("toast-{}", toast.id))
                .px(16.0)
                .py(10.0)
                .radius(12.0)
                .fill(t.raised)
                .border(1.0, t.line)
                .shadow(10.0, 30.0, t.shadow)
                .transition(Transition::offset(0.0, 12.0).combined(Transition::opacity()))
                .role("status")
                .child(text(toast.text.clone()).font(ty::BODY).color(t.text).max_w(520.0).truncate()),
        );
    }
    c.inert()
}

fn main(s: &App, cx: &mut Cx<App>, t: &Theme) -> El {
    let size = cx.layout_size("content").unwrap_or([1280.0 - SIDEBAR_W, 700.0]);
    let (w, h) = (size[0], size[1]);
    let page_w = if s.show_queue && !s.now_playing { w - QUEUE_W } else { w };
    let scroll_key = format!("page-{}", s.route.key());
    let body = col()
        .key(scroll_key)
        .w(page_w)
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w(page_w).pt(TOPBAR_H).child(page(s, t, page_w)));
    let mut content = row().key("content").grow(1.0).min_w(0.0).h_full().fill(t.bg).clip_rounded(0.0);
    if s.now_playing {
        content = content.child(player::now_playing(s, t, w, h));
    } else {
        content = content.child(el().w(page_w).h_full().child(body).child(topbar(s, cx, t)));
        if s.show_queue {
            content = content.child(player::queue_panel(s, t));
        }
    }
    let content = content.child(toasts(s, t));
    s.scale.set(cx.env().scale);
    col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar(s, cx, t)).child(content))
        .child(player::player_bar(s, t, w + SIDEBAR_W))
}

/// Keys no field took: space plays, arrows seek, ⌘F searches, Escape closes Now Playing.
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.screen != Screen::Main {
        return false;
    }
    let cmd = ev.mods.cmd;
    match &ev.key {
        Key::Text(t) if t == " " && tx.focused().is_none() => s.toggle_play(),
        Key::Command('f') => tx.focus("search", true),
        Key::Command('l') => s.now_playing = !s.now_playing,
        Key::Command('[') => s.go_back(),
        Key::Command(']') => s.go_forward(),
        Key::Command('r') => s.refresh(),
        Key::Command(',') => s.navigate(Route::Settings),
        Key::Right if cmd => s.next(),
        Key::Left if cmd => s.previous(),
        Key::Up if cmd => {
            let v = s.player.volume + 0.06;
            s.set_volume(v, true)
        }
        Key::Down if cmd => {
            let v = s.player.volume - 0.06;
            s.set_volume(v, true)
        }
        Key::Right if tx.focused().is_none() => {
            let p = s.player.position + 10.0;
            s.seek_to(p)
        }
        Key::Left if tx.focused().is_none() => {
            let p = s.player.position - 10.0;
            s.seek_to(p)
        }
        Key::Escape if s.now_playing => s.now_playing = false,
        Key::Escape if s.renaming.is_some() => s.renaming = None,
        _ => return false,
    }
    true
}
