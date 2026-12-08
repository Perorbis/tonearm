//! Add-ons: the section in Settings (installing one, after seeing what it may do), an add-on's
//! own page (its settings, what it's doing, what it may reach), and its results on the search
//! page.

use rune::{El, TextEdit, col, row, text};

use super::icons;
use super::settings::{column_width, section, setting, switch};
use super::theme::{PAGE_PAD, Theme, ty};
use super::widgets;
use crate::addons::{Addon, FieldKind, Form, Item, Manifest, Page, SettingKind, provides};
use crate::app::addons::{Act, SETTINGS_TAB, is_addon_file};
use crate::app::{App, Load, Route};
use crate::i18n::{tr, trf};

/// What an add-on may reach, in words: the addresses typed into its settings, and the origins
/// its manifest names.
fn reach(m: &Manifest, values: Option<&std::collections::BTreeMap<String, serde_json::Value>>) -> Vec<String> {
    let mut out = Vec::new();
    for s in m.settings.iter().filter(|s| s.network) {
        let typed = values.and_then(|v| v.get(&s.key)).and_then(|v| v.as_str()).and_then(crate::addons::origin);
        out.push(match typed {
            Some(o) => trf("{address} (your “{setting}” setting)", &[("address", &o), ("setting", &s.label)]),
            None => trf("the address you enter as “{setting}”", &[("setting", &s.label)]),
        });
    }
    out.extend(m.network.iter().filter_map(|o| crate::addons::origin(o)).map(|o| o.to_string()));
    out
}

fn reach_text(m: &Manifest, values: Option<&std::collections::BTreeMap<String, serde_json::Value>>) -> String {
    let places = reach(m, values);
    if places.is_empty() { tr("It can't reach the internet or your network.").into() } else { trf("It can reach: {places}.", &[("places", &places.join(", "))]) }
}

fn byline(m: &Manifest) -> String {
    if m.author.trim().is_empty() { trf("Version {v}", &[("v", &m.version)]) } else { trf("Version {v} · by {author}", &[("v", &m.version), ("author", &m.author)]) }
}

/// Settings → Add-ons.
pub fn settings_section(s: &App, t: &Theme) -> El {
    let a = &s.addons;
    let mut c = col().w_full().key("addons-section").child(section(tr("ADD-ONS"), t));
    if let Some(p) = &a.pending {
        c = c.child(consent(p, t));
    }
    if let Some(e) = &a.error {
        c = c.child(text(e.clone()).key("addon-error").font(ty::SMALL).color(t.danger).wrap().mt(8.0));
    }
    for addon in &a.list {
        let id = addon.id().to_string();
        let on = s.addon_enabled(&id);
        let m = &addon.manifest;
        let detail = if m.description.is_empty() { byline(m) } else { format!("{} · {}", byline(m), m.description) };
        let (sw, open) = (id.clone(), id.clone());
        let control = row()
            .gap(10.0)
            .center_y()
            .child(switch(&format!("addon-on-{id}"), on, t).on_press(move |s: &mut App| s.set_addon_enabled(&sw, !on)))
            .child(widgets::pill(&format!("addon-open-{id}"), tr("Open"), None, false, t).on_press(move |s: &mut App| s.navigate(Route::Addon(open.clone()))));
        c = c.child(setting(&m.name, &detail, control, t));
    }
    for b in &a.broken {
        c = c.child(text(trf("Not loaded: {file}", &[("file", b)])).font(ty::SMALL).color(t.danger).wrap().mt(8.0));
    }
    let mut control = row().gap(8.0).center_y();
    if let Some(edit) = &a.path {
        control = control
            .child(field("addon-path", edit, tr("Path to the file"), t, |s| s.addons.path.get_or_insert_with(|| TextEdit::new("")), |s| s.open_typed_addon()))
            .child(widgets::pill("addon-path-open", tr("Open"), None, false, t).on_press(|s: &mut App| s.open_typed_addon()));
    } else {
        control = control.child(widgets::pill("addon-install", tr("Install Add-on…"), Some(&icons::PLUS), false, t).on_press_tx(|s: &mut App, tx| s.pick_addon(tx)));
    }
    c = c.child(setting(
        tr("Add-ons"),
        tr("Add features others have made, such as finding music on a service you run. Choose a .tonearm-addon file, or drop one here. Add-ons run sandboxed: they can't read your files, your Navidrome password or each other's settings, and they reach only the addresses they show before you install them."),
        control,
        t,
    ));
    let hover = a.drop_hover;
    c.radius(12.0)
        .border(if hover { 2.0 } else { 0.0 }, t.accent)
        .accepts_files(is_addon_file)
        .on_drop_files(|s: &mut App, files: &[std::path::PathBuf], _| {
            s.addons.drop_hover = false;
            if let Some(f) = files.first() {
                s.open_addon(f.clone());
            }
        })
        .on_drop_hover(|s: &mut App, over: bool, _| s.addons.drop_hover = over)
}

