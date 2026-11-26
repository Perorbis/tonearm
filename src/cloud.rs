//! Talking to a Tonearm Sync server, and the premium features that need an account there:
//! settings that follow you to every computer, recaps, remote control and listening together.
//! The statistics themselves are `crate::stats_sync`. Every call here runs on a worker thread.
//!
//! The API is `docs/sync-api.md`. An account has *features* (`stats`, `settings`, `recaps`,
//! `remote`, `together`); the app offers only what the account has.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::{Settings, SyncSettings};

pub const STATS: &str = "stats";
pub const SETTINGS: &str = "settings";
pub const RECAPS: &str = "recaps";
pub const REMOTE: &str = "remote";
pub const TOGETHER: &str = "together";

/// Seconds a long poll waits on the server (it answers sooner when something happens).
pub const WAIT: u64 = 25;

pub enum Error {
    /// 409, with the server's answer.
    Conflict(String),
    /// 404.
    NotFound,
    Other(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Conflict(_) => f.write_str("the sync server's copy is out of step"),
            Error::NotFound => f.write_str("the sync server doesn't have that"),
            Error::Other(e) => f.write_str(e),
        }
    }
}

impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

#[derive(Clone)]
pub struct Api {
    agent: ureq::Agent,
    url: String,
    auth: String,
}

impl Api {
    pub fn new(url: &str, token: &str) -> Api {
        // Long enough for a long poll and a little more.
        Api { agent: crate::subsonic::agent(Duration::from_secs(WAIT + 15)), url: crate::stats_sync::normalize_url(url), auth: format!("Bearer {}", token.trim()) }
    }

    pub fn get<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, String> {
        self.get_or(path).map_err(String::from)
    }

    /// Like [`Api::get`], keeping a 404 apart.
    pub fn get_or<T: for<'de> Deserialize<'de>>(&self, path: &str) -> Result<T, Error> {
        let resp = self.agent.get(format!("{}{path}", self.url)).header("Authorization", &self.auth).call().map_err(|e| Error::Other(e.to_string()))?;
        answer(resp)
    }

    pub fn post<B: Serialize, T: for<'de> Deserialize<'de>>(&self, path: &str, body: &B) -> Result<T, Error> {
        self.send("POST", path, body)
    }

    pub fn put<B: Serialize, T: for<'de> Deserialize<'de>>(&self, path: &str, body: &B) -> Result<T, Error> {
        self.send("PUT", path, body)
    }

    fn send<B: Serialize, T: for<'de> Deserialize<'de>>(&self, method: &str, path: &str, body: &B) -> Result<T, Error> {
        let json = serde_json::to_vec(body).map_err(|e| Error::Other(e.to_string()))?;
        let url = format!("{}{path}", self.url);
        let req = if method == "PUT" { self.agent.put(url) } else { self.agent.post(url) };
        let resp = req.header("Authorization", &self.auth).header("Content-Type", "application/json").send(&json[..]).map_err(|e| Error::Other(e.to_string()))?;
        answer(resp)
    }

    pub fn delete(&self, path: &str) -> Result<(), String> {
        let resp = self.agent.delete(format!("{}{path}", self.url)).header("Authorization", &self.auth).call().map_err(|e| e.to_string())?;
        match resp.status().as_u16() {
            200..=299 | 404 => Ok(()),
            s => Err(status_text(s, "")),
        }
    }
}

fn status_text(status: u16, body: &str) -> String {
    match status {
        401 => "the sync server doesn't know this token".into(),
        403 if body.contains("\"feature\"") => "your Tonearm Sync plan doesn't include this".into(),
        403 => "the sync server doesn't allow this".into(),
        404 => "that address isn't a Tonearm Sync server".into(),
        413 => "the sync server took too much at once".into(),
        429 => "the sync server asks to wait a while".into(),
        s => format!("the sync server answered {s}"),
    }
}

fn answer<T: for<'de> Deserialize<'de>>(mut resp: ureq::http::Response<ureq::Body>) -> Result<T, Error> {
    let status = resp.status().as_u16();
    let body = resp.body_mut().with_config().limit(64 << 20).read_to_string().map_err(|e| Error::Other(e.to_string()))?;
    match status {
        // 204 and empty answers read as an empty object.
        200..=299 => serde_json::from_str(if body.trim().is_empty() { "{}" } else { &body }).map_err(|e| Error::Other(format!("unexpected answer from the sync server: {e}"))),
        409 => Err(Error::Conflict(body)),
        404 => Err(Error::NotFound),
        s => Err(Error::Other(status_text(s, &body))),
    }
}

