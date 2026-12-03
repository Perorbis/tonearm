//! Add-ons in the app: installing one (after the user has seen what it may do), its settings,
//! and calling it: from the search page, from its buttons, and for its page's activity.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use rune::{FileDialogOptions, TextEdit, Tx};
use serde_json::Value;

use super::{App, Load, Route};
use crate::addons::{Activity, Addon, AddonSettings, FieldKind, Item, Page, SearchResults, SettingKind, provides};
use crate::i18n::{tr, trf};

/// Seconds between looks at an add-on's activity while its page shows.
const ACTIVITY_EVERY: f64 = 5.0;
/// Tab id for Tonearm's built-in Settings tab on an add-on's page.
pub const SETTINGS_TAB: &str = "_settings";

/// An add-on read from a file, waiting for the user to say yes.
pub struct Pending {
    pub addon: Arc<Addon>,
    bytes: Arc<Vec<u8>>,
    /// The version installed now, when this replaces it.
    pub update_from: Option<String>,
}

/// A button pressed on an add-on's result.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Busy,
    Done,
    Failed,
}

pub struct Addons {
    dir: PathBuf,
    pub list: Vec<Arc<Addon>>,
    /// Files in the add-ons folder that couldn't be read.
    pub broken: Vec<String>,
    pub pending: Option<Pending>,
    pub error: Option<String>,
    /// Where there's no Open dialog (Linux development builds), the file's path typed.
    pub path: Option<TextEdit>,
    /// Settings being typed, by add-on and key.
    pub fields: HashMap<(String, String), TextEdit>,
    /// Each add-on's search, by `(addon_id, tab_id)`: the query it was for, and its answer.
    pub searches: HashMap<(String, String), (String, Load<SearchResults>)>,
    /// Selected search tab per add-on, for a given query (resets to the first tab on a new query).
    pub search_tabs: HashMap<String, (String, String)>,
    /// Drill-down results shown inside `(addon_id, tab_id)` (for example, an artist's albums).
    pub drill: HashMap<(String, String), (String, SearchResults)>,
    /// By add-on, item and action.
    pub acts: HashMap<(String, String, String), Act>,
    pub activity: HashMap<String, Load<Activity>>,
    activity_busy: HashSet<String>,
    activity_at: HashMap<String, f64>,
    /// Active tab on each add-on's own page (`SETTINGS_TAB` or a tab id from `page_tabs`).
    pub page_tabs: HashMap<String, String>,
    /// Loaded page content per `(addon_id, tab_id)`.
    pub pages: HashMap<(String, String), Load<Page>>,
    page_busy: HashSet<(String, String)>,
    page_at: HashMap<(String, String), f64>,
    /// Typed form fields by `(addon_id, form_id, field_key)`.
    pub form_text: HashMap<(String, String, String), TextEdit>,
    /// Switch form fields by `(addon_id, form_id, field_key)`.
    pub form_bool: HashMap<(String, String, String), bool>,
    /// In-flight form/page submissions by `(addon_id, form_id, action_id)`.
    pub submits: HashMap<(String, String, String), Act>,
    pub checks: HashMap<String, Load<String>>,
    /// A file is being dragged over the add-ons section.
    pub drop_hover: bool,
}

impl Addons {
    pub fn new(dir: PathBuf) -> Addons {
        Addons {
            dir,
            list: Vec::new(),
            broken: Vec::new(),
            pending: None,
            error: None,
            path: None,
            fields: HashMap::new(),
            searches: HashMap::new(),
            search_tabs: HashMap::new(),
            drill: HashMap::new(),
            acts: HashMap::new(),
            activity: HashMap::new(),
            activity_busy: HashSet::new(),
            activity_at: HashMap::new(),
            page_tabs: HashMap::new(),
            pages: HashMap::new(),
            page_busy: HashSet::new(),
            page_at: HashMap::new(),
            form_text: HashMap::new(),
            form_bool: HashMap::new(),
            submits: HashMap::new(),
            checks: HashMap::new(),
            drop_hover: false,
        }
    }