/// "Install MusicBox 1.0?": who made it, what it does, what it may reach.
fn consent(p: &crate::app::addons::Pending, t: &Theme) -> El {
    let m = &p.addon.manifest;
    let title = match &p.update_from {
        Some(old) if *old == m.version => trf("Install {name} {version} again?", &[("name", &m.name), ("version", &m.version)]),
        Some(old) => trf("Update {name} from {old} to {version}?", &[("name", &m.name), ("old", old), ("version", &m.version)]),
        None => trf("Install {name} {version}?", &[("name", &m.name), ("version", &m.version)]),
    };
    let mut body = col().gap(6.0).child(text(title).font(ty::HEADING).color(t.text));
    if !m.author.trim().is_empty() {
        body = body.child(text(trf("By {author}", &[("author", &m.author)])).font(ty::SMALL).color(t.text3));
    }
    if !m.description.is_empty() {
        body = body.child(text(m.description.clone()).font(ty::BODY).color(t.text2).wrap());
    }
    body = body
        .child(text(reach_text(m, None)).font(ty::SMALL_STRONG).color(t.text).wrap().mt(4.0))
        .child(text(tr("Install only add-ons from people you trust: what it finds and sends on your behalf is up to it.")).font(ty::SMALL).color(t.text3).wrap());
    let buttons = row()
        .gap(8.0)
        .mt(10.0)
        .child(widgets::pill("addon-confirm", tr("Install"), None, true, t).on_press(|s: &mut App| s.confirm_addon()))
        .child(widgets::pill("addon-cancel", tr("Cancel"), None, false, t).on_press(|s: &mut App| s.cancel_addon()));
    col().key("addon-consent").w_full().mt(10.0).padding(16.0).radius(14.0).fill(t.panel).border(1.0, t.line).child(body).child(buttons)
}

/// A one-line text field with a key of its own.
fn field(key: &str, edit: &TextEdit, placeholder: &str, t: &Theme, access: impl for<'a> Fn(&'a mut App) -> &'a mut TextEdit + 'static, submit: impl Fn(&mut App) + 'static) -> El {
    row().w(260.0).h(34.0).px(10.0).center_y().radius(8.0).fill(t.field).border(1.0, t.line).focus_within_ring(2.0, 0.0, t.accent).child(
        rune::text_input(edit, ty::BODY).selection_color(t.selection)
            .key(key.to_string())
            .single_line()
            .on_edit(access)
            .on_submit(move |s: &mut App, _| submit(s))
            .placeholder(placeholder, t.text3)
            .color(t.text)
            .grow(1.0)
            .min_w(0.0),
    )
}

