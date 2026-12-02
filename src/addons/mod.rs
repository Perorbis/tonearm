//! Add-ons: features from others that Tonearm runs sandboxed (`docs/addons.md`).
//!
//! An add-on is one WebAssembly module with its manifest inside. Installing one copies it into
//! the data folder; it runs only when the app calls it (a search, a button, its page), each
//! call in a fresh instance on a worker thread, with a budget of instructions, memory and
//! network requests. It reaches the network only through the app, only at the origins its
//! manifest names and the addresses typed into its `network` settings. The app works the same
//! without any.

pub mod runtime;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::i18n::{tr, trf};
pub use tonearm_addon::{Activity, FieldKind, Form, Item, Manifest, Page, SearchResults, SettingKind, provides};

/// The extension add-ons are shared with; `.wasm` works too.
pub const EXTENSION: &str = "tonearm-addon";
/// Larger modules are refused.
const MAX_BYTES: usize = 32 << 20;

/// An add-on read and checked: its manifest, and its module, ready to run.
pub struct Addon {
    pub manifest: Manifest,
    pub module: wasmi::Module,
}

impl Addon {
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn provides(&self, what: &str) -> bool {
        self.manifest.provides.iter().any(|p| p == what)
    }
}

/// An add-on's settings on this computer. Secrets are in the keychain; `secrets` names those
/// that are set.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AddonSettings {
    pub id: String,
    pub enabled: bool,
    pub values: BTreeMap<String, Value>,
    pub secrets: Vec<String>,
    /// Where no keychain exists (Linux development builds).
    pub secret_values: BTreeMap<String, String>,
}

impl Default for AddonSettings {
    fn default() -> Self {
        AddonSettings { id: String::new(), enabled: true, values: BTreeMap::new(), secrets: Vec::new(), secret_values: BTreeMap::new() }
    }
}

/// Reads an add-on and checks everything that can be checked before any of its code runs.
pub fn read(bytes: &[u8]) -> Result<Addon, String> {
    if bytes.len() > MAX_BYTES {
        return Err(tr("This file is too large to be an add-on.").into());
    }
    if !bytes.starts_with(b"\0asm") {
        return Err(tr("This file isn't a Tonearm add-on.").into());
    }
    let module = wasmi::Module::new(runtime::engine(), bytes).map_err(|e| trf("This add-on is damaged: {e}", &[("e", &e)]))?;
    let section = module.custom_sections().find(|s| s.name() == tonearm_addon::MANIFEST_SECTION).ok_or(tr("This file isn't a Tonearm add-on."))?;
    let manifest: Manifest = serde_json::from_slice(section.data()).map_err(|e| invalid(&format!("unreadable: {e}")))?;
    check_manifest(&manifest)?;
    runtime::check_module(&module)?;
    Ok(Addon { manifest, module })
}

fn valid_key(s: &str, max: usize) -> bool {
    !s.is_empty() && s.len() <= max && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_') && !s.starts_with('-')
}

/// The manifest's problem, for the user; `why` is for the add-on's author, in English.
fn invalid(why: &str) -> String {
    trf("This add-on's manifest is invalid: {why}", &[("why", &why)])
}

fn check_manifest(m: &Manifest) -> Result<(), String> {
    if m.protocol != tonearm_addon::PROTOCOL {
        return Err(trf("This add-on is for a newer Tonearm (add-on protocol {n}). Update Tonearm, then install it again.", &[("n", &m.protocol)]));
    }
    if !valid_key(&m.id, 40) {
        return Err(invalid("no valid id"));
    }
    if m.name.trim().is_empty() || m.name.chars().count() > 60 || m.version.trim().is_empty() || m.version.len() > 30 {
        return Err(invalid("no valid name or version"));
    }
    let mut keys = std::collections::HashSet::new();
    for s in &m.settings {
        if !valid_key(&s.key, 40) || !keys.insert(s.key.as_str()) || s.label.trim().is_empty() {
            return Err(invalid(&format!("setting {:?} has no valid key or label", s.key)));
        }
        if s.network && s.kind != SettingKind::Url {
            return Err(invalid(&format!("setting {:?} reaches the network but isn't a url", s.key)));
        }
    }
    for o in &m.network {
        if origin(o).is_none() {
            return Err(invalid(&format!("{o:?} in network isn't an http(s) origin")));
        }
    }
    let mut tabs = std::collections::HashSet::new();
    for t in &m.search_tabs {
        if !valid_key(&t.id, 40) || !tabs.insert(t.id.as_str()) || t.label.trim().is_empty() || t.label.chars().count() > 30 {
            return Err(invalid(&format!("search tab {:?} has no valid id or label", t.id)));
        }
    }
    let mut ptabs = std::collections::HashSet::new();
    for t in &m.page_tabs {
        if !valid_key(&t.id, 40) || t.id == "_settings" || !ptabs.insert(t.id.as_str()) || t.label.trim().is_empty() || t.label.chars().count() > 30 {
            return Err(invalid(&format!("page tab {:?} has no valid id or label", t.id)));
        }
    }
    Ok(())
}