    fn forget(&mut self, id: &str) {
        self.searches.retain(|k, _| k.0 != id);
        self.search_tabs.remove(id);
        self.drill.retain(|k, _| k.0 != id);
        self.activity.remove(id);
        self.activity_at.remove(id);
        self.page_tabs.remove(id);
        self.pages.retain(|k, _| k.0 != id);
        self.page_busy.retain(|k| k.0 != id);
        self.page_at.retain(|k, _| k.0 != id);
        self.form_text.retain(|k, _| k.0 != id);
        self.form_bool.retain(|k, _| k.0 != id);
        self.submits.retain(|k, _| k.0 != id);
        self.checks.remove(id);
        self.acts.retain(|k, _| k.0 != id);
        self.fields.retain(|k, _| k.0 != id);
    }
}

/// A file that may be an add-on, by its name.
pub fn is_addon_file(p: &std::path::Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case(crate::addons::EXTENSION) || e.eq_ignore_ascii_case("wasm"))
}

impl App {
    /// Reads the installed add-ons, at launch.
    pub(super) fn load_addons(&mut self) {
        let dir = self.addons.dir.clone();
        self.in_background(
            move || crate::addons::read_installed(&dir),
            |s: &mut App, (ok, bad): (Vec<Addon>, Vec<String>)| {
                let mut list: Vec<Arc<Addon>> = ok.into_iter().map(Arc::new).collect();
                list.sort_by_key(|a| a.manifest.name.to_lowercase());
                s.addons.list = list;
                s.addons.broken = bad;
            },
        );
    }

    pub fn addon(&self, id: &str) -> Option<Arc<Addon>> {
        self.addons.list.iter().find(|a| a.id() == id).cloned()
    }

    pub fn addon_settings(&self, id: &str) -> Option<&AddonSettings> {
        self.settings.addons.iter().find(|a| a.id == id)
    }

    pub fn addon_enabled(&self, id: &str) -> bool {
        self.addon_settings(id).is_none_or(|a| a.enabled)
    }

    /// The add-ons that search, switched on, in order.
    pub fn searching_addons(&self) -> Vec<Arc<Addon>> {
        self.addons.list.iter().filter(|a| a.provides(provides::SEARCH) && self.addon_enabled(a.id())).cloned().collect()
    }

    /// Enabled add-ons that asked to appear in the sidebar, whether it shows them or not.
    pub fn sidebar_capable_addons(&self) -> Vec<Arc<Addon>> {
        self.addons.list.iter().filter(|a| a.manifest.sidebar && self.addon_enabled(a.id())).cloned().collect()
    }

    /// The add-ons the sidebar shows: none when its add-ons group is hidden, and not those
    /// hidden one by one.
    pub fn sidebar_addons(&self) -> Vec<Arc<Addon>> {
        use super::sidebar::{ADDONS, addon_key};
        if !self.sidebar_shows(ADDONS) {
            return Vec::new();
        }
        self.sidebar_capable_addons().into_iter().filter(|a| self.sidebar_shows(&addon_key(a.id()))).collect()
    }

    /// Shows the Open dialog for an add-on file.
    pub fn pick_addon(&mut self, tx: &mut Tx) {
        self.addons.error = None;
        let options = FileDialogOptions { title: tr("Install Add-on").into(), ..Default::default() }.filter(tr("Tonearm add-on"), &[crate::addons::EXTENSION, "wasm"]);
        tx.open_file(options, |s: &mut App, r, _| match r {
            Ok(Some(path)) => s.open_addon(path),
            Ok(None) => {}
            // No dialog here: the path is typed instead.
            Err(_) => s.addons.path = Some(TextEdit::new("")),
        });
    }

    /// The typed path, from where there's no Open dialog.
    pub fn open_typed_addon(&mut self) {
        let Some(edit) = &self.addons.path else { return };
        let path = edit.text.trim().trim_matches('"').to_string();
        if !path.is_empty() {
            self.open_addon(PathBuf::from(path));
        }
    }

