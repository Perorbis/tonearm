//! The window: sidebar, page, queue and player, or the sign-in card.

pub mod addons;
pub mod cast;
pub mod detail;
pub mod dialogs;
pub mod downloads;
pub mod equalizer;
pub mod history;
pub mod icons;
pub mod licenses;
pub mod palette;
pub mod pages;
pub mod player;
pub mod settings;
pub mod stats;
pub mod theme;
pub mod widgets;

use rune::{Color, Cursor, Cx, El, Key, KeyEvent, PointerPress, ScrollSpec, Transition, Tx, col, el, icon, row, text, text_input};

use crate::app::{App, Load, Route, Screen};
use crate::app::drag::{SidebarItem, Target};
use crate::config::ThemePref;
use crate::i18n::{tr, trf};
use theme::{COMPACT_W, MIN_PAGE_W, PAGE_PAD, PLAYER_H, QUEUE_W, RAIL_W, SIDEBAR_W, TOPBAR_H, Theme, ty};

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
    col().key("connecting").w_full().h_full().fill(t.bg).center().gap(18.0).window_drag().child(wordmark(t, 40.0)).child(widgets::loading(t, tr("Connecting to your server…")))
}

fn field(key: &str, label: &str, edit: &rune::TextEdit, placeholder: &str, t: &Theme, access: fn(&mut App) -> &mut rune::TextEdit) -> El {
    col()
        .w_full()
        .gap(6.0)
        .child(text(label.to_string()).font(ty::SMALL_STRONG).color(t.text2))
        .child(
            row().w_full().h(38.0).px(12.0).center_y().radius(9.0).fill(t.field).border(1.0, t.line).focus_within_ring(2.0, 0.0, t.accent).child(
                text_input(edit, ty::BODY).selection_color(t.selection)
                    .key(key)
                    .single_line()
                    .on_edit(access)
                    .on_submit(|s: &mut App, _| s.sign_in())
                    .placeholder(placeholder, t.text3)
                    .color(t.text)
                    .grow(1.0)
                    .min_w(0.0),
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
        .child(text(tr("Sign in to your Navidrome server to play your library in its original quality.")).font(ty::BODY.lh(19.0)).color(t.text2).wrap().w_full())
        .child(field("server", tr("Server"), &f.server, "music.example.com", t, |s| &mut s.login.server))
        .child(field("user", tr("Username"), &f.user, tr("you"), t, |s| &mut s.login.user))
        .child(field("password", tr("Password"), &f.password, "••••••••", t, |s| &mut s.login.password));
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
        .label(tr("Sign in"))
        .focusable(true)
        .on_press(|s: &mut App| s.sign_in())
        .child(text(if f.busy { tr("Connecting…") } else { tr("Sign in") }).font(ty::BODY_STRONG).color(t.on_accent));
    card = card.child(button.mt(4.0));
    if f.adding {
        card = card.child(
            row().key("cancel-add").w_full().h(36.0).center().radius(10.0).fill(t.field).hover(t.hover).cursor(Cursor::Pointer).role("button").label(tr("Cancel"))
                .on_press(|s: &mut App| s.cancel_add_account())
                .child(text(tr("Cancel")).font(ty::BODY_STRONG).color(t.text)),
        );
    }
    card = card.child(text(tr("Your password isn't stored: only a salted token, in the system keychain.")).font(ty::SMALL).color(t.text3).wrap().w_full());
    col().w_full().h_full().center().window_drag().radial_gradient([0.5, 0.0], [900.0, 700.0], [(0.0, t.wash(None, 0.6)), (1.0, t.bg)]).fill(t.bg).child(card)
}

fn nav_item(s: &App, key: &str, label: &str, ic: &'static rune::Icon, route: Route, t: &Theme, compact: bool) -> El {
    let active = s.route == route && !s.now_playing;
    let r = route.clone();
    let item = row().key(key);
    let item = if compact { item.size(40.0, 38.0).center().help(label) } else { item.h(34.0).px(10.0).gap(11.0).center_y() };
    let item = item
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
        .child(icon(ic, 17.0).color(if active { t.accent } else { t.text2 }));
    if compact { item } else { item.child(text(label.to_string()).font(ty::NAV).color(if active { t.text } else { t.text2 })) }
}

fn search_field(s: &App, t: &Theme) -> El {
    row()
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
            text_input(&s.search, ty::BODY).selection_color(t.selection)
                .key("search")
                .single_line()
                .on_edit(|s: &mut App| &mut s.search)
                .on_input_change(|s: &mut App, _| s.search_changed())
                .placeholder(tr("Search"), t.text3)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        )
}

/// The playlists as a menu, for the rail, which has no room to list them.
fn playlists_button(s: &App, t: &Theme) -> El {
    let active = matches!(s.route, Route::Playlist(_)) && !s.now_playing;
    row()
        .key("rail-playlists")
        .size(40.0, 38.0)
        .center()
        .radius(8.0)
        .fill(if active { t.selected } else { Color::TRANSPARENT })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(tr("Playlists"))
        .help(tr("Playlists"))
        .on_press_tx(|s: &mut App, tx: &mut Tx| {
            let mut menu = rune::PopupMenu::new();
            if let Load::Ready(pls) = &s.playlists {
                let (tree, loose) = crate::app::sidebar::arrange(s.folders(), pls);
                fn folder_menu(n: &crate::app::sidebar::Node) -> rune::PopupMenu {
                    let mut sub = rune::PopupMenu::new();
                    for f in &n.folders {
                        sub = sub.submenu_enabled(f.folder.name.clone(), folder_menu(f), f.count() > 0);
                    }
                    for p in &n.playlists {
                        sub = sub.item(rune::PopupItem::new(format!("pl:{}", p.id), p.name.clone()));
                    }
                    sub
                }
                for n in &tree {
                    menu = menu.submenu_enabled(n.folder.name.clone(), folder_menu(n), n.count() > 0);
                }
                for p in loose {
                    menu = menu.item(rune::PopupItem::new(format!("pl:{}", p.id), p.name.clone()));
                }
                if !pls.is_empty() {
                    menu = menu.separator();
                }
            }
            menu = menu.item(rune::PopupItem::new("pl-new", tr("New Playlist…")));
            tx.popup_menu(menu, "rail-playlists", |s: &mut App, picked, _| match picked {
                Some("pl-new") => s.new_playlist(vec![]),
                Some(id) => {
                    if let Some(id) = id.strip_prefix("pl:") {
                        s.navigate(Route::Playlist(id.to_string()))
                    }
                }
                None => {}
            });
        })
        .child(icon(&icons::PLAYLIST, 17.0).color(if active { t.accent } else { t.text2 }))
}

/// A sidebar page's icon, by its key.
pub fn page_icon(key: &str) -> &'static rune::Icon {
    match key {
        "albums" => &icons::ALBUM,
        "artists" => &icons::ARTIST,
        "songs" => &icons::SONGS,
        "genres" => &icons::GENRES,
        "favorites" => &icons::HEART,
        "history" => &icons::HISTORY,
        "downloads" => &icons::DOWNLOAD,
        "stats" => &icons::CHART,
        "playlists" => &icons::PLAYLIST,
        _ => &icons::HOME,
    }
}