/// An add-on's page.
pub fn page(s: &App, id: &str, t: &Theme, w: f32) -> El {
    let Some(addon) = s.addon(id) else {
        return col().w_full().child(widgets::empty(t, tr("This add-on isn't installed."), tr("It may have been removed.")));
    };
    let m = &addon.manifest;
    let inner = column_width(w);
    let on = s.addon_enabled(id);
    let mut c = col().w(inner);
    let (sw, rm) = (id.to_string(), id.to_string());
    let actions = row()
        .gap(10.0)
        .center_y()
        .child(switch("addon-page-on", on, t).on_press(move |s: &mut App| s.set_addon_enabled(&sw, !on)))
        .child(widgets::pill("addon-remove", tr("Remove"), None, false, t).on_press(move |s: &mut App| s.remove_addon(&rm)));
    c = c.child(
        row()
            .w_full()
            .pt(8.0)
            .justify_between()
            .items_end()
            .child(col().gap(4.0).grow(1.0).min_w(0.0).child(text(m.name.clone()).font(ty::DISPLAY).color(t.text)).child(text(byline(m)).font(ty::SMALL).color(t.text3)))
            .child(actions),
    );
    if !m.description.is_empty() {
        c = c.child(text(m.description.clone()).font(ty::BODY).color(t.text2).wrap().mt(12.0));
    }
    if !on {
        c = c.child(text(tr("Switched off: Tonearm doesn't call it.")).font(ty::SMALL_STRONG).color(t.text3).mt(8.0));
    }

    let has_page = addon.provides(provides::PAGE);
    let active_tab = s.addon_page_tab(&addon);
    if has_page {
        let mut tabs = row().gap(8.0).mt(18.0);
        for pt in &m.page_tabs {
            let selected = active_tab == pt.id;
            let (aid, tid) = (id.to_string(), pt.id.clone());
            tabs = tabs.child(
                widgets::pill(&format!("addon-page-tab-{}", pt.id), crate::i18n::tr_known(&pt.label), None, selected, t)
                    .on_press(move |s: &mut App| s.set_addon_page_tab(&aid, tid.clone())),
            );
        }
        let aid = id.to_string();
        tabs = tabs.child(
            widgets::pill("addon-page-tab-settings", tr("Settings"), None, active_tab == SETTINGS_TAB, t)
                .on_press(move |s: &mut App| s.set_addon_page_tab(&aid, SETTINGS_TAB.into())),
        );
        c = c.child(tabs);
    }

    if has_page && active_tab != SETTINGS_TAB {
        if on {
            c = c.child(page_tab_body(s, id, &active_tab, t, inner));
        }
        return row().w_full().px(PAGE_PAD).pb(48.0).child(c);
    }

    if !m.settings.is_empty() || addon.provides(provides::CHECK) {
        c = c.child(section(tr("SETTINGS"), t));
        let st = s.addon_settings(id);
        for setting_def in &m.settings {
            let (key, aid) = (setting_def.key.clone(), id.to_string());
            let fkey = (aid.clone(), key.clone());
            let control = match setting_def.kind {
                SettingKind::Switch => {
                    let value = st.and_then(|a| a.values.get(&key)).and_then(|v| v.as_bool()).unwrap_or(false);
                    switch(&format!("addon-setting-{key}"), value, t).on_press(move |s: &mut App| s.set_addon_switch(&aid, &key, !value))
                }
                SettingKind::Secret => {
                    let set = st.is_some_and(|a| a.secrets.contains(&key));
                    let edit = s.addons.fields.get(&fkey).cloned().unwrap_or_else(|| TextEdit::new("").secure());
                    let placeholder = if set { tr("Saved · type to replace") } else if setting_def.placeholder.is_empty() { "" } else { &setting_def.placeholder };
                    let (a2, k2, a3) = (aid.clone(), key.clone(), aid.clone());
                    let mut r = row().gap(8.0).center_y().child(field(&format!("addon-setting-{key}"), &edit, placeholder, t, move |s| s.addon_field(&a2, &k2), move |s| s.save_addon(&a3)));
                    if set {
                        let (a4, k4) = (aid.clone(), key.clone());
                        r = r.child(widgets::pill(&format!("addon-forget-{key}"), tr("Forget"), None, false, t).on_press(move |s: &mut App| s.clear_addon_secret(&a4, &k4)));
                    }
                    r
                }
                SettingKind::Text | SettingKind::Url => {
                    let current = st.and_then(|a| a.values.get(&key)).and_then(|v| v.as_str()).unwrap_or("");
                    let edit = s.addons.fields.get(&fkey).cloned().unwrap_or_else(|| TextEdit::new(current));
                    let (a2, k2, a3) = (aid.clone(), key.clone(), aid.clone());
                    field(&format!("addon-setting-{key}"), &edit, &setting_def.placeholder, t, move |s| s.addon_field(&a2, &k2), move |s| s.save_addon(&a3))
                }
            };
            c = c.child(setting(&setting_def.label, &setting_def.help, control, t));
        }
        let (sv, ck) = (id.to_string(), id.to_string());
        let mut buttons = row().gap(8.0).mt(14.0).center_y();
        if m.settings.iter().any(|d| d.kind != SettingKind::Switch) {
            buttons = buttons.child(widgets::pill("addon-save", tr("Save"), None, true, t).on_press(move |s: &mut App| s.save_addon(&sv)));
        }
        if addon.provides(provides::CHECK) {
            let busy = matches!(s.addons.checks.get(id), Some(Load::Loading));
            let check = widgets::pill("addon-check", if busy { tr("Checking…") } else { tr("Check") }, None, false, t).on_press(move |s: &mut App| s.addon_check(&ck));
            buttons = buttons.child(if busy { check.opacity(0.55) } else { check });
            match s.addons.checks.get(id) {
                Some(Load::Ready(msg)) => buttons = buttons.child(row().gap(6.0).center_y().child(rune::icon(&icons::CHECK, 14.0).color(t.good)).child(text(msg.clone()).font(ty::SMALL).color(t.text2).wrap())),
                Some(Load::Failed(e)) => buttons = buttons.child(text(e.clone()).font(ty::SMALL).color(t.danger).wrap().grow(1.0).min_w(0.0)),
                _ => {}
            }
        }
        c = c.child(buttons);
    }

    if !has_page && addon.provides(provides::ACTIVITY) && on {
        c = c.child(section(tr("ACTIVITY"), t));
        c = c.child(match s.addons.activity.get(id) {
            None | Some(Load::Idle) | Some(Load::Loading) => text(tr("Asking…")).font(ty::SMALL).color(t.text3).mt(8.0),
            Some(Load::Failed(e)) => text(e.clone()).font(ty::SMALL).color(t.danger).wrap().mt(8.0),
            Some(Load::Ready(a)) if a.items.is_empty() => text(if a.note.is_empty() { tr("Nothing going on.").to_string() } else { a.note.clone() }).font(ty::SMALL).color(t.text3).wrap().mt(8.0),
            Some(Load::Ready(a)) => {
                let mut list = col().w_full();
                if !a.note.is_empty() {
                    list = list.child(text(a.note.clone()).font(ty::SMALL).color(t.text3).wrap().mt(6.0));
                }
                for item in &a.items {
                    let (label, color) = match item.state.as_str() {
                        "done" => (tr("Done"), t.good),
                        "failed" => (tr("Failed"), t.danger),
                        "working" => (tr("Working"), t.accent),
                        _ => (tr("Waiting"), t.text3),
                    };
                    let mut words = col().grow(1.0).min_w(0.0).gap(2.0).child(text(item.title.clone()).font(ty::BODY_STRONG).color(t.text).truncate());
                    if !item.subtitle.is_empty() {
                        words = words.child(text(item.subtitle.clone()).font(ty::SMALL).color(t.text2).truncate());
                    }
                    if !item.detail.is_empty() {
                        words = words.child(text(item.detail.clone()).font(ty::SMALL).color(t.text3).wrap());
                    }
                    list = list.child(
                        row()
                            .key(format!("activity-{}", item.id))
                            .w_full()
                            .py(10.0)
                            .gap(14.0)
                            .center_y()
                            .border_sides([0.0, 0.0, 1.0, 0.0], t.line)
                            .child(words)
                            .child(text(label).font(ty::SMALL_STRONG).color(color)),
                    );
                }
                list
            }
        });
    }

    if m.sidebar && on {
        use crate::app::sidebar::{ADDONS, addon_key};
        let key = addon_key(id);
        let shown = s.sidebar_shows(&key);
        let detail = if s.sidebar_shows(ADDONS) { tr("A link to this add-on's page under ADD-ONS in the sidebar.") } else { tr("The sidebar hides all add-ons now: Settings → General → Sidebar shows them again.") };
        c = c.child(section(tr("SIDEBAR"), t));
        c = c.child(setting(tr("Show in Sidebar"), detail, switch("addon-sidebar", shown, t).on_press(move |s: &mut App| s.set_sidebar_shown(&key, !shown)), t));
    }

    c = c.child(section(tr("WHAT IT MAY DO"), t));
    let values = s.addon_settings(id).map(|a| &a.values);
    c = c.child(text(reach_text(m, values)).font(ty::SMALL).color(t.text2).wrap().mt(6.0));
    c = c.child(text(tr("It runs sandboxed: it can't read your files, your Navidrome password or other add-ons' settings.")).font(ty::SMALL).color(t.text3).wrap().mt(4.0));
    if crate::addons::origin(&m.homepage).is_some() {
        let url = m.homepage.clone();
        c = c.child(widgets::link("addon-homepage", &m.homepage, t).mt(8.0).on_press_tx(move |_: &mut App, tx| {
            let _ = tx.open_url(&url);
        }));
    }
    row().w_full().px(PAGE_PAD).pb(48.0).child(c)
}