    /// Reads an add-on file and asks the user before installing it.
    pub fn open_addon(&mut self, path: PathBuf) {
        self.addons.error = None;
        self.in_background(
            move || {
                let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
                let addon = crate::addons::read(&bytes)?;
                Ok((addon, bytes))
            },
            |s: &mut App, r: Result<(Addon, Vec<u8>), String>| match r {
                Ok((addon, bytes)) => {
                    let update_from = s.addon(addon.id()).map(|a| a.manifest.version.clone());
                    s.addons.pending = Some(Pending { addon: Arc::new(addon), bytes: Arc::new(bytes), update_from });
                    s.addons.path = None;
                    s.settings_tab = super::SettingsTab::Addons;
                    if s.route != Route::Settings {
                        s.navigate(Route::Settings);
                    }
                }
                Err(e) => s.addons.error = Some(e),
            },
        );
    }

    pub fn cancel_addon(&mut self) {
        self.addons.pending = None;
    }

    /// Installs the add-on the user said yes to.
    pub fn confirm_addon(&mut self) {
        let Some(p) = self.addons.pending.take() else { return };
        let (dir, addon, bytes) = (self.addons.dir.clone(), p.addon, p.bytes);
        let id = addon.id().to_string();
        self.in_background(
            move || crate::addons::install(&dir, &id, &bytes),
            move |s: &mut App, r: Result<(), String>| match r {
                Ok(()) => {
                    let id = addon.id().to_string();
                    s.addons.forget(&id);
                    s.addons.list.retain(|a| a.id() != id);
                    s.addons.list.push(addon.clone());
                    s.addons.list.sort_by_key(|a| a.manifest.name.to_lowercase());
                    if s.addon_settings(&id).is_none() {
                        s.settings.addons.push(AddonSettings { id: id.clone(), ..Default::default() });
                        s.save_settings();
                        if addon.provides(provides::PAGE) {
                            s.addons.page_tabs.insert(id.clone(), SETTINGS_TAB.into());
                        }
                    }
                    s.toast(trf("{name} is installed", &[("name", &addon.manifest.name)]));
                    s.navigate(Route::Addon(id));
                }
                Err(e) => s.addons.error = Some(trf("Couldn't install the add-on: {e}", &[("e", &e)])),
            },
        );
    }

    /// Removes an add-on, its file, its settings and its secrets.
    pub fn remove_addon(&mut self, id: &str) {
        let Some(addon) = self.addon(id) else { return };
        let settings = self.addon_settings(id).cloned();
        self.settings.addons.retain(|a| a.id != id);
        self.save_settings();
        self.addons.list.retain(|a| a.id() != id);
        self.addons.forget(id);
        if self.route == Route::Addon(id.to_string()) {
            self.settings_tab = super::SettingsTab::Addons;
            self.navigate(Route::Settings);
        }
        let (dir, id) = (self.addons.dir.clone(), id.to_string());
        self.in_background(
            move || {
                if let Some(s) = settings {
                    crate::addons::forget_secrets(&s);
                }
                crate::addons::uninstall(&dir, &id)
            },
            |s: &mut App, r: Result<(), String>| {
                if let Err(e) = r {
                    s.toast(trf("Couldn't remove the add-on: {e}", &[("e", &e)]));
                }
            },
        );
        self.toast(trf("{name} was removed", &[("name", &addon.manifest.name)]));
    }

    fn addon_settings_mut(&mut self, id: &str) -> &mut AddonSettings {
        let i = match self.settings.addons.iter().position(|a| a.id == id) {
            Some(i) => i,
            None => {
                self.settings.addons.push(AddonSettings { id: id.into(), ..Default::default() });
                self.settings.addons.len() - 1
            }
        };
        &mut self.settings.addons[i]
    }

    pub fn set_addon_enabled(&mut self, id: &str, on: bool) {
        self.addon_settings_mut(id).enabled = on;
        self.save_settings();
    }

    pub fn set_addon_switch(&mut self, id: &str, key: &str, on: bool) {
        self.addon_settings_mut(id).values.insert(key.into(), Value::Bool(on));
        self.save_settings();
        self.addons.checks.remove(id);
        self.addons.pages.retain(|k, _| k.0 != id);
        self.addons.page_at.retain(|k, _| k.0 != id);
    }

    /// The field for a setting, as typed so far (a text setting starts with its value).
    pub fn addon_field(&mut self, id: &str, key: &str) -> &mut TextEdit {
        let current = self.addon_settings(id).and_then(|a| a.values.get(key)).and_then(Value::as_str).unwrap_or("").to_string();
        let secret = self.addon(id).is_some_and(|a| a.manifest.settings.iter().any(|s| s.key == key && s.kind == SettingKind::Secret));
        self.addons.fields.entry((id.into(), key.into())).or_insert_with(|| if secret { TextEdit::new("").secure() } else { TextEdit::new(&current) })
    }

