//! Add-ons in the app: installing one (after the user has seen what it may do), its settings,
//! and calling it: from the search page, from its buttons, and for its page's activity.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use rune::{FileDialogOptions, TextEdit, Tx};
use serde_json::Value;

use super::{App, Load, Route};
use crate::addons::{Activity, Addon, AddonSettings, Item, SearchResults, SettingKind, provides};
use crate::i18n::{tr, trf};

/// Seconds between looks at an add-on's activity while its page shows.
const ACTIVITY_EVERY: f64 = 5.0;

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
    /// Each add-on's search: the query it was for, and its answer.
    pub searches: HashMap<String, (String, Load<SearchResults>)>,
    /// By add-on, item and action.
    pub acts: HashMap<(String, String, String), Act>,
    pub activity: HashMap<String, Load<Activity>>,
    activity_busy: HashSet<String>,
    activity_at: HashMap<String, f64>,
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
            acts: HashMap::new(),
            activity: HashMap::new(),
            activity_busy: HashSet::new(),
            activity_at: HashMap::new(),
            checks: HashMap::new(),
            drop_hover: false,
        }
    }

    fn forget(&mut self, id: &str) {
        self.searches.remove(id);
        self.activity.remove(id);
        self.activity_at.remove(id);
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

    /// Searches an add-on for what's in the search field.
    pub fn addon_search(&mut self, id: &str) {
        let q = self.search_query.clone();
        if q.is_empty() {
            return;
        }
        self.addons.searches.insert(id.into(), (q.clone(), Load::Loading));
        let key = id.to_string();
        self.call_addon(id, "search", serde_json::json!({ "query": q }), move |s: &mut App, r| {
            // A newer search of this add-on wins.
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
        self.call_addon(id, "action", serde_json::json!({ "action": action, "item": item }), move |s: &mut App, r| {
            let done = r.and_then(|v| serde_json::from_value::<tonearm_addon::ActionResult>(v).map_err(|e| e.to_string()));
            match done {
                Ok(a) => {
                    if !a.message.is_empty() {
                        s.toast(a.message);
                    }
                    // What it's doing has changed: its page looks again at once.
                    s.addons.activity_at.remove(&k.0);
                    s.addons.acts.insert(k, Act::Done);
                }
                Err(e) => {
                    s.toast(trf("{name}: {e}", &[("name", &name), ("e", &e)]));
                    s.addons.acts.insert(k, Act::Failed);
                }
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

    /// Opening an add-on's page: its activity, now.
    pub(super) fn open_addon_page(&mut self, id: &str) {
        self.addons.activity_at.remove(id);
    }

    /// From `poll`: the activity of the add-on whose page shows, every few seconds. True when
    /// that changed what shows (a look started, or answered at once).
    pub(super) fn addons_poll(&mut self, now: f64, tx: &mut Tx) -> bool {
        let Route::Addon(id) = &self.route else { return false };
        let id = id.clone();
        let Some(addon) = self.addon(&id) else { return false };
        if !addon.provides(provides::ACTIVITY) || !self.addon_enabled(&id) || self.addons.activity_busy.contains(&id) {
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