/// Right-click on a sidebar page, section or add-on: hide it, or arrange the sidebar.
fn sidebar_menu(key: impl Into<String>, anchor: PointerPress, tx: &mut Tx) {
    let key: String = key.into();
    let menu = rune::PopupMenu::new().item(rune::PopupItem::new("hide", tr("Hide from Sidebar"))).item(rune::PopupItem::new("customize", tr("Customize Sidebar…")));
    tx.popup_menu(menu, anchor, move |s: &mut App, picked, _| match picked {
        Some("hide") => {
            s.set_sidebar_shown(&key, false);
            s.toast(tr("Hidden. Settings → Sidebar brings it back."));
        }
        Some("customize") => {
            s.settings_tab = crate::app::SettingsTab::General;
            s.navigate(Route::Settings);
        }
        _ => {}
    });
}

fn playlist_row(s: &App, p: &crate::subsonic::Playlist, indent: f32, t: &Theme) -> El {
    let active = s.route == Route::Playlist(p.id.clone()) && !s.now_playing;
    let dropping = s.drag.as_ref().and_then(|d| d.target.as_ref()) == Some(&crate::app::drag::Target::Playlist(p.id.clone()));
    let id = p.id.clone();
    let (mid, mname) = (p.id.clone(), p.name.clone());
    let (did, dname) = (p.id.clone(), p.name.clone());
    row()
        .key(format!("pl-{}", p.id))
        .h(32.0)
        .pl(10.0 + indent)
        .pr(10.0)
        .gap(10.0)
        .center_y()
        .radius(8.0)
        .fill(if dropping { t.accent_soft } else if active { t.selected } else { Color::TRANSPARENT })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .on_press(move |s: &mut App| s.navigate(Route::Playlist(id.clone())))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| s.on_drag_sidebar(d, tx, SidebarItem::Playlist(did.clone()), dname.clone()))
        .on_secondary_press(move |s: &mut App, pp: PointerPress, tx: &mut Tx| detail::sidebar_playlist_menu(s, &mid, &mname, pp, tx))
        .child(icon(if p.is_smart(&s.settings.user) { &icons::SMART } else { &icons::PLAYLIST }, 15.0).color(if active { t.accent } else { t.text3 }))
        .child(text(p.name.clone()).font(ty::NAV).color(if active { t.text } else { t.text2 }).truncate().grow(1.0).min_w(0.0))
}