    /// Keeps what was typed into an add-on's settings. An empty secret field keeps the secret.
    pub fn save_addon(&mut self, id: &str) {
        let Some(addon) = self.addon(id) else { return };
        let mut secrets = Vec::new();
        for setting in &addon.manifest.settings {
            let Some(edit) = self.addons.fields.get(&(id.to_string(), setting.key.clone())) else { continue };
            let text = edit.text.trim().to_string();
            match setting.kind {
                SettingKind::Secret if !text.is_empty() => secrets.push((setting.key.clone(), text)),
                SettingKind::Secret | SettingKind::Switch => {}
                _ => {
                    self.addon_settings_mut(id).values.insert(setting.key.clone(), Value::String(text));
                }
            }
        }
        // A secret leaves its field once kept.
        for (key, _) in &secrets {
            self.addons.fields.remove(&(id.to_string(), key.clone()));
        }
        self.save_settings();
        self.addons.checks.remove(id);
        self.addons.pages.retain(|k, _| k.0 != id);
        self.addons.page_at.retain(|k, _| k.0 != id);
        if secrets.is_empty() {
            self.toast(trf("{name}'s settings are saved", &[("name", &addon.manifest.name)]));
            return;
        }
        let mut st = self.addon_settings_mut(id).clone();
        let name = addon.manifest.name.clone();
        self.in_background(
            move || {
                for (k, v) in &secrets {
                    crate::addons::store_secret(&mut st, k, v)?;
                }
                Ok(st)
            },
            move |s: &mut App, r: Result<AddonSettings, String>| match r {
                Ok(st) => {
                    let mine = s.addon_settings_mut(&st.id);
                    mine.secrets = st.secrets;
                    mine.secret_values = st.secret_values;
                    s.save_settings();
                    s.toast(trf("{name}'s settings are saved", &[("name", &name)]));
                }
                Err(e) => s.toast(trf("Couldn't keep the secret: {e}", &[("e", &e)])),
            },
        );
    }

    /// Forgets a secret setting.
    pub fn clear_addon_secret(&mut self, id: &str, key: &str) {
        let mut st = self.addon_settings_mut(id).clone();
        let key = key.to_string();
        self.addons.checks.remove(id);
        self.in_background(
            move || crate::addons::store_secret(&mut st, &key, "").map(|_| st),
            |s: &mut App, r: Result<AddonSettings, String>| {
                if let Ok(st) = r {
                    let mine = s.addon_settings_mut(&st.id);
                    mine.secrets = st.secrets;
                    mine.secret_values = st.secret_values;
                    s.save_settings();
                }
            },
        );
    }

    /// Calls an add-on on a worker; `done` gets its answer here.
    fn call_addon(&mut self, id: &str, method: &str, params: Value, done: impl FnOnce(&mut App, Result<Value, String>) + Send + 'static) {
        let Some(addon) = self.addon(id) else {
            done(self, Err(tr("This add-on isn't installed.").into()));
            return;
        };
        let st = self.addon_settings(id).cloned().unwrap_or_else(|| AddonSettings { id: id.into(), ..Default::default() });
        let call = tonearm_addon::Call { method: method.into(), params, settings: Default::default(), locale: crate::i18n::language().into() };
        self.in_background(
            move || {
                let values = crate::addons::values(&addon.manifest, &st);
                let allowed = crate::addons::allowed(&addon.manifest, &values);
                crate::addons::runtime::call(&addon.module, addon.id(), allowed, &tonearm_addon::Call { settings: values, ..call })
            },
            done,
        );
    }

    /// The active search tab for `addon` and the current query (defaults to the first tab).
    pub fn addon_search_tab(&self, addon: &Addon) -> String {
        let Some(first) = addon.manifest.search_tabs.first() else {
            return String::new();
        };
        if let Some((asked, tab)) = self.addons.search_tabs.get(addon.id())
            && *asked == self.search_query
            && addon.manifest.search_tabs.iter().any(|t| t.id == *tab)
        {
            return tab.clone();
        }
        first.id.clone()
    }