/// Who a token belongs to, and what the account may use.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Me {
    pub account: String,
    #[serde(default)]
    pub features: Vec<String>,
}

pub fn me(url: &str, token: &str) -> Result<Me, String> {
    Api::new(url, token).get("/v1/me")
}

static CACHE: Mutex<Option<(String, String)>> = Mutex::new(None);

/// The token for `sync`'s server, read from the keychain once per run.
pub fn token(sync: &SyncSettings) -> Result<String, String> {
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((url, token)) = cache.as_ref()
        && *url == sync.url
    {
        return Ok(token.clone());
    }
    let token = crate::config::load_sync_token(sync).ok_or_else(|| crate::i18n::tr("Tonearm Sync's token is missing: connect again in Settings.").to_string())?;
    *cache = Some((sync.url.clone(), token.clone()));
    Ok(token)
}

/// Forgets the token read (sync turned off).
pub fn forget_token() {
    *CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// An [`Api`] for `sync`'s server, as its account.
pub fn api(sync: &SyncSettings) -> Result<Api, String> {
    Ok(Api::new(&sync.url, &token(sync)?))
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

// Settings that follow you: one entry per setting, the newest change wins.

/// The settings that follow you, by their names in the settings file. What belongs to one
/// computer stays there: the output device, exclusive mode, memory, streaming quality, downloads,
/// the window, updates and the accounts.
pub const SYNCED: &[&str] = &["theme", "accent_from_art", "language", "replay_gain", "crossfade", "scrobble", "sync_queue", "eq", "shortcuts", "sidebar_hidden", "sidebar_order", "lrclib", "playlist_sort"];
/// Playlist folders go per server account: `folders:<tag>`.
const FOLDERS: &str = "folders:";

/// The synced settings' values now.
pub fn extract(settings: &Settings) -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    let Ok(Value::Object(all)) = serde_json::to_value(settings) else { return out };
    for k in SYNCED {
        if let Some(v) = all.get(*k) {
            out.insert(k.to_string(), v.clone());
        }
    }
    for (tag, folders) in &settings.playlist_folders {
        if let Ok(v) = serde_json::to_value(folders) {
            out.insert(format!("{FOLDERS}{tag}"), v);
        }
    }
    out
}

/// Puts `values` into `settings`; a value that doesn't fit this version's settings is left out.
/// Says whether anything changed.
pub fn apply(settings: &mut Settings, values: &BTreeMap<String, Value>) -> bool {
    let Ok(Value::Object(mut all)) = serde_json::to_value(&*settings) else { return false };
    let mut changed = false;
    for (k, v) in values {
        if let Some(tag) = k.strip_prefix(FOLDERS) {
            if let Ok(f) = serde_json::from_value(v.clone())
                && settings.playlist_folders.get(tag) != Some(&f)
            {
                settings.playlist_folders.insert(tag.to_string(), f);
                changed = true;
            }
        } else if SYNCED.contains(&k.as_str()) && all.get(k) != Some(v) {
            let before = all.insert(k.clone(), v.clone());
            // Only when the whole still reads as settings.
            match serde_json::from_value::<Settings>(Value::Object(all.clone())) {
                Ok(_) => changed = true,
                Err(_) => {
                    match before {
                        Some(b) => all.insert(k.clone(), b),
                        None => all.remove(k),
                    };
                }
            }
        }
    }
    if changed {
        let folders = std::mem::take(&mut settings.playlist_folders);
        if let Ok(mut s) = serde_json::from_value::<Settings>(Value::Object(all)) {
            s.playlist_folders = folders;
            *settings = s;
        } else {
            settings.playlist_folders = folders;
        }
    }
    changed
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub value: Value,
    /// When it was set, milliseconds since the epoch.
    pub at: u64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub device: String,
}

/// What the last settings sync left: each synced setting's value and when it was set. A setting
/// whose value differs from it now was changed here since.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SettingsState {
    /// The server these are from.
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub keys: BTreeMap<String, Entry>,
}

pub fn state_file(config: &Path) -> PathBuf {
    config.join("settings-sync.json")
}

pub fn load_state(file: &Path) -> SettingsState {
    std::fs::read(file).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_state(file: &Path, st: &SettingsState) {
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_vec(st) {
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, file);
        }
    }
}

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    keys: BTreeMap<String, Entry>,
}

