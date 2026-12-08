//! Quick navigation's window: a field, and what matches under it.

use crate::i18n::tr;
use rune::{Color, Cursor, El, Key, KeyEvent, Tx, col, el, icon, row, text, text_input};

use super::icons;
use super::theme::{Theme, ty};
use crate::app::App;
use crate::app::palette::Item;

fn item_icon(item: &Item) -> &'static rune::Icon {
    match item {
        Item::Page(crate::app::Route::Equalizer, _) => &icons::EQ,
        Item::Page(crate::app::Route::Downloads, _) => &icons::DOWNLOAD,
        Item::Page(..) => &icons::FORWARD,
        Item::Playlist(..) => &icons::PLAYLIST,
        Item::Account(..) => &icons::SERVER,
        Item::Action(..) => &icons::PLAY,
        Item::Album(_) => &icons::ALBUM,
        Item::Artist(_) => &icons::ARTIST,
        Item::Song(_) => &icons::SONGS,
    }
}

pub fn view(s: &App, t: &Theme, win_w: f32) -> El {
    let Some(p) = &s.palette else { return el() };
    let items = s.palette_items();
    let w = (win_w - 48.0).min(580.0);
    let field = row()
        .w_full()
        .h(52.0)
        .px(18.0)
        .gap(12.0)
        .center_y()
        .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
        .child(icon(&icons::SEARCH, 16.0).color(t.text3))
        .child(
            text_input(&p.input, ty::HEADING).selection_color(t.selection)
                .key("palette-input")
                .single_line()
                .on_edit(|s: &mut App| &mut s.palette.as_mut().expect("palette open").input)
                .on_input_change(|s: &mut App, _| s.palette_changed())
                .on_input_key(|s: &mut App, ev: &KeyEvent, _: &mut Tx| match ev.key {
                    Key::Down => {
                        s.palette_move(1);
                        true
                    }
                    Key::Up => {
                        s.palette_move(-1);
                        true
                    }
                    Key::Enter => {
                        let i = s.palette.as_ref().map_or(0, |p| p.selected);
                        s.palette_pick(i);
                        true
                    }
                    Key::Escape => {
                        s.close_palette();
                        true
                    }
                    _ => false,
                })
                .placeholder(tr("Go to a page, playlist, album, artist or song…"), t.text3)
                .color(t.text)
                .grow(1.0)
                .min_w(0.0),
        );
    let mut list = col().w_full().padding(6.0).gap(1.0);
    if items.is_empty() {
        list = list.child(text(tr("Nothing matches")).font(ty::BODY).color(t.text3).px(12.0).py(14.0));
    }
    for (i, item) in items.iter().enumerate().take(18) {
        let (title, sub) = item.text();
        let sel = i == p.selected;
        list = list.child(
            row()
                .key(format!("palette-{i}"))
                .w_full()
                .h(44.0)
                .px(12.0)
                .gap(12.0)
                .center_y()
                .radius(8.0)
                .fill(if sel { t.selected } else { Color::TRANSPARENT })
                .hover(t.hover)
                .cursor(Cursor::Pointer)
                .on_press(move |s: &mut App| s.palette_pick(i))
                .child(icon(item_icon(item), 15.0).color(if sel { t.accent } else { t.text3 }))
                .child(
                    col()
                        .grow(1.0)
                        .min_w(0.0)
                        .gap(1.0)
                        .child(text(title).font(ty::BODY_STRONG).color(t.text).truncate())
                        .child(text(sub).font(ty::SMALL).color(t.text3).truncate()),
                )
                .child(if sel { text("↵").font(ty::SMALL).color(t.text3) } else { el() }),
        );
    }
    let card = col()
        .key("palette")
        .w(w)
        .max_h(520.0)
        .radius(14.0)
        .fill(t.raised)
        .border(1.0, t.line)
        .shadow(24.0, 70.0, t.shadow)
        .clip_rounded(14.0)
        .child(field)
        .child(col().w_full().max_h(468.0).scroll(rune::ScrollSpec { stick_bottom: false }).child(list));
    // A scrim over the window; a press outside the card closes it.
    el().key("palette-scrim")
        .pin(Some(0.0), Some(0.0), Some(0.0), Some(0.0))
        .fill(Color::BLACK.alpha(if t.dark { 0.45 } else { 0.25 }))
        .on_press(|s: &mut App| s.close_palette())
        .child(col().w_full().pt(90.0).items_center().child(card.on_press(|_: &mut App| {})))
}