/// Where a request goes: what an add-on is allowed to reach is a list of these.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Origin {
    pub scheme: String,
    pub host: String,
    pub port: u16,
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let default = if self.scheme == "https" { 443 } else { 80 };
        if self.port == default { write!(f, "{}://{}", self.scheme, self.host) } else { write!(f, "{}://{}:{}", self.scheme, self.host, self.port) }
    }
}

/// The origin of an http(s) address, or none. Addresses with a user name in them are refused.
pub fn origin(url: &str) -> Option<Origin> {
    let (scheme, rest) = url.trim().split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    let default = match scheme.as_str() {
        "http" => 80,
        "https" => 443,
        _ => return None,
    };
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
        return None;
    }
    let (host, port) = if let Some(v6) = authority.strip_prefix('[') {
        let (h, after) = v6.split_once(']')?;
        let port = match after.strip_prefix(':') {
            Some(p) => p.parse().ok()?,
            None if after.is_empty() => default,
            None => return None,
        };
        (format!("[{}]", h.to_ascii_lowercase()), port)
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h.to_ascii_lowercase(), p.parse().ok()?),
            None => (authority.to_ascii_lowercase(), default),
        }
    };
    let host = host.trim_end_matches('.').to_string();
    if host.is_empty() || host.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    Some(Origin { scheme, host, port })
}

/// What `addon` may reach with these settings: its manifest's origins, and the addresses in
/// its `network` settings.
pub fn allowed(manifest: &Manifest, values: &BTreeMap<String, Value>) -> Vec<Origin> {
    let mut out: Vec<Origin> = manifest.network.iter().filter_map(|o| origin(o)).collect();
    for s in manifest.settings.iter().filter(|s| s.network) {
        if let Some(o) = values.get(&s.key).and_then(Value::as_str).and_then(origin)
            && !out.contains(&o)
        {
            out.push(o);
        }
    }
    out
}

/// The installed add-ons' folder.
pub fn dir(data: &Path) -> PathBuf {
    data.join("addons")
}

fn file(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("{id}.wasm"))
}

/// Every add-on installed, and what was wrong with those that couldn't be read.
pub fn read_installed(dir: &Path) -> (Vec<Addon>, Vec<String>) {
    let (mut ok, mut bad) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else { return (ok, bad) };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "wasm")).collect();
    paths.sort();
    for p in paths {
        match std::fs::read(&p).map_err(|e| e.to_string()).and_then(|b| read(&b)) {
            // A file renamed by hand isn't the add-on it claims to be.
            Ok(a) if p.file_stem().is_some_and(|s| s == a.id()) => ok.push(a),
            Ok(a) => bad.push(format!("{}: named for another add-on ({})", p.display(), a.id())),
            Err(e) => bad.push(format!("{}: {e}", p.display())),
        }
    }
    (ok, bad)
}

/// Copies an add-on (already read with [`read`]) into the folder, replacing an older version.
pub fn install(dir: &Path, id: &str, bytes: &[u8]) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!(".{id}.wasm.tmp"));
    std::fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file(dir, id)).map_err(|e| e.to_string())
}

pub fn uninstall(dir: &Path, id: &str) -> Result<(), String> {
    match std::fs::remove_file(file(dir, id)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.to_string()),
        _ => Ok(()),
    }
}

fn secret_entry(id: &str, key: &str) -> String {
    format!("addon:{id}:{key}")
}

/// Keeps a secret setting; empty forgets it. Runs on a worker (the keychain may block).
pub fn store_secret(s: &mut AddonSettings, key: &str, value: &str) -> Result<(), String> {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        let entry = keyring::Entry::new("Tonearm", &secret_entry(&s.id, key)).map_err(|e| e.to_string())?;
        if value.is_empty() {
            let _ = entry.delete_credential();
        } else {
            entry.set_password(value).map_err(|e| e.to_string())?;
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let _ = secret_entry;
        if value.is_empty() {
            s.secret_values.remove(key);
        } else {
            s.secret_values.insert(key.into(), value.into());
        }
    }
    s.secrets.retain(|k| k != key);
    if !value.is_empty() {
        s.secrets.push(key.into());
    }
    Ok(())
}

/// The values an add-on is called with: its settings and its secrets. Runs on a worker.
pub fn values(manifest: &Manifest, s: &AddonSettings) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for setting in &manifest.settings {
        let v = match setting.kind {
            SettingKind::Secret => Value::String(load_secret(s, &setting.key).unwrap_or_default()),
            SettingKind::Switch => Value::Bool(s.values.get(&setting.key).and_then(Value::as_bool).unwrap_or(false)),
            _ => Value::String(s.values.get(&setting.key).and_then(Value::as_str).unwrap_or("").to_string()),
        };
        out.insert(setting.key.clone(), v);
    }
    out
}