fn folder_row(s: &App, f: &crate::config::PlaylistFolder, count: usize, depth: usize, t: &Theme) -> El {
    let (id, mid) = (f.id.clone(), f.id.clone());
    let (did, dname) = (f.id.clone(), f.name.clone());
    let dropping = s.drag.as_ref().and_then(|d| d.target.as_ref()) == Some(&Target::Folder(f.id.clone()));
    let editing = s.folder_edit.as_ref().filter(|(fid, _)| *fid == f.id);
    let name: El = match editing {
        Some((_, edit)) => text_input(edit, ty::NAV).selection_color(t.selection)
            .key("rename-folder")
            .single_line()
            .on_edit(|s: &mut App| match s.folder_edit.as_mut() {
                Some((_, e)) => e,
                None => &mut s.search,
            })
            .on_submit(|s: &mut App, _| s.commit_folder_rename())
            .color(t.text)
            .grow(1.0)
            .min_w(0.0)
            .px(6.0)
            .radius(6.0)
            .fill(t.field)
            .focus_within_ring(2.0, 0.0, t.accent),
        None => text(f.name.clone()).font(ty::NAV).color(t.text2).truncate().grow(1.0).min_w(0.0),
    };
    let mut r = row()
        .key(format!("folder-{}", f.id))
        .h(32.0)
        .pl(10.0 + FOLDER_INDENT * depth as f32)
        .pr(10.0)
        .gap(8.0)
        .center_y()
        .radius(8.0)
        .fill(if dropping { t.accent_soft } else { Color::TRANSPARENT })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(f.name.clone())
        .on_press(move |s: &mut App| s.toggle_folder(&id))
        .on_drag(move |s: &mut App, d: &mut rune::Drag, tx: &mut Tx| s.on_drag_sidebar(d, tx, SidebarItem::Folder(did.clone()), dname.clone()))
        .on_secondary_press(move |s: &mut App, pp: PointerPress, tx: &mut Tx| detail::folder_menu(s, &mid, pp, tx))
        .child(icon(if f.collapsed { &icons::CHEVRON_RIGHT } else { &icons::CHEVRON_DOWN }, 11.0).color(t.text3))
        .child(icon(&icons::FOLDER, 15.0).color(t.text3))
        .child(name);
    if f.collapsed && count > 0 {
        r = r.child(text(count.to_string()).font(ty::NUM).color(t.text3));
    }
    r
}

/// How far each level of folders steps in.
const FOLDER_INDENT: f32 = 22.0;

/// A folder's row, then (when open) its folders and playlists, a step further in.
fn folder_rows(s: &App, n: &crate::app::sidebar::Node, depth: usize, t: &Theme, mut lists: El) -> El {
    lists = lists.child(folder_row(s, n.folder, n.count(), depth, t));
    if n.folder.collapsed {
        return lists;
    }
    if n.folders.is_empty() && n.playlists.is_empty() {
        let pad = 48.0 + FOLDER_INDENT * depth as f32;
        lists = lists.child(text(tr("Empty: drag playlists or folders here")).font(ty::SMALL).color(t.text3).pl(pad).pr(10.0).py(6.0).wrap());
    }
    for f in &n.folders {
        lists = folder_rows(s, f, depth + 1, t, lists);
    }
    for p in &n.playlists {
        lists = lists.child(playlist_row(s, p, FOLDER_INDENT * (depth + 1) as f32, t));
    }
    lists
}

