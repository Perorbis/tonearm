//! The speaker picker: this computer, and the AirPlay, Chromecast and UPnP speakers on the
//! network, found while it's open.

use crate::i18n::{tr, trf};
use rune::{Color, Cursor, El, col, el, icon, row, text, text_input};

use super::icons;
use super::theme::{PLAYER_H, Theme, ty};
use crate::app::App;
use crate::cast::{Device, Kind};

/// The player bar's button: lit while casting.
pub fn button(s: &App, t: &Theme) -> El {
    let on = s.cast.is_some();
    let label = match s.cast_name() {
        Some(n) => trf("Playing on {name}", &[("name", &n)]),
        None => tr("Play on a speaker").to_string(),
    };
    super::widgets::icon_button("cast", if s.cast.as_ref().is_some_and(|c| c.device.kind == Kind::AirPlay) { &icons::AIRPLAY } else { &icons::CAST }, 15.0, if on { t.accent } else { t.text2 }, t, &label)
        .on_press_tx(|s: &mut App, tx: &mut rune::Tx| s.open_cast_menu(tx))
}

fn kind_icon(k: Kind) -> &'static rune::Icon {
    match k {
        Kind::AirPlay => &icons::AIRPLAY,
        Kind::Chromecast => &icons::CAST,
        Kind::Upnp => &icons::SPEAKER,
    }
}

fn device_row(key: String, ic: &'static rune::Icon, name: &str, sub: &str, current: bool, enabled: bool, t: &Theme) -> El {
    let ink = if !enabled { t.text3 } else if current { t.accent } else { t.text };
    row()
        .key(key)
        .w_full()
        .h(46.0)
        .px(10.0)
        .gap(12.0)
        .center_y()
        .radius(8.0)
        .fill(if current { t.selected } else { Color::TRANSPARENT })
        .hover(t.hover)
        .cursor(Cursor::Pointer)
        .role("button")
        .label(name)
        .child(icon(ic, 17.0).color(ink))
        .child(
            col()
                .grow(1.0)
                .min_w(0.0)
                .gap(1.0)
                .child(text(name.to_string()).font(ty::BODY_STRONG).color(ink).truncate())
                .child(if sub.is_empty() { el() } else { text(sub.to_string()).font(ty::SMALL).color(t.text3).truncate() }),
        )
        .child(if current { icon(&icons::CHECK, 14.0).color(t.accent) } else { el() })
}

fn sub_line(d: &Device, s: &App) -> String {
    let current = s.cast.as_ref().is_some_and(|c| c.device.id == d.id);
    if !d.playable() {
        return tr("Needs a password or pairing (not supported)").to_string();
    }
    if current && s.cast.as_ref().is_some_and(|c| !c.connected) {
        return tr("Connecting…").to_string();
    }
    d.model.clone()
}

/// Asking for the code an AirPlay 2 speaker shows (or its password).
fn pairing(p: &crate::app::cast::Pairing, code: &rune::TextEdit, t: &Theme) -> El {
    let name = p.device.name.as_str();
    let prompt = if p.password { trf("Enter the AirPlay password of {name}.", &[("name", &name)]) } else { trf("Enter the code {name} shows.", &[("name", &name)]) };
    let field = row()
        .key("pair-code-box")
        .w_full()
        .h(38.0)
        .px(12.0)
        .center_y()
        .radius(9.0)
        .fill(t.field)
        .border(1.0, t.line)
        .focus_within_ring(2.0, 0.0, t.accent)
        .child(
            text_input(code, ty::BODY).selection_color(t.selection)
                .key("pair-code")
                .single_line()
                .on_edit(|s: &mut App| &mut s.cast_picker.pairing_code)
                .on_submit(|s: &mut App, tx: &mut rune::Tx| s.submit_pairing_code(tx))
                .placeholder(if p.password { tr("Password") } else { tr("Code") }, t.text3)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        );
    let mut actions = row().w_full().gap(14.0).center_y().child(super::widgets::link("pair-cancel", tr("Cancel"), t).on_press(|s: &mut App| s.close_cast_picker()));
    if !p.password {
        actions = actions.child(super::widgets::link("pair-new-code", tr("New code"), t).on_press(|s: &mut App| s.new_pairing_code()));
    }
    let pair = super::widgets::pill("pair-submit", if p.busy { tr("Pairing…") } else { tr("Pair") }, None, true, t);
    actions = actions.child(el().grow(1.0)).child(if p.busy { pair } else { pair.on_press_tx(|s: &mut App, tx: &mut rune::Tx| s.submit_pairing_code(tx)) });
    col()
        .w_full()
        .px(16.0)
        .pt(6.0)
        .pb(16.0)
        .gap(12.0)
        .child(row().gap(10.0).center_y().child(icon(&icons::AIRPLAY, 17.0).color(t.accent)).child(text(trf("Pair with {name}", &[("name", &name)])).font(ty::BODY_STRONG).color(t.text).truncate()))
        .child(text(prompt).font(ty::SMALL.lh(16.0)).color(t.text2).wrap().w(288.0))
        .child(field)
        .child(match &p.error {
            Some(e) => text(e.clone()).font(ty::SMALL.lh(16.0)).color(t.danger).wrap().w(288.0),
            None => el(),
        })
        .child(actions)
}