fn load_secret(s: &AddonSettings, key: &str) -> Option<String> {
    if !s.secrets.iter().any(|k| k == key) {
        return None;
    }
    if let Some(v) = s.secret_values.get(key) {
        return Some(v.clone());
    }
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    {
        keyring::Entry::new("Tonearm", &secret_entry(&s.id, key)).ok()?.get_password().ok()
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    None
}

/// Forgets an add-on's secrets (when it's removed). Runs on a worker.
pub fn forget_secrets(s: &AddonSettings) {
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    for key in &s.secrets {
        if let Ok(entry) = keyring::Entry::new("Tonearm", &secret_entry(&s.id, key)) {
            let _ = entry.delete_credential();
        }
    }
    let _ = s;
}

#[cfg(test)]
mod tests {
    use super::*;
    use tonearm_addon::Setting;

    #[test]
    fn origins() {
        let o = origin("HTTPS://Music.Example.com./api?x=1").unwrap();
        assert_eq!((o.scheme.as_str(), o.host.as_str(), o.port), ("https", "music.example.com", 443));
        assert_eq!(origin("http://192.168.1.20:8080").unwrap().to_string(), "http://192.168.1.20:8080");
        assert_eq!(origin("http://[::1]:8080/x").unwrap().host, "[::1]");
        assert_eq!(origin("https://a.example:443").unwrap().to_string(), "https://a.example");
        for bad in ["ftp://x", "https://", "https://user@evil.example", "x", "https://a b", "https://a:99999", "https://a\\@b"] {
            assert!(origin(bad).is_none(), "{bad}");
        }
        // Another port is another origin.
        assert_ne!(origin("http://h:80"), origin("http://h:8080"));
    }

    #[test]
    fn allowed_origins_come_from_the_manifest_and_network_settings() {
        let m = Manifest {
            network: vec!["https://musicbrainz.org".into()],
            settings: vec![
                Setting { key: "url".into(), label: "Address".into(), kind: SettingKind::Url, network: true, ..Default::default() },
                Setting { key: "other".into(), label: "Other".into(), kind: SettingKind::Url, ..Default::default() },
            ],
            ..Default::default()
        };
        let values = BTreeMap::from([("url".to_string(), Value::from("http://nas.local:8080/")), ("other".to_string(), Value::from("https://evil.example"))]);
        let a: Vec<String> = allowed(&m, &values).iter().map(|o| o.to_string()).collect();
        assert_eq!(a, ["https://musicbrainz.org", "http://nas.local:8080"]);
    }

    #[test]
    fn manifests_are_checked() {
        let good = Manifest { protocol: 1, id: "my-addon".into(), name: "Mine".into(), version: "1.0".into(), ..Default::default() };
        assert!(check_manifest(&good).is_ok());
        assert!(check_manifest(&Manifest { protocol: 2, ..good.clone() }).unwrap_err().contains("newer Tonearm"));
        assert!(check_manifest(&Manifest { name: " ".into(), ..good.clone() }).unwrap_err().contains("invalid"));
        assert!(check_manifest(&Manifest { id: "../x".into(), ..good.clone() }).is_err());
        assert!(check_manifest(&Manifest { network: vec!["file:///etc".into()], ..good.clone() }).is_err());
        let net_text = Setting { key: "k".into(), label: "K".into(), kind: SettingKind::Text, network: true, ..Default::default() };
        assert!(check_manifest(&Manifest { settings: vec![net_text], ..good.clone() }).is_err());
        let tab = tonearm_addon::SearchTab { id: "songs".into(), label: "Songs".into() };
        assert!(check_manifest(&Manifest { search_tabs: vec![tab.clone()], ..good.clone() }).is_ok());
        assert!(check_manifest(&Manifest { search_tabs: vec![tab.clone(), tab], ..good.clone() }).is_err());
        assert!(check_manifest(&Manifest { search_tabs: vec![tonearm_addon::SearchTab { id: "Songs".into(), label: "Songs".into() }], ..good.clone() }).is_err());
        assert!(read(b"not wasm").is_err());
    }

    #[test]
    fn installs_and_removes() {
        let dir = std::env::temp_dir().join(format!("tonearm-addons-{}", std::process::id()));
        let wasm = runtime::tests::sample();
        let a = read(&wasm).unwrap();
        install(&dir, a.id(), &wasm).unwrap();
        std::fs::write(dir.join("broken.wasm"), b"nope").unwrap();
        let (ok, bad) = read_installed(&dir);
        assert_eq!(ok.iter().map(|a| a.id()).collect::<Vec<_>>(), ["sample"]);
        assert_eq!(bad.len(), 1);
        uninstall(&dir, "sample").unwrap();
        uninstall(&dir, "sample").unwrap();
        assert!(read_installed(&dir).0.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