    /// Switches an add-on's search tab and searches it if this query hasn't been searched on that tab yet.
    pub fn set_addon_search_tab(&mut self, id: &str, tab: String) {
        let q = self.search_query.clone();
        if q.is_empty() {
            return;
        }
        self.addons.search_tabs.insert(id.into(), (q.clone(), tab.clone()));
        let key = (id.to_string(), tab);
        if !self.addons.searches.get(&key).is_some_and(|(asked, _)| *asked == q) {
            self.addon_search(id);
        }
    }

    /// Leaves a drill-down view on an add-on's search tab.
    pub fn addon_drill_back(&mut self, id: &str, tab: &str) {
        self.addons.drill.remove(&(id.to_string(), tab.to_string()));
    }

    /// Searches an add-on for what's in the search field (on its active tab, if it has tabs).
    pub fn addon_search(&mut self, id: &str) {
        let q = self.search_query.clone();
        if q.is_empty() {
            return;
        }
        let tab = self.addon(id).map(|a| self.addon_search_tab(&a)).unwrap_or_default();
        let key = (id.to_string(), tab.clone());
        self.addons.drill.remove(&key);
        self.addons.searches.insert(key.clone(), (q.clone(), Load::Loading));
        let params = if tab.is_empty() { serde_json::json!({ "query": q }) } else { serde_json::json!({ "query": q, "tab": tab }) };
        self.call_addon(id, "search", params, move |s: &mut App, r| {
            // A newer search of this add-on tab wins.
            if !s.addons.searches.get(&key).is_some_and(|(asked, l)| *asked == q && matches!(l, Load::Loading)) {
                return;
            }
            let found = r.and_then(|v| serde_json::from_value::<SearchResults>(v).map_err(|e| trf("This add-on answered something unreadable: {e}", &[("e", &e)])));
            s.addons.searches.insert(key, (q, found.map_or_else(Load::Failed, Load::Ready)));
        });
    }

    /// One of an add-on's buttons on a result.
    pub fn addon_action(&mut self, id: &str, item: Item, action: String) {
        let k = (id.to_string(), item.id.clone(), action.clone());
        if self.addons.acts.get(&k) == Some(&Act::Busy) {
            return;
        }
        self.addons.acts.insert(k.clone(), Act::Busy);
        let name = self.addon(id).map(|a| a.manifest.name.clone()).unwrap_or_default();
        let tab = self.addon(id).map(|a| self.addon_search_tab(&a)).unwrap_or_default();
        let on_page = self.route == Route::Addon(id.to_string());
        let page_tab = self.addon(id).filter(|a| a.provides(provides::PAGE)).map(|a| self.addon_page_tab(&a));
        let q = self.search_query.clone();
        self.call_addon(id, "action", serde_json::json!({ "action": action, "item": item }), move |s: &mut App, r| {
            let done = r.and_then(|v| serde_json::from_value::<tonearm_addon::ActionResult>(v).map_err(|e| e.to_string()));
            match done {
                Ok(a) => {
                    if !a.message.is_empty() {
                        s.toast(a.message);
                    }
                    if let Some(results) = a.results {
                        s.addons.drill.insert((k.0.clone(), tab), (q, results));
                        s.addons.acts.remove(&k);
                    } else if on_page {
                        s.addons.acts.remove(&k);
                        s.addons.activity_at.remove(&k.0);
                        if let Some(pt) = page_tab.filter(|pt| pt != SETTINGS_TAB) {
                            s.addons.page_at.remove(&(k.0.clone(), pt.clone()));
                            s.addon_page(&k.0, &pt);
                        }
                    } else {
                        // What it's doing has changed: its page looks again at once.
                        s.addons.activity_at.remove(&k.0);
                        s.addons.acts.insert(k, Act::Done);
                    }
                }
                Err(e) => {
                    s.toast(trf("{name}: {e}", &[("name", &name), ("e", &e)]));
                    s.addons.acts.insert(k, Act::Failed);
                }
            }
        });
    }