fn state_badge(state: &str, t: &Theme) -> (&'static str, rune::Color) {
    match state {
        "done" => (tr("Done"), t.good),
        "failed" => (tr("Failed"), t.danger),
        "working" => (tr("Working"), t.accent),
        _ => (tr("Waiting"), t.text3),
    }
}

/// One interactive tab of an add-on's page (forms, top-level buttons, and sections of items).
fn page_tab_body(s: &App, id: &str, tab: &str, t: &Theme, w: f32) -> El {
    let key = (id.to_string(), tab.to_string());
    match s.addons.pages.get(&key) {
        None | Some(Load::Idle) | Some(Load::Loading) => text(tr("Asking…")).font(ty::SMALL).color(t.text3).mt(16.0),
        Some(Load::Failed(e)) => {
            let (aid, tid) = (id.to_string(), tab.to_string());
            col()
                .w_full()
                .mt(16.0)
                .gap(10.0)
                .child(text(e.clone()).font(ty::SMALL).color(t.danger).wrap())
                .child(row().child(widgets::pill("addon-page-retry", tr("Refresh"), Some(&icons::REFRESH), false, t).on_press(move |s: &mut App| s.addon_page(&aid, &tid))))
        }
        Some(Load::Ready(p)) => render_page(s, id, p, t, w),
    }
}