pub fn addon_icon(name: &str) -> &'static rune::Icon {
    match name {
        "download" => &icons::DOWNLOAD,
        "playlist" => &icons::PLAYLIST,
        "radio" => &icons::RADIO,
        "search" => &icons::SEARCH,
        "queue" => &icons::QUEUE,
        "songs" => &icons::SONGS,
        "album" => &icons::ALBUM,
        "artist" => &icons::ARTIST,
        _ => &icons::SERVER,
    }
}

fn sidebar(s: &App, cx: &mut Cx<App>, t: &Theme, compact: bool, width: f32) -> El {
    let insets = cx.chrome_insets();
    let top = TOPBAR_H.max(insets.height);
    let mut nav = col().gap(2.0);
    if compact {
        nav = nav.items_center();
    }
    for key in s.sidebar_pages() {
        nav = nav.child(
            nav_item(s, &format!("nav-{key}"), crate::app::sidebar::label(key), page_icon(key), crate::app::sidebar::route(key), t, compact)
                .on_secondary_press(move |_: &mut App, pp: PointerPress, tx: &mut Tx| sidebar_menu(key, pp, tx)),
        );
    }
    let side_addons = s.sidebar_addons();
    if !side_addons.is_empty() {
        if !compact {
            nav = nav.child(
                row()
                    .key("addons-header")
                    .mt(18.0)
                    .mb(4.0)
                    .px(10.0)
                    .on_secondary_press(|_: &mut App, pp: PointerPress, tx: &mut Tx| sidebar_menu(crate::app::sidebar::ADDONS, pp, tx))
                    .child(text(tr("ADD-ONS")).font(ty::CAPTION).color(t.text3)),
            );
        } else {
            nav = nav.child(el().h(10.0));
        }
        for addon in &side_addons {
            let id = addon.id().to_string();
            let hide = crate::app::sidebar::addon_key(&id);
            nav = nav.child(
                nav_item(s, &format!("nav-addon-{id}"), &addon.manifest.name, addon_icon(&addon.manifest.icon), Route::Addon(id), t, compact)
                    .on_secondary_press(move |_: &mut App, pp: PointerPress, tx: &mut Tx| sidebar_menu(hide.clone(), pp, tx)),
            );
        }
    }
    let show_playlists = s.sidebar_shows(crate::app::sidebar::PLAYLISTS);
    let foot = row().w_full().py(12.0).gap(8.0).center_y().border_sides([1.0, 0.0, 0.0, 0.0], t.line);
    let settings = nav_item(s, "nav-settings", tr("Settings"), &icons::SETTINGS, Route::Settings, t, compact);
    let side = col().key("sidebar").w(width).h_full().fill(t.sidebar).border_sides([0.0, 1.0, 0.0, 0.0], t.line);

    if compact {
        // Icons only: search moves to the top bar, the playlists into a menu.
        return side
            .child(el().w_full().h(top).window_drag())
            .child(col().w_full().grow(1.0).min_h(0.0).items_center().scroll(ScrollSpec { stick_bottom: false }).child(nav.child(el().h(14.0)).child(if show_playlists { playlists_button(s, t) } else { el() }).pb(16.0)))
            .child(foot.justify_center().child(settings));
    }

    let mut lists = col().key("sidebar-playlists").gap(1.0);
    if show_playlists {
        let to_top = s.drag.as_ref().and_then(|d| d.target.as_ref()) == Some(&Target::TopLevel);
        nav = nav.child(
            row()
                .key("playlists-header")
                .mt(22.0)
                .mb(4.0)
                .px(10.0)
                .radius(8.0)
                .fill(if to_top { t.accent_soft } else { Color::TRANSPARENT })
                .justify_between()
                .center_y()
                .on_secondary_press(|_: &mut App, pp: PointerPress, tx: &mut Tx| sidebar_menu(crate::app::sidebar::PLAYLISTS, pp, tx))
                .child(text(tr("PLAYLISTS")).font(ty::CAPTION).color(t.text3))
                .child(widgets::icon_button("new-playlist", &icons::PLUS, 13.0, t.text2, t, tr("New Playlist or Folder")).on_press_tx(|_: &mut App, tx: &mut Tx| {
                    let menu = rune::PopupMenu::new().item(rune::PopupItem::new("playlist", tr("New Playlist"))).item(rune::PopupItem::new("folder", tr("New Folder")));
                    tx.popup_menu(menu, "new-playlist", |s: &mut App, picked, _| match picked {
                        Some("playlist") => s.new_playlist(vec![]),
                        Some("folder") => drop(s.new_folder(None, None)),
                        _ => {}
                    });
                })),
        );
        match &s.playlists {
            Load::Ready(pls) if !pls.is_empty() || !s.folders().is_empty() => {
                let (tree, loose) = crate::app::sidebar::arrange(s.folders(), pls);
                for n in &tree {
                    lists = folder_rows(s, n, 0, t, lists);
                }
                for p in loose {
                    lists = lists.child(playlist_row(s, p, 0.0, t));
                }
                // Room below the last row to drop a playlist or folder out of its folder.
                if s.drag.as_ref().is_some_and(|d| d.item.is_some()) {
                    lists = lists.child(el().w_full().h(40.0));
                }
            }
            Load::Ready(_) => lists = lists.child(text(tr("No playlists yet")).font(ty::SMALL).color(t.text3).px(10.0).py(6.0)),
            _ => {}
        }
    }
    side.child(el().w_full().h(top).window_drag().pl(insets.leading.max(16.0) + 8.0).center_y().child(if insets.leading > 0.0 { el() } else { wordmark(t, 22.0) }))
        .child(el().px(12.0).pb(14.0).child(search_field(s, t)))
        .child(col().grow(1.0).min_h(0.0).px(10.0).scroll(ScrollSpec { stick_bottom: false }).scroll_edge_fade(16.0).child(nav.child(lists).pb(16.0)))
        .child(foot.px(10.0).child(settings.grow(1.0)))
}