    /// Active tab on `addon`'s own page (`SETTINGS_TAB` or a tab id from `manifest.page_tabs`).
    pub fn addon_page_tab(&self, addon: &Addon) -> String {
        if !addon.provides(provides::PAGE) {
            return SETTINGS_TAB.into();
        }
        if let Some(tab) = self.addons.page_tabs.get(addon.id())
            && (tab == SETTINGS_TAB || addon.manifest.page_tabs.iter().any(|t| t.id == *tab))
        {
            return tab.clone();
        }
        if !self.addon_enabled(addon.id()) {
            return SETTINGS_TAB.into();
        }
        addon.manifest.page_tabs.first().map(|t| t.id.clone()).unwrap_or_default()
    }

    /// Switches tab on an add-on's own page and loads it.
    pub fn set_addon_page_tab(&mut self, id: &str, tab: String) {
        self.addons.page_tabs.insert(id.into(), tab.clone());
        if tab != SETTINGS_TAB {
            self.addons.page_at.remove(&(id.into(), tab.clone()));
            self.addon_page(id, &tab);
        }
    }

    /// Loads (or refreshes) one tab of an add-on's page.
    pub fn addon_page(&mut self, id: &str, tab: &str) {
        let key = (id.to_string(), tab.to_string());
        if !self.addons.page_busy.insert(key.clone()) {
            return;
        }
        self.addons.pages.entry(key.clone()).or_insert(Load::Loading);
        self.call_addon(id, "page", serde_json::json!({ "tab": tab }), move |s: &mut App, r| {
            s.addons.page_busy.remove(&key);
            s.addons.page_at.insert(key.clone(), s.clock);
            match r.and_then(|v| serde_json::from_value::<Page>(v).map_err(|e| e.to_string())) {
                Ok(p) => {
                    s.addons.pages.insert(key, Load::Ready(p));
                }
                Err(e) => {
                    if !matches!(s.addons.pages.get(&key), Some(Load::Ready(_))) {
                        s.addons.pages.insert(key, Load::Failed(e));
                    }
                }
            }
        });
    }

    /// A text, multiline or secret field on an add-on's page form.
    pub fn addon_form_field(&mut self, id: &str, form: &str, key: &str, initial: &str, secret: bool) -> &mut TextEdit {
        self.addons.form_text.entry((id.into(), form.into(), key.into())).or_insert_with(|| {
            if secret { TextEdit::new(initial).secure() } else { TextEdit::new(initial) }
        })
    }

    pub fn set_addon_form_bool(&mut self, id: &str, form: &str, key: &str, value: bool) {
        self.addons.form_bool.insert((id.into(), form.into(), key.into()), value);
    }

    /// Submits a form or top-level page button (`form == ""`) to an add-on.
    pub fn addon_submit(&mut self, id: &str, form: String, action: String) {
        let k = (id.to_string(), form.clone(), action.clone());
        if self.addons.submits.get(&k) == Some(&Act::Busy) {
            return;
        }
        let page_tab = self.addon(id).map(|a| self.addon_page_tab(&a)).unwrap_or_default();
        let mut values = BTreeMap::new();
        if !form.is_empty()
            && let Some(Load::Ready(p)) = self.addons.pages.get(&(id.to_string(), page_tab.clone()))
            && let Some(f) = p.forms.iter().find(|f| f.id == form)
        {
            for field in &f.fields {
                let fk = (id.to_string(), form.clone(), field.key.clone());
                let v = match field.kind {
                    FieldKind::Switch => Value::Bool(self.addons.form_bool.get(&fk).copied().unwrap_or_else(|| field.value.as_bool().unwrap_or(false))),
                    FieldKind::Text | FieldKind::Multiline | FieldKind::Secret => {
                        let s = self.addons.form_text.get(&fk).map(|e| e.text.as_str()).unwrap_or_else(|| field.value.as_str().unwrap_or(""));
                        Value::String(s.to_string())
                    }
                };
                values.insert(field.key.clone(), v);
            }
        }
        self.addons.submits.insert(k.clone(), Act::Busy);
        let name = self.addon(id).map(|a| a.manifest.name.clone()).unwrap_or_default();
        self.call_addon(id, "submit", serde_json::json!({ "form": form, "action": action, "values": values }), move |s: &mut App, r| {
            s.addons.submits.remove(&k);
            let done = r.and_then(|v| serde_json::from_value::<tonearm_addon::ActionResult>(v).map_err(|e| e.to_string()));
            match done {
                Ok(a) => {
                    if !a.message.is_empty() {
                        s.toast(a.message);
                    }
                    if !k.1.is_empty() && !k.2.starts_with("test") {
                        s.addons.form_text.retain(|fk, _| !(fk.0 == k.0 && fk.1 == k.1));
                    }
                    s.addons.activity_at.remove(&k.0);
                    if page_tab != SETTINGS_TAB {
                        s.addons.page_at.remove(&(k.0.clone(), page_tab.clone()));
                        s.addon_page(&k.0, &page_tab);
                    }
                }
                Err(e) => s.toast(trf("{name}: {e}", &[("name", &name), ("e", &e)])),
            }
        });
    }