fn render_page(s: &App, id: &str, p: &Page, t: &Theme, w: f32) -> El {
    let mut c = col().w_full().mt(16.0).gap(16.0);
    if !p.note.is_empty() || !p.actions.is_empty() {
        let mut bar = row().w_full().gap(10.0).center_y().justify_between();
        bar = bar.child(if p.note.is_empty() {
            rune::el().grow(1.0)
        } else {
            text(p.note.clone()).font(ty::SMALL).color(t.text2).wrap().grow(1.0).min_w(0.0)
        });
        if !p.actions.is_empty() {
            let mut btns = row().gap(8.0).center_y();
            for act in &p.actions {
                let busy = s.addons.submits.get(&(id.to_string(), String::new(), act.id.clone())) == Some(&Act::Busy);
                let (aid, act_id) = (id.to_string(), act.id.clone());
                let btn = widgets::pill(&format!("addon-page-act-{}", act.id), &act.label, None, act.primary, t)
                    .on_press(move |s: &mut App| s.addon_submit(&aid, String::new(), act_id.clone()));
                btns = btns.child(if busy { btn.opacity(0.55) } else { btn });
            }
            bar = bar.child(btns);
        }
        c = c.child(bar);
    }
    for form in &p.forms {
        c = c.child(render_form(s, id, form, t));
    }
    for sec in &p.sections {
        let mut sc = col().w_full();
        if !sec.title.is_empty() {
            sc = sc.child(text(sec.title.to_uppercase()).font(ty::CAPTION).color(t.text3).mt(4.0).mb(4.0));
        }
        for item in &sec.items {
            sc = sc.child(item_row(s, id, item, t, w));
        }
        c = c.child(sc);
    }
    c
}