mod widgets_icons {
    pub use super::icons::SEARCH;
}

/// `at_edge`: the bar reaches the window's right edge, under the Windows caption buttons.
fn topbar(s: &App, cx: &mut Cx<App>, t: &Theme, compact: bool, at_edge: bool) -> El {
    let insets = cx.chrome_insets();
    let can_back = !s.back.is_empty();
    let can_fwd = !s.forward.is_empty();
    let nav = row()
        .gap(4.0)
        .child(widgets::icon_button("back", &icons::BACK, 16.0, if can_back { t.text } else { t.text3 }, t, tr("Back")).on_press(|s: &mut App| s.go_back()))
        .child(widgets::icon_button("forward", &icons::FORWARD, 16.0, if can_fwd { t.text } else { t.text3 }, t, tr("Forward")).on_press(|s: &mut App| s.go_forward()));
    let mut right = row().gap(8.0).center_y().pr(if at_edge { insets.trailing } else { 0.0 } + 12.0);
    if let Some(scan) = &s.scan {
        right = right.child(text(scan.clone()).font(ty::SMALL).color(t.text3).truncate().max_w(220.0));
    }
    if let Some(version) = s.updates.ready() {
        right = right.child(
            row()
                .key("update-ready")
                .h(28.0)
                .px(11.0)
                .gap(6.0)
                .center_y()
                .radius(8.0)
                .fill(t.accent_soft)
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .role("button")
                .label(tr("Restart to update"))
                .help(trf("Tonearm {version} is ready", &[("version", &version)]))
                .on_press_tx(|s: &mut App, tx: &mut Tx| s.restart_to_update(tx))
                .child(icon(&icons::REFRESH, 13.0).color(t.accent))
                .child(text(tr("Restart to update")).font(ty::SMALL_STRONG).color(t.accent)),
        );
    }
    if compact {
        right = right.child(el().w(220.0).child(search_field(s, t)));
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
        Route::Licenses => licenses::view(s, t, w),
        Route::Downloads => downloads::view(s, t, w),
        Route::Equalizer => equalizer::view(s, t, w),
        Route::Stats => stats::view(s, t, w),
        Route::History => history::view(s, t, w),
        Route::Addon(id) => addons::page(s, id, t, w),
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
    // Everything sizes from the window, so a resize lays out in one pass.
    let [win_w, win_h] = cx.layout_size("root").unwrap_or([1280.0, 800.0]);
    let compact = win_w < COMPACT_W;
    let side_w = if compact { RAIL_W.max(cx.chrome_insets().leading + 4.0) } else { SIDEBAR_W };
    let (w, h) = ((win_w - side_w).max(320.0), (win_h - PLAYER_H).max(240.0));
    let queue = s.show_queue && !s.now_playing;
    // Beside the page while both fit; over it, as a sheet, when the page would get too narrow.
    let queue_floats = queue && w - QUEUE_W < MIN_PAGE_W;
    let page_w = if queue && !queue_floats { w - QUEUE_W } else { w };
    let scroll_key = format!("page-{}", s.route.key());
    let body = col()
        .key(scroll_key)
        .w(page_w)
        .h_full()
        .scroll(ScrollSpec { stick_bottom: false })
        .child(col().w(page_w).pt(TOPBAR_H).child(page(s, t, page_w)));
    let chrome = cx.chrome_insets();
    let mut content = row().key("content").grow(1.0).min_w(0.0).h_full().fill(t.bg).clip_rounded(0.0);
    if s.now_playing {
        content = content.child(player::now_playing(s, t, w, h, chrome));
    } else {
        // Whatever reaches the window's top-right corner keeps clear of the caption buttons.
        let beside = queue && !queue_floats;
        content = content.child(el().w(page_w).h_full().child(body).child(topbar(s, cx, t, compact, !beside)));
        if beside {
            content = content.child(player::queue_panel(s, t, chrome));
        } else if queue_floats {
            content = content.child(el().pin(None, Some(0.0), Some(0.0), Some(0.0)).w(QUEUE_W).shadow(0.0, 40.0, t.shadow).child(player::queue_panel(s, t, chrome)));
        }
    }
    let content = content.child(toasts(s, t));
    s.scale.set(cx.env().scale);
    s.reduced_motion.set(cx.is_reduced_motion());
    col()
        .key("root")
        .w_full()
        .h_full()
        .fill(t.bg)
        .child(row().w_full().grow(1.0).min_h(0.0).child(sidebar(s, cx, t, compact, side_w)).child(content))
        .child(player::player_bar(s, t, win_w))
        .child(cast::panel(s, t))
        .child(palette::view(s, t, win_w))
        .child(dialogs::view(s, t, win_w, win_h))
        .child(drag_ghost(s, t))
}

/// What's being dragged, under the pointer, and what dropping it would do.
fn drag_ghost(s: &App, t: &Theme) -> El {
    let Some(d) = &s.drag else { return el() };
    let verb = d.target.as_ref().map(|tg| tg.verb(s));
    let what = if d.songs.len() == 1 || d.item.is_some() { d.label.clone() } else { trf("{label} · {n} songs", &[("label", &d.label), ("n", &d.songs.len())]) };
    let kind = match &d.item {
        Some(SidebarItem::Folder(_)) => &icons::FOLDER,
        Some(SidebarItem::Playlist(_)) => &icons::PLAYLIST,
        None => &icons::SONGS,
    };
    row()
        .key("drag-ghost")
        .absolute(d.at[0] + 14.0, d.at[1] + 10.0)
        .px(12.0)
        .py(8.0)
        .gap(8.0)
        .center_y()
        .radius(10.0)
        .fill(t.raised)
        .border(1.0, if verb.is_some() { t.accent } else { t.line })
        .shadow(8.0, 24.0, t.shadow)
        .child(icon(kind, 13.0).color(t.text2))
        .child(text(what).font(ty::SMALL_STRONG).color(t.text).truncate().max_w(240.0))
        .child(match verb {
            Some(v) => text(v).font(ty::SMALL).color(t.accent),
            None => el(),
        })
        .inert()
}

/// Keys no field took: the shortcut being recorded, Escape closing what's open, then the
/// shortcuts (Settings → Keyboard shortcuts).
pub fn on_key(s: &mut App, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.screen != Screen::Main {
        return false;
    }
    if s.record_shortcut(ev, tx) {
        return true;
    }
    match &ev.key {
        Key::Escape if s.dialog.is_some() => s.close_dialog(),
        Key::Enter if matches!(s.dialog, Some(crate::app::dialogs::Dialog::Confirm(_))) => s.answer_dialog(0),
        Key::Escape if s.palette.is_some() => s.close_palette(),
        Key::Escape if s.cast_picker.open => s.close_cast_picker(),
        Key::Escape if s.now_playing => s.now_playing = false,
        Key::Escape if s.renaming.is_some() => s.renaming = None,
        Key::Escape if s.folder_edit.is_some() => s.folder_edit = None,
        _ => return s.run_shortcut(ev, tx),
    }
    true
}
