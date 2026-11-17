//! History: what was played on this computer, newest first, by day.

use rune::{Cursor, El, PopupItem, PopupMenu, Tx, col, el, row, text};

use super::pages::page_header;
use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets::{self, ListRef, RowCtx, track_row};
use crate::app::App;
use crate::history::{clock_of, day_of, local_offset};
use crate::i18n::{tr, trf};

pub fn view(s: &App, t: &Theme, w: f32) -> El {
    let inner = w - PAGE_PAD * 2.0;
    let page = col().w_full().pb(48.0);
    let Some(entries) = &s.history.entries else {
        return page.child(page_header(tr("History"), None, None, t)).child(widgets::loading(t, tr("Loading…")));
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let week: u32 = entries.iter().rev().take_while(|e| e.at + 7 * 86_400 >= now).map(|e| e.song.duration).sum();
    let detail = if entries.is_empty() {
        None
    } else {
        Some(trf("{n} plays · {time} in the last 7 days", &[("n", &entries.len()), ("time", &hours(week))]))
    };
    let actions = row()
        .gap(10.0)
        .center_y()
        .child(if entries.is_empty() {
            el()
        } else {
            widgets::pill("history-play", tr("Play"), Some(&super::icons::PLAY), true, t).on_press(|s: &mut App| {
                let songs = s.history_songs();
                s.play_songs(songs, 0, tr("History"), false);
            })
        })
        .child(
            el().key("history-more")
                .size(36.0, 36.0)
                .radius(18.0)
                .center()
                .fill(t.field)
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .label(tr("More"))
                .help(tr("More"))
                .child(rune::icon(&super::icons::MORE, 16.0).color(t.text))
                .on_press_tx(|s: &mut App, tx: &mut Tx| {
                    let on = s.settings.history;
                    let menu = PopupMenu::new()
                        .item(PopupItem::new("toggle", if on { tr("Pause History") } else { tr("Resume History") }))
                        .separator()
                        .item(PopupItem::new("clear", tr("Clear History…")).enabled(s.history.entries.as_ref().is_some_and(|l| !l.is_empty())));
                    tx.popup_menu(menu, "history-more", |s: &mut App, picked, tx| match picked {
                        Some("toggle") => s.set_history_enabled(!s.settings.history),
                        Some("clear") => {
                            let confirm = PopupMenu::new().item(PopupItem::new("yes", tr("Clear the Whole History"))).item(PopupItem::new("no", tr("Cancel")));
                            tx.popup_menu(confirm, "history-more", |s: &mut App, picked, _| {
                                if picked == Some("yes") {
                                    s.clear_history();
                                }
                            });
                        }
                        _ => {}
                    });
                }),
        );
    let mut page = page.child(page_header(tr("History"), detail, Some(actions), t));
    if !s.settings.history {
        page = page.child(
            row()
                .mx(PAGE_PAD)
                .mb(16.0)
                .px(14.0)
                .py(10.0)
                .gap(12.0)
                .center_y()
                .radius(10.0)
                .fill(t.field)
                .child(text(tr("History is paused: songs you play now aren't added.")).font(ty::SMALL).color(t.text2).grow(1.0))
                .child(widgets::link("history-resume", tr("Resume"), t).on_press(|s: &mut App| s.set_history_enabled(true))),
        );
    }
    if entries.is_empty() {
        return page.child(widgets::empty(t, tr("Nothing played yet"), tr("Songs you listen to past the halfway mark show up here, on this computer only.")));
    }
    let offset = local_offset();
    let mut list = col().px(PAGE_PAD);
    let mut day = None;
    let row_w = inner - 52.0;
    for (i, e) in entries.iter().rev().take(s.history_shown).enumerate() {
        let (d, label) = day_of(e.at, now, offset);
        if day != Some(d) {
            day = Some(d);
            // Headings start with a capital, also where day names don't ("lundi").
            let mut chars = label.chars();
            let label: String = chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default();
            list = list.child(text(label).font(ty::HEADING).color(t.text).mt(if i == 0 { 0.0 } else { 22.0 }).mb(6.0));
        }
        let (at, id) = (e.at, e.song.id.clone());
        list = list.child(
            row()
                .key(format!("h-{}-{}", e.at, e.song.id))
                .w(inner)
                .gap(12.0)
                .center_y()
                .on_secondary_press(move |_: &mut App, p: rune::PointerPress, tx: &mut Tx| {
                    let (id, at) = (id.clone(), at);
                    tx.popup_menu(PopupMenu::new().item(PopupItem::new("forget", tr("Remove from History"))), p, move |s: &mut App, picked, _| {
                        if picked == Some("forget") {
                            s.history.remove(at, &id);
                        }
                    });
                })
                .child(text(clock_of(e.at, offset)).font(ty::NUM).color(t.text3).w(40.0))
                .child(track_row(s, &e.song, RowCtx { list: ListRef::History, index: i, number: None, show_cover: true, show_album: true, queue_id: None }, t, row_w)),
        );
    }
    page = page.child(list);
    if entries.len() > s.history_shown {
        page = page.child(row().w_full().pt(20.0).center().child(widgets::pill("history-older", tr("Show Older Plays"), None, false, t).on_press(|s: &mut App| s.history_shown += 300)));
    }
    page
}

fn hours(secs: u32) -> String {
    let m = secs / 60;
    if m >= 60 { trf("{h} hr {min} min", &[("h", &(m / 60)), ("min", &(m % 60))]) } else { trf("{min} min", &[("min", &m)]) }
}