fn render_form(s: &App, id: &str, f: &Form, t: &Theme) -> El {
    let mut box_el = col().key(format!("addon-form-{id}-{}", f.id)).w_full().padding(16.0).radius(12.0).fill(t.panel).border(1.0, t.line).gap(10.0);
    if !f.title.is_empty() {
        box_el = box_el.child(text(f.title.clone()).font(ty::HEADING).color(t.text));
    }
    if !f.description.is_empty() {
        box_el = box_el.child(text(f.description.clone()).font(ty::SMALL).color(t.text2).wrap());
    }
    let primary_action = f.actions.iter().find(|a| a.primary).or_else(|| f.actions.first()).map(|a| a.id.clone());
    for fld in &f.fields {
        let fk = (id.to_string(), f.id.clone(), fld.key.clone());
        let wkey = format!("addon-ff-{}-{}-{}", id, f.id, fld.key);
        match fld.kind {
            FieldKind::Switch => {
                let value = s.addons.form_bool.get(&fk).copied().unwrap_or_else(|| fld.value.as_bool().unwrap_or(false));
                let (aid, fid, key) = (id.to_string(), f.id.clone(), fld.key.clone());
                let ctrl = switch(&wkey, value, t).on_press(move |s: &mut App| s.set_addon_form_bool(&aid, &fid, &key, !value));
                box_el = box_el.child(setting(&fld.label, &fld.help, ctrl, t));
            }
            FieldKind::Multiline => {
                let init = fld.value.as_str().unwrap_or("").to_string();
                let edit = s.addons.form_text.get(&fk).cloned().unwrap_or_else(|| TextEdit::new(&init));
                let (aid, fid, key) = (id.to_string(), f.id.clone(), fld.key.clone());
                let init_cb = init.clone();
                let mut field_col = col().w_full().gap(6.0).child(text(fld.label.clone()).font(ty::BODY_STRONG).color(t.text));
                if !fld.help.is_empty() {
                    field_col = field_col.child(text(fld.help.clone()).font(ty::SMALL).color(t.text3).wrap());
                }
                let input = rune::el()
                    .w_full()
                    .h(100.0)
                    .px(10.0)
                    .py(8.0)
                    .radius(8.0)
                    .fill(t.field)
                    .border(1.0, t.line)
                    .focus_within_ring(2.0, 0.0, t.accent)
                    .child(
                        rune::text_input(&edit, ty::BODY).selection_color(t.selection)
                            .key(wkey)
                            .on_edit(move |s: &mut App| s.addon_form_field(&aid, &fid, &key, &init_cb, false))
                            .placeholder(fld.placeholder.clone(), t.text3)
                            .color(t.text)
                            .w_full()
                            .h_full(),
                    );
                box_el = box_el.child(field_col.child(input));
            }
            FieldKind::Text | FieldKind::Secret => {
                let secret = fld.kind == FieldKind::Secret;
                let init = fld.value.as_str().unwrap_or("").to_string();
                let edit = s.addons.form_text.get(&fk).cloned().unwrap_or_else(|| if secret { TextEdit::new(&init).secure() } else { TextEdit::new(&init) });
                let (aid, fid, key) = (id.to_string(), f.id.clone(), fld.key.clone());
                let (aid_sub, fid_sub, act_sub) = (id.to_string(), f.id.clone(), primary_action.clone());
                let init_cb = init.clone();
                let ctrl = field(
                    &wkey,
                    &edit,
                    &fld.placeholder,
                    t,
                    move |s| s.addon_form_field(&aid, &fid, &key, &init_cb, secret),
                    move |s| {
                        if let Some(act) = &act_sub {
                            s.addon_submit(&aid_sub, fid_sub.clone(), act.clone());
                        }
                    },
                );
                box_el = box_el.child(setting(&fld.label, &fld.help, ctrl, t));
            }
        }
    }
    if !f.actions.is_empty() {
        let mut btns = row().gap(8.0).mt(4.0).center_y();
        for act in &f.actions {
            let busy = s.addons.submits.get(&(id.to_string(), f.id.clone(), act.id.clone())) == Some(&Act::Busy);
            let (aid, fid, act_id) = (id.to_string(), f.id.clone(), act.id.clone());
            let btn = widgets::pill(&format!("addon-form-act-{}-{}", f.id, act.id), &act.label, None, act.primary, t)
                .on_press(move |s: &mut App| s.addon_submit(&aid, fid.clone(), act_id.clone()));
            btns = btns.child(if busy { btn.opacity(0.55) } else { btn });
        }
        box_el = box_el.child(btns);
    }
    box_el
}

