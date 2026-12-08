//! The headphone EQ page: the curve in use, presets for your headphones from AutoEq, a few
//! built-in ones, and importing a preset file.

use rune::{Color, Cursor, El, FileDialogOptions, Shape, Tx, canvas, col, el, icon, row, text, text_input};

use super::icons;
use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets;
use crate::app::{App, Load};
use crate::i18n::{tr, trf};
use crate::config::{EqSettings, FilterKind};

/// The response from 20 Hz to 20 kHz on a log axis, ±15 dB.
fn curve(eq: &EqSettings, w: f32, h: f32, t: &Theme) -> El {
    let range = 15.0;
    let y = |db: f64| (h / 2.0) - (db.clamp(-range, range) as f32 / range as f32) * (h / 2.0 - 6.0);
    let x = |f: f64| ((f / 20.0).log10() / 3.0) as f32 * w;
    let mut shape = Shape::new();
    for db in [-12.0, -6.0, 6.0, 12.0] {
        shape = shape.stroke(vec![[0.0, y(db)], [w, y(db)]], 1.0, t.line);
    }
    for f in [100.0, 1000.0, 10000.0] {
        shape = shape.stroke(vec![[x(f), 0.0], [x(f), h]], 1.0, t.line);
    }
    shape = shape.stroke(vec![[0.0, y(0.0)], [w, y(0.0)]], 1.0, t.text3.alpha(0.6));
    let points: Vec<[f32; 2]> = (0..=160)
        .map(|i| {
            let f = 20.0 * 1000f64.powf(i as f64 / 160.0);
            let db = if eq.filters.is_empty() && eq.preamp == 0.0 { 0.0 } else { crate::audio::eq::response_db(eq, f, 48_000.0) };
            [x(f), y(db)]
        })
        .collect();
    let color = if eq.active() { t.accent } else { t.text3 };
    shape = shape.stroke(points, 2.2, color);
    let labels = row()
        .w(w)
        .justify_between()
        .child(text("20 Hz").font(ty::NUM).color(t.text3))
        .child(text("100").font(ty::NUM).color(t.text3))
        .child(text("1k").font(ty::NUM).color(t.text3))
        .child(text("10k").font(ty::NUM).color(t.text3))
        .child(text("20k").font(ty::NUM).color(t.text3));
    col().gap(6.0).child(canvas(shape).size(w, h)).child(labels)
}