    fn addon_activity(&mut self, id: &str) {
        if !self.addons.activity_busy.insert(id.to_string()) {
            return;
        }
        self.addons.activity.entry(id.into()).or_insert(Load::Loading);
        let key = id.to_string();
        self.call_addon(id, "activity", Value::Null, move |s: &mut App, r| {
            s.addons.activity_busy.remove(&key);
            s.addons.activity_at.insert(key.clone(), s.clock);
            match r.and_then(|v| serde_json::from_value::<Activity>(v).map_err(|e| e.to_string())) {
                Ok(a) => {
                    s.addons.activity.insert(key, Load::Ready(a));
                }
                // One failed look keeps the last list showing.
                Err(e) => {
                    if !matches!(s.addons.activity.get(&key), Some(Load::Ready(_))) {
                        s.addons.activity.insert(key, Load::Failed(e));
                    }
                }
            }
        });
    }

    /// Checks an add-on's settings (that its server answers, that the token works).
    pub fn addon_check(&mut self, id: &str) {
        self.addons.checks.insert(id.into(), Load::Loading);
        let key = id.to_string();
        self.call_addon(id, "check", Value::Null, move |s: &mut App, r| {
            let r = r.and_then(|v| serde_json::from_value::<tonearm_addon::CheckResult>(v).map_err(|e| e.to_string()));
            s.addons.checks.insert(key, r.map_or_else(Load::Failed, |c| Load::Ready(c.message)));
        });
    }

    /// Opening an add-on's page: its active tab or activity, now.
    pub(super) fn open_addon_page(&mut self, id: &str) {
        self.addons.activity_at.remove(id);
        self.addons.page_at.retain(|k, _| k.0 != id);
    }

    /// From `poll`: refreshes the visible add-on page tab (when it asks to auto-refresh) or its
    /// legacy activity list. True when that started a look.
    pub(super) fn addons_poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Route::Addon(id) = &self.route else { return false };
        let id = id.clone();
        let Some(addon) = self.addon(&id) else { return false };
        if !self.addon_enabled(&id) {
            return false;
        }
        if addon.provides(provides::PAGE) {
            let tab = self.addon_page_tab(&addon);
            if tab == SETTINGS_TAB {
                return false;
            }
            let key = (id.clone(), tab.clone());
            if self.addons.page_busy.contains(&key) {
                return false;
            }
            match self.addons.pages.get(&key) {
                None => {
                    self.addon_page(&id, &tab);
                    return true;
                }
                Some(Load::Ready(p)) if p.refresh_secs > 0 => {
                    let due = self.addons.page_at.get(&key).map_or(now, |t| t + p.refresh_secs.max(3) as f64);
                    if now >= due {
                        self.addon_page(&id, &tab);
                        return true;
                    }
                    tx.wake_at(due);
                    return false;
                }
                Some(Load::Ready(_)) => {
                    // Refresh once on re-opening the page (when `page_at` was cleared).
                    if !self.addons.page_at.contains_key(&key) {
                        self.addon_page(&id, &tab);
                        return true;
                    }
                    return false;
                }
                _ => return false,
            }
        }
        if !addon.provides(provides::ACTIVITY) || self.addons.activity_busy.contains(&id) {
            return false;
        }
        let due = self.addons.activity_at.get(&id).map_or(now, |t| t + ACTIVITY_EVERY);
        if now >= due {
            self.addon_activity(&id);
            true
        } else {
            tx.wake_at(due);
            false
        }
    }
}