/// The add-ons' sections on the search page: a button to ask each one, then what it found.
pub fn search_sections(s: &App, t: &Theme, w: f32) -> Option<El> {
    let addons = s.searching_addons();
    if addons.is_empty() || s.search_query.is_empty() {
        return None;
    }
    let mut c = col().w_full().px(PAGE_PAD).pt(30.0).gap(30.0);
    for addon in addons {
        c = c.child(search_section(s, &addon, t, w - PAGE_PAD * 2.0));
    }
    Some(c)
}

fn search_section(s: &App, addon: &Addon, t: &Theme, w: f32) -> El {
    let id = addon.id().to_string();
    let name = &addon.manifest.name;
    let q = &s.search_query;
    let tab = s.addon_search_tab(addon);
    let key = (id.clone(), tab.clone());
    let current = s.addons.searches.get(&key).filter(|(asked, _)| asked == q).map(|(_, l)| l);
    let drill = s.addons.drill.get(&key).filter(|(asked, _)| asked == q).map(|(_, r)| r);
    let ask = {
        let id = id.clone();
        let label = if current.is_some() { tr("Search Again").to_string() } else { trf("Search {name}", &[("name", name)]) };
        widgets::pill(&format!("addon-search-{id}"), &label, Some(&icons::SEARCH), current.is_none(), t).on_press(move |s: &mut App| s.addon_search(&id))
    };
    let open = {
        let id = id.clone();
        widgets::link(&format!("addon-page-{id}"), tr("Open"), t).on_press(move |s: &mut App| s.navigate(Route::Addon(id.clone())))
    };
    let mut c = col().w_full().key(format!("addon-results-{id}")).child(widgets::section_title(name, Some(row().gap(14.0).center_y().child(open).child(ask)), t));
    if !addon.manifest.search_tabs.is_empty() {
        let mut tabs = row().gap(8.0).mb(10.0);
        for st in &addon.manifest.search_tabs {
            let selected = st.id == tab;
            let (aid, tid) = (id.clone(), st.id.clone());
            let label = crate::i18n::tr_known(&st.label);
            tabs = tabs.child(
                widgets::pill(&format!("addon-tab-{id}-{}", st.id), label, None, selected, t)
                    .on_press(move |s: &mut App| s.set_addon_search_tab(&aid, tid.clone())),
            );
        }
        c = c.child(tabs);
    }
    if let Some(found) = drill {
        let (aid, tid) = (id.clone(), tab.clone());
        c = c.child(
            row()
                .mb(10.0)
                .child(widgets::pill(&format!("addon-back-{id}"), tr("Back"), Some(&icons::BACK), false, t).on_press(move |s: &mut App| s.addon_drill_back(&aid, &tid))),
        );
        c = render_results(c, s, &id, name, q, found, t, w);
    } else {
        match current {
            None => c = c.child(text(trf("Not in your library? {name} may find “{q}”.", &[("name", name), ("q", q)])).font(ty::SMALL).color(t.text3)),
            Some(Load::Idle) | Some(Load::Loading) => c = c.child(text(trf("Asking {name}…", &[("name", name)])).font(ty::SMALL).color(t.text3).looping(rune::LoopSpec::opacity(1.4, 0.0, 0.35, 1.0))),
            Some(Load::Failed(e)) => c = c.child(text(e.clone()).font(ty::SMALL).color(t.danger).wrap()),
            Some(Load::Ready(found)) => c = render_results(c, s, &id, name, q, found, t, w),
        }
    }
    c
}