/// One settings sync: what changed here goes out (as of `now`), and the values to take in come
/// back. On the first sync with a server, the server's values win wherever it has one, so a new
/// computer takes your settings instead of overwriting them with its defaults.
pub fn sync_settings(api: &Api, device: &str, url: &str, local: &BTreeMap<String, Value>, state: &mut SettingsState, now: u64) -> Result<BTreeMap<String, Value>, String> {
    if state.url != url {
        *state = SettingsState { url: url.to_string(), keys: BTreeMap::new() };
    }
    let first = state.keys.is_empty();
    let mut out: BTreeMap<String, Entry> = BTreeMap::new();
    for (k, v) in local {
        if state.keys.get(k).is_none_or(|e| e.value != *v) {
            out.insert(k.clone(), Entry { value: v.clone(), at: if first { 0 } else { now }, device: String::new() });
        }
    }
    let doc: Doc = if out.is_empty() {
        api.get("/v1/settings")?
    } else {
        #[derive(Serialize)]
        struct Push<'a> {
            device: &'a str,
            keys: &'a BTreeMap<String, Entry>,
        }
        api.post("/v1/settings", &Push { device, keys: &out })?
    };
    let mut take = BTreeMap::new();
    for (k, e) in &doc.keys {
        if local.get(k) != Some(&e.value) && !e.value.is_null() {
            take.insert(k.clone(), e.value.clone());
        }
    }
    state.keys = doc.keys;
    Ok(take)
}