pub fn panel(s: &App, t: &Theme) -> El {
    if !s.cast_picker.open {
        return el();
    }
    if let Some(p) = &s.cast_picker.pairing {
        let card = col()
            .key("cast-panel")
            .w(320.0)
            .radius(14.0)
            .fill(t.raised)
            .border(1.0, t.line)
            .shadow(20.0, 60.0, t.shadow)
            .clip_rounded(14.0)
            .child(text(tr("Play on")).font(ty::HEADING).color(t.text).px(16.0).pt(14.0).pb(4.0))
            .child(pairing(p, &s.cast_picker.pairing_code, t))
            .on_press(|_: &mut App| {});
        return el().key("cast-scrim").pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0)).on_press(|s: &mut App| s.close_cast_picker()).child(el().pin(None, None, Some(16.0), Some(PLAYER_H + 8.0)).child(card));
    }
    let searching = s.clock < s.cast_picker.searching_until;
    let mut list = col().w_full().padding(6.0).gap(1.0);
    list = list.child(device_row("cast-local".into(), &icons::VOLUME, tr("This computer"), &s.player.status.device, s.cast.is_none(), true, t).on_press(|s: &mut App| {
        s.close_cast_picker();
        s.stop_cast(true);
    }));
    for kind in [Kind::AirPlay, Kind::Chromecast, Kind::Upnp] {
        let devs: Vec<&Device> = s.cast_picker.devices.iter().filter(|d| d.kind == kind).collect();
        if devs.is_empty() {
            continue;
        }
        list = list.child(text(kind.label().to_uppercase()).font(ty::CAPTION).color(t.text3).px(10.0).pt(10.0).pb(4.0));
        for d in devs {
            let current = s.cast.as_ref().is_some_and(|c| c.device.id == d.id);
            let dev = d.clone();
            list = list.child(device_row(format!("cast-{}", d.id), kind_icon(kind), &d.name, &sub_line(d, s), current, d.playable(), t).on_press(move |s: &mut App| s.cast_to(dev.clone())));
        }
    }
    let status = if searching {
        tr("Looking for speakers…")
    } else if s.cast_picker.devices.is_empty() {
        tr("No speakers found on this network.")
    } else {
        ""
    };
    let foot = col()
        .w_full()
        .px(16.0)
        .pt(8.0)
        .pb(14.0)
        .gap(8.0)
        .border_sides([1.0, 0.0, 0.0, 0.0], t.line)
        .child(row().w_full().justify_between().center_y().child(text(status).font(ty::SMALL).color(t.text3)).child(if searching { el() } else { super::widgets::link("cast-search", tr("Search again"), t).on_press(|s: &mut App| s.search_speakers()) }))
        .child(text(tr("Chromecast and UPnP speakers fetch songs from your server themselves, so it has to be reachable from them. AirPlay speakers get the sound from Tonearm.")).font(ty::SMALL.lh(16.0)).color(t.text3).wrap().w(288.0));
    let card = col()
        .key("cast-panel")
        .w(320.0)
        .radius(14.0)
        .fill(t.raised)
        .border(1.0, t.line)
        .shadow(20.0, 60.0, t.shadow)
        .clip_rounded(14.0)
        .child(text(tr("Play on")).font(ty::HEADING).color(t.text).px(16.0).pt(14.0).pb(4.0))
        .child(col().w_full().max_h(380.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(list))
        .child(foot)
        .on_press(|_: &mut App| {});
    // A press anywhere else closes it.
    el().key("cast-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .on_press(|s: &mut App| s.close_cast_picker())
        .child(el().pin(None, None, Some(16.0), Some(PLAYER_H + 8.0)).child(card))
}

/// Over Now Playing's cover and in the player: where the sound goes.
pub fn banner(s: &App, t: &Theme) -> El {
    let Some(name) = s.cast_name() else { return el() };
    row()
        .key("cast-banner")
        .gap(6.0)
        .center_y()
        .px(10.0)
        .h(24.0)
        .radius(12.0)
        .fill(t.accent_soft)
        .child(icon(if s.cast.as_ref().is_some_and(|c| c.device.kind == Kind::AirPlay) { &icons::AIRPLAY } else { &icons::CAST }, 12.0).color(t.accent))
        .child(text(trf("Playing on {name}", &[("name", &name)])).font(ty::SMALL_STRONG).color(t.accent))
}