fn render_results(mut c: El, s: &App, id: &str, name: &str, q: &str, found: &crate::addons::SearchResults, t: &Theme, w: f32) -> El {
    if !found.note.is_empty() {
        c = c.child(text(found.note.clone()).font(ty::SMALL).color(t.text3).wrap().mb(8.0));
    }
    if found.sections.iter().all(|sec| sec.items.is_empty()) {
        c = c.child(text(trf("{name} found nothing for “{q}”.", &[("name", &name), ("q", &q)])).font(ty::SMALL).color(t.text3));
    }
    for sec in found.sections.iter().filter(|sec| !sec.items.is_empty()) {
        c = c.child(text(sec.title.to_uppercase()).font(ty::CAPTION).color(t.text3).mt(10.0).mb(4.0));
        for item in &sec.items {
            c = c.child(item_row(s, id, item, t, w));
        }
    }
    c
}

fn item_row(s: &App, addon: &str, item: &Item, t: &Theme, w: f32) -> El {
    let mut words = col().grow(1.0).min_w(0.0).gap(2.0).child(text(item.title.clone()).font(ty::BODY_STRONG).color(t.text).truncate());
    if !item.subtitle.is_empty() {
        words = words.child(text(item.subtitle.clone()).font(ty::SMALL).color(t.text2).truncate());
    }
    if !item.detail.is_empty() {
        words = words.child(text(item.detail.clone()).font(ty::SMALL).color(t.text3).truncate());
    }
    let mut r = row().key(format!("addon-item-{addon}-{}", item.id)).w(w).py(9.0).gap(14.0).center_y().border_sides([0.0, 0.0, 1.0, 0.0], t.line).child(words);
    if let Some(d) = item.duration {
        r = r.child(text(format!("{}:{:02}", d / 60, d % 60)).font(ty::NUM).color(t.text3));
    }
    if !item.state.is_empty() {
        let (label, color) = state_badge(&item.state, t);
        r = r.child(text(label).font(ty::SMALL_STRONG).color(color));
    }
    for action in &item.actions {
        let k = (addon.to_string(), item.id.clone(), action.id.clone());
        let state = s.addons.acts.get(&k);
        let key = format!("addon-act-{addon}-{}-{}", item.id, action.id);
        let b = match state {
            Some(Act::Busy) => widgets::pill(&key, &action.label, None, false, t).opacity(0.55),
            Some(Act::Done) => widgets::pill(&key, &action.label, Some(&icons::CHECK), false, t),
            _ => {
                let (a, it, act) = (addon.to_string(), item.clone(), action.id.clone());
                let ic = if action.primary && matches!(item.kind.as_str(), "song" | "album") { Some(&icons::DOWNLOAD) } else { None };
                widgets::pill(&key, &action.label, ic, action.primary && state.is_none(), t).on_press(move |s: &mut App| s.addon_action(&a, it.clone(), act.clone()))
            }
        };
        r = r.child(b);
    }
    r
}