fn filter_line(f: &crate::config::EqFilter) -> String {
    let kind = match f.kind {
        FilterKind::Peak => tr("Peak"),
        FilterKind::LowShelf => tr("Low shelf"),
        FilterKind::HighShelf => tr("High shelf"),
    };
    let hz = if f.freq >= 1000.0 { format!("{:.1} kHz", f.freq / 1000.0) } else { format!("{:.0} Hz", f.freq) };
    format!("{kind}  {hz}  {:+.1} dB  Q {:.2}", f.gain, f.q)
}

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = super::settings::column_width(w);
    let eq = &s.settings.eq;
    let on = eq.enabled;
    let head = row()
        .w(inner)
        .justify_between()
        .center_y()
        .child(col().gap(4.0).child(text(tr("Headphone EQ")).font(ty::DISPLAY).color(t.text)).child(
            text(tr("Corrects your headphones' frequency response with measurements from AutoEq. Off, every sample stays as it is in the file.")).font(ty::SMALL.lh(17.0)).color(t.text3).wrap().w(inner - 80.0),
        ))
        .child(super::settings::switch("eq-on", on, t).on_press(|s: &mut App| s.toggle_eq()));
    let mut card = col().w(inner).padding(18.0).gap(12.0).radius(12.0).fill(t.field);
    let title = if eq.name.is_empty() { tr("No preset").to_string() } else { eq.name.clone() };
    let detail = if eq.filters.is_empty() { tr("Pick your headphones below, a built-in preset, or import a file.").to_string() } else { {
        let (preamp, n) = (format!("{:+.1}", eq.preamp), eq.filters.len());
        if on { trf("Preamp {preamp} dB · {n} filters", &[("preamp", &preamp), ("n", &n)]) } else { trf("Preamp {preamp} dB · {n} filters · off", &[("preamp", &preamp), ("n", &n)]) }
    } };
    card = card
        .child(col().gap(2.0).child(text(title).font(ty::HEADING).color(t.text)).child(text(detail).font(ty::SMALL).color(t.text3)))
        .child(curve(eq, inner - 36.0, 150.0, t));
    if !eq.filters.is_empty() {
        let lines = eq.filters.iter().map(filter_line).collect::<Vec<_>>().join("\n");
        card = card.child(text(lines).font(ty::NUM.lh(18.0)).color(t.text2).wrap().w(inner - 36.0));
    }
    let actions = row()
        .gap(8.0)
        .child(widgets::pill("eq-import", tr("Import file…"), None, false, t).on_press_tx(|_: &mut App, tx: &mut Tx| {
            let opts = FileDialogOptions { title: tr("Import a parametric EQ").into(), ..Default::default() }.filter(tr("Parametric EQ"), &["txt"]);
            tx.open_file(opts, |s: &mut App, r, _| {
                if let Ok(Some(p)) = r {
                    s.import_eq(&p);
                }
            });
        }))
        .child(if eq.filters.is_empty() {
            el()
        } else {
            widgets::pill("eq-clear", tr("Clear preset"), None, false, t).on_press(|s: &mut App| s.set_eq(EqSettings::default()))
        });
    let mut page = col()
        .w(inner)
        .gap(14.0)
        .child(
            row()
                .key("eq-back")
                .gap(6.0)
                .center_y()
                .cursor(Cursor::Pointer)
                .hover_group()
                .on_press(|s: &mut App| s.go_back())
                .child(icon(&icons::BACK, 13.0).color(t.text3))
                .child(text(tr("Settings")).font(ty::SMALL_STRONG).color(t.text3).group_color(t.text)),
        )
        .child(head)
        .child(card)
        .child(actions);

    // AutoEq: find the headphones.
    page = page.child(text(tr("YOUR HEADPHONES")).font(ty::CAPTION).color(t.text3).mt(14.0));
    if let Some(b) = &s.eq_browser {
        let field = row().w(inner).h(38.0).px(12.0).gap(8.0).center_y().radius(9.0).fill(t.field).focus_within_ring(2.0, 0.0, t.accent).child(icon(&icons::SEARCH, 14.0).color(t.text3)).child(
            text_input(&b.query, ty::BODY).selection_color(t.selection)
                .key("eq-search")
                .single_line()
                .on_edit(|s: &mut App| &mut s.eq_browser.as_mut().expect("eq page").query)
                .placeholder(tr("Search 5,000+ headphones and earphones measured by AutoEq"), t.text3)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        );
        page = page.child(field);
        match &b.index {
            Load::Ready(_) => {
                let found = s.eq_matches();
                if b.query.text.trim().is_empty() {
                    page = page.child(text(tr("Type a model, such as “HD 600” or “AirPods Pro”.")).font(ty::SMALL).color(t.text3));
                } else if found.is_empty() {
                    page = page.child(text(tr("No measurements match. Try fewer words.")).font(ty::SMALL).color(t.text3));
                }
                let mut list = col().w(inner).gap(1.0);
                for (i, p) in found.into_iter().enumerate() {
                    let current = eq.name == p.name;
                    let (name, source) = (p.name.clone(), p.source.clone());
                    list = list.child(
                        row()
                            .key(format!("eq-{i}"))
                            .w_full()
                            .h(44.0)
                            .px(12.0)
                            .gap(10.0)
                            .center_y()
                            .radius(8.0)
                            .fill(if current { t.selected } else { Color::TRANSPARENT })
                            .hover(t.hover)
                            .cursor(Cursor::Pointer)
                            .on_press(move |s: &mut App| s.pick_profile(p.clone()))
                            .child(col().grow(1.0).min_w(0.0).child(text(name).font(ty::BODY_STRONG).color(t.text).truncate()).child(text(trf("Measured by {source}", &[("source", &source)])).font(ty::SMALL).color(t.text3).truncate())),
                    );
                }
                page = page.child(list);
            }
            Load::Failed(e) => page = page.child(text(trf("Couldn't reach AutoEq: {error}", &[("error", &e)])).font(ty::SMALL).color(t.danger).wrap().w(inner)),
            _ => page = page.child(text(tr("Loading AutoEq's list…")).font(ty::SMALL).color(t.text3)),
        }
    }

    page = page.child(text(tr("BUILT-IN")).font(ty::CAPTION).color(t.text3).mt(14.0));
    let mut chips = row().w(inner).gap(8.0).flex_wrap();
    for (i, p) in crate::audio::eq::built_in().into_iter().enumerate() {
        let current = eq.name == p.name;
        chips = chips.child(widgets::pill(&format!("eq-builtin-{i}"), &p.name.clone(), None, current, t).on_press(move |s: &mut App| s.set_eq(p.clone())));
    }
    page = page.child(chips);
    col().w_full().pt(8.0).pb(48.0).px(PAGE_PAD).items_center().child(page)
}