// Recaps: the server writes them for each week, month or year that ended.

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RecapSettings {
    #[serde(default)]
    pub weekly: bool,
    #[serde(default)]
    pub monthly: bool,
    #[serde(default)]
    pub yearly: bool,
    #[serde(default)]
    pub email: Option<String>,
    #[serde(default)]
    pub utc_offset_minutes: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Recap {
    pub id: String,
    #[serde(default)]
    pub library: String,
    /// "week", "month" or "year".
    pub kind: String,
    pub start: i64,
    pub end: i64,
    #[serde(default)]
    pub secs: u64,
    #[serde(default)]
    pub plays: u64,
}

pub fn recap_settings(api: &Api) -> Result<RecapSettings, String> {
    api.get("/v1/recaps/settings")
}

pub fn set_recap_settings(api: &Api, s: &RecapSettings) -> Result<RecapSettings, String> {
    api.put("/v1/recaps/settings", s).map_err(String::from)
}

pub fn recaps(api: &Api, library: &str) -> Result<Vec<Recap>, String> {
    #[derive(Deserialize)]
    struct List {
        recaps: Vec<Recap>,
    }
    let l: List = api.get(&format!("/v1/recaps?library={library}"))?;
    Ok(l.recaps)
}

/// A public link to a recap, for sharing.
pub fn share_recap(api: &Api, id: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Shared {
        url: String,
    }
    let s: Shared = api.post(&format!("/v1/recaps/{id}/share"), &serde_json::json!({}))?;
    Ok(s.url)
}

// Remote control: this computer tells the server what plays, and takes commands from it.

/// What plays here, as a remote shows it.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RemoteState {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub volume: f32,
    pub song: Option<RemoteSong>,
    pub queue: Vec<RemoteSong>,
    pub index: Option<usize>,
    /// When it was sampled, milliseconds since the epoch.
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct RemoteSong {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub album: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Command {
    pub id: u64,
    pub command: String,
    #[serde(default)]
    pub value: Option<f64>,
}

pub fn publish_state(api: &Api, device: &str, name: &str, state: &RemoteState) -> Result<(), String> {
    let _: Value = api.put(&format!("/v1/remote/players/{device}"), &serde_json::json!({ "name": name, "state": state }))?;
    Ok(())
}

/// Waits up to [`WAIT`] seconds for commands after `after`.
pub fn commands(api: &Api, device: &str, after: u64) -> Result<Vec<Command>, Error> {
    #[derive(Deserialize)]
    struct List {
        commands: Vec<Command>,
    }
    let l: List = api.get_or(&format!("/v1/remote/players/{device}/commands?after={after}&wait={WAIT}"))?;
    Ok(l.commands)
}

pub fn leave_remote(api: &Api, device: &str) -> Result<(), String> {
    api.delete(&format!("/v1/remote/players/{device}"))
}

// Listening together: one computer leads, the others follow what it plays.

/// What the one leading plays, as it sends it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TogetherState {
    pub song: Option<TogetherSong>,
    pub position: f64,
    pub playing: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TogetherSong {
    pub id: String,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub album: String,
    #[serde(default)]
    pub duration: u32,
    /// The library it's from (the leader's account tag): the same library plays it by its id.
    #[serde(default)]
    pub library: String,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Member {
    pub name: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub host: bool,
}

/// A long poll's answer.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub rev: u64,
    #[serde(default)]
    pub state: Option<TogetherState>,
    /// When the state was set (none before the first), and the server's clock now (milliseconds).
    #[serde(default)]
    pub at: Option<u64>,
    #[serde(default)]
    pub now: u64,
    #[serde(default)]
    pub members: Vec<Member>,
    #[serde(default)]
    pub ended: bool,
}

impl Session {
    /// Where the leader is now: the position it sent, plus the time since, while it plays.
    pub fn position_now(&self) -> f64 {
        let Some(st) = &self.state else { return 0.0 };
        let at = self.at.unwrap_or(self.now);
        if st.playing { st.position + self.now.saturating_sub(at) as f64 / 1000.0 } else { st.position }
    }
}

/// "abcdef", "ABC-DEF" as "ABC-DEF".
pub fn format_code(code: &str) -> String {
    let c: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect();
    if c.len() == 6 { format!("{}-{}", &c[..3], &c[3..]) } else { c }
}

/// Starts a session this computer leads: its code.
pub fn start_together(api: &Api, name: &str, device: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Started {
        code: String,
    }
    let s: Started = api.post("/v1/together", &serde_json::json!({ "name": name, "device": device }))?;
    Ok(format_code(&s.code))
}

/// Joins `code`: the one leading.
pub fn join_together(api: &Api, code: &str, name: &str, device: &str) -> Result<String, String> {
    #[derive(Deserialize)]
    struct Joined {
        host: String,
    }
    match api.post::<_, Joined>(&format!("/v1/together/{}/join", format_code(code)), &serde_json::json!({ "name": name, "device": device })) {
        Ok(j) => Ok(j.host),
        Err(Error::NotFound) => Err(crate::i18n::tr("There's no session with that code.").into()),
        Err(e) => Err(e.to_string()),
    }
}

pub fn send_together(api: &Api, code: &str, device: &str, state: &TogetherState) -> Result<(), String> {
    let _: Value = api.put(&format!("/v1/together/{code}/state?device={device}"), &serde_json::json!({ "state": state }))?;
    Ok(())
}

/// Waits up to [`WAIT`] seconds for a state after `after`.
pub fn poll_together(api: &Api, code: &str, device: &str, after: u64) -> Result<Session, Error> {
    api.get_or(&format!("/v1/together/{code}/state?device={device}&after={after}&wait={WAIT}"))
}

/// Leaves the session, or ends it for everyone when this computer leads.
pub fn leave_together(api: &Api, code: &str, device: &str, host: bool) -> Result<(), String> {
    if host { api.delete(&format!("/v1/together/{code}?device={device}")) } else { api.delete(&format!("/v1/together/{code}/members/{device}")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_that_follow_you() {
        let mut a = Settings { crossfade: 6, language: "de".into(), ..Default::default() };
        a.playlist_folders.insert("t1".into(), vec![crate::config::PlaylistFolder { id: "f".into(), name: "Jazz".into(), ..Default::default() }]);
        let values = extract(&a);
        assert!(values.contains_key("crossfade") && values.contains_key("folders:t1"));
        assert!(!values.contains_key("device") && !values.contains_key("accounts") && !values.contains_key("stats_sync"), "what belongs to one computer stays there");

        let mut b = Settings { volume: 0.3, ..Default::default() };
        assert!(apply(&mut b, &values));
        assert_eq!((b.crossfade, b.language.as_str(), b.volume), (6, "de", 0.3));
        assert_eq!(b.playlist_folders["t1"][0].name, "Jazz");
        assert!(!apply(&mut b, &values), "nothing new the second time");

        // A value from a newer or older version that doesn't fit is left out.
        let mut odd = BTreeMap::new();
        odd.insert("crossfade".to_string(), Value::String("lots".into()));
        odd.insert("theme".to_string(), serde_json::json!("Dark"));
        assert!(apply(&mut b, &odd));
        assert_eq!((b.crossfade, b.theme), (6, crate::config::ThemePref::Dark));
    }

    /// Every premium call against a real Tonearm Sync server: TONEARM_SYNC_TEST_URL
    /// and TONEARM_SYNC_TEST_TOKEN, otherwise it skips.
    #[test]
    fn live_premium() {
        let (Ok(url), Ok(token)) = (std::env::var("TONEARM_SYNC_TEST_URL"), std::env::var("TONEARM_SYNC_TEST_TOKEN")) else { return };
        let api = Api::new(&url, &token);
        let m = me(&url, &token).unwrap();
        for f in [STATS, SETTINGS, RECAPS, REMOTE, TOGETHER] {
            assert!(m.features.iter().any(|x| x == f), "{f} in {:?}", m.features);
        }
        let run = crate::stats_sync::random_id();

        // Settings: a new computer takes what's there; a later change goes everywhere.
        let key = format!("folders:{run}");
        let (mut a_state, mut b_state) = (SettingsState::default(), SettingsState::default());
        let mut a = BTreeMap::new();
        a.insert(key.clone(), serde_json::json!([{"id": "f", "name": "Jazz"}]));
        assert!(sync_settings(&api, "aaaa", &url, &a, &mut a_state, now_ms()).unwrap().get(&key).is_none());
        let mut b = BTreeMap::new();
        b.insert(key.clone(), serde_json::json!([]));
        let took = sync_settings(&api, "bbbb", &url, &b, &mut b_state, now_ms()).unwrap();
        assert_eq!(took[&key][0]["name"], "Jazz", "the first sync takes the server's value");
        b.insert(key.clone(), serde_json::json!([{"id": "f", "name": "Jazz & Soul"}]));
        assert!(sync_settings(&api, "bbbb", &url, &b, &mut b_state, now_ms()).unwrap().get(&key).is_none());
        let took = sync_settings(&api, "aaaa", &url, &a, &mut a_state, now_ms()).unwrap();
        assert_eq!(took[&key][0]["name"], "Jazz & Soul");

        // Recaps: the switches keep what's set.
        let before = recap_settings(&api).unwrap();
        let want = RecapSettings { weekly: true, monthly: false, yearly: true, email: None, utc_offset_minutes: 60 };
        assert_eq!(set_recap_settings(&api, &want).unwrap(), want);
        set_recap_settings(&api, &before).unwrap();
        recaps(&api, "nolib").unwrap();

        // Remote: what plays goes up, a command comes down.
        let dev = format!("r{run}");
        let st = RemoteState { playing: true, position: 12.0, duration: 200.0, volume: 0.5, song: Some(RemoteSong { title: "T".into(), artist: "A".into(), ..Default::default() }), at: now_ms(), ..Default::default() };
        publish_state(&api, &dev, "Test", &st).unwrap();
        let _: Value = api.post(&format!("/v1/remote/players/{dev}/commands"), &serde_json::json!({"command": "seek", "value": 42})).unwrap_or_else(|e| panic!("{e}"));
        let cmds = commands(&api, &dev, 0).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((cmds[0].command.as_str(), cmds[0].value), ("seek", Some(42.0)));
        leave_remote(&api, &dev).unwrap();

        // Together: the leader's state reaches whoever joined.
        let code = start_together(&api, "Leader", "aaaa").unwrap();
        assert_eq!(code.len(), 7);
        assert_eq!(join_together(&api, &code.to_lowercase().replace('-', ""), "Friend", "bbbb").unwrap(), "Leader");
        let first = poll_together(&api, &code, "bbbb", 0).unwrap_or_else(|e| panic!("{e}"));
        let state = TogetherState { song: Some(TogetherSong { id: "s1".into(), title: "T".into(), artist: "A".into(), duration: 200, ..Default::default() }), position: 30.0, playing: true };
        send_together(&api, &code, "aaaa", &state).unwrap();
        let got = poll_together(&api, &code, "bbbb", first.rev).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(got.state.as_ref().unwrap().song.as_ref().unwrap().id, "s1");
        assert!(got.position_now() >= 30.0 && got.members.len() == 2);
        assert!(send_together(&api, &code, "bbbb", &state).is_err(), "only the leader sends");
        leave_together(&api, &code, "aaaa", true).unwrap();
        assert!(poll_together(&api, &code, "bbbb", got.rev).map_or(true, |s| s.ended));
        assert!(join_together(&api, &code, "Late", "cccc").is_err());
    }

    #[test]
    fn codes() {
        assert_eq!(format_code("abcdef"), "ABC-DEF");
        assert_eq!(format_code(" abc-def "), "ABC-DEF");
        let s = Session { state: Some(TogetherState { position: 10.0, playing: true, ..Default::default() }), at: Some(1_000), now: 3_500, ..Default::default() };
        assert_eq!(s.position_now(), 12.5);
    }
}
