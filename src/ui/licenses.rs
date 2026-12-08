//! Open-source licenses: the notices the components compiled into Tonearm ask to travel with
//! it, grouped by license text. `packaging/licenses.py` generates the list from the build's
//! dependencies; a license text is laid out only when its section is opened.

use crate::i18n::{tr, trf};
use std::sync::OnceLock;

use rune::{Cursor, El, col, icon, row, text};
use serde::Deserialize;

use super::icons;
use super::theme::{PAGE_PAD, Theme, ty};
use crate::app::App;

#[derive(Deserialize)]
struct Component {
    name: String,
    version: String,
    notice: String,
    url: String,
}

#[derive(Deserialize)]
struct Group {
    title: String,
    body: String,
    crates: Vec<Component>,
}

/// Parsed the first time the page opens, then kept: the text is in the binary either way.
fn groups() -> &'static [Group] {
    static GROUPS: OnceLock<Vec<Group>> = OnceLock::new();
    GROUPS.get_or_init(|| serde_json::from_str(include_str!("../licenses.json")).unwrap_or_default())
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = super::settings::column_width(w);
    let all = groups();
    let total: usize = all.iter().map(|g| g.crates.len()).sum();
    let mut c = col()
        .w(inner)
        .gap(10.0)
        .child(
            row()
                .key("licenses-back")
                .gap(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .hover_group()
                .on_press(|s: &mut App| s.go_back())
                .child(icon(&icons::BACK, 13.0).color(t.text3))
                .child(text(tr("Settings")).font(ty::SMALL_STRONG).color(t.text3).group_color(t.text)),
        )
        .child(text(tr("Open-source licenses")).font(ty::DISPLAY).color(t.text).mt(4.0))
        .child(
            text(trf(
                "Tonearm is built on {total} open-source components. These are the ones whose licenses ask for their notice to come with the app; components under licenses that don't (such as Zlib, CC0 or the Unlicense) aren't listed.", &[("total", &total)]
            ))
            .font(ty::BODY.lh(19.0))
            .color(t.text2)
            .wrap()
            .w(inner)
            .mb(14.0),
        );
    for (i, g) in all.iter().enumerate() {
        let open = s.licenses_open.contains(&i);
        let names = g.crates.iter().map(|c| if c.version.is_empty() { c.name.clone() } else { format!("{} {}", c.name, c.version) }).collect::<Vec<_>>().join(", ");
        let head = row()
            .key(format!("license-{i}"))
            .w_full()
            .gap(10.0)
            .center_y()
            .cursor(Cursor::Pointer)
            .role("button")
            .label(if open { tr("Hide license") } else { tr("Show license") })
            .on_press(move |s: &mut App| {
                if !s.licenses_open.remove(&i) {
                    s.licenses_open.insert(i);
                }
            })
            .child(col().grow(1.0).min_w(0.0).gap(3.0).child(text(g.title.clone()).font(ty::HEADING).color(t.text)).child(
                text(if g.crates.len() == 1 { "1 component".to_string() } else { format!("{} components", g.crates.len()) }).font(ty::SMALL).color(t.text3),
            ))
            .child(icon(if open { &icons::CHEVRON_DOWN } else { &icons::FORWARD }, 13.0).color(t.text2));
        let mut card = col().w_full().padding(18.0).gap(10.0).radius(12.0).fill(t.field).child(head).child(text(names).font(ty::SMALL.lh(17.0)).color(t.text2).wrap().w(inner - 36.0));
        if open {
            let notices = g
                .crates
                .iter()
                .map(|c| {
                    let head = if c.version.is_empty() { c.name.clone() } else { format!("{} {}", c.name, c.version) };
                    let url = if c.url.is_empty() { String::new() } else { format!(" — {}", c.url) };
                    format!("{head}{url}\n{}", c.notice)
                })
                .collect::<Vec<_>>()
                .join("\n\n");
            card = card
                .child(text(tr("NOTICES")).font(ty::CAPTION).color(t.text3).mt(8.0))
                .child(text(notices).font(ty::SMALL.lh(17.0)).color(t.text2).wrap().w(inner - 36.0).selectable(true).selection_color(t.selection))
                .child(text(tr("LICENSE")).font(ty::CAPTION).color(t.text3).mt(8.0))
                .child(text(g.body.clone()).font(ty::SMALL.lh(17.0)).color(t.text2).wrap().w(inner - 36.0).selectable(true).selection_color(t.selection));
        }
        c = c.child(card);
    }
    col().w_full().pt(8.0).pb(48.0).px(PAGE_PAD).items_center().child(c)
}
