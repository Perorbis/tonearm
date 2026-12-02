//! Tonearm add-ons: what an add-on and the app say to each other, and the glue that lets an
//! add-on written in Rust say it.
//!
//! An add-on is one WebAssembly module (`wasm32-unknown-unknown`) with its manifest in a custom
//! section named [`MANIFEST_SECTION`]. Tonearm runs it sandboxed: it computes, and it reaches the
//! network only through the app, only at the addresses its manifest names (or that the user
//! typed into one of its settings marked `network`). It sees no files, no other add-on and none
//! of the app's own accounts. `docs/addons.md` in the Tonearm repository describes the format.
//!
//! ```ignore
//! use tonearm_addon::*;
//!
//! tonearm_addon::manifest!("../addon.json");
//!
//! struct Mine;
//! impl Addon for Mine {
//!     fn search(&self, cx: &Context, query: &str) -> Result<SearchResults, String> {
//!         let found: serde_json::Value = cx.get_json(&format!("{}/find?q={}", cx.setting("url"), encode(query)), &[])?;
//!         // …
//!         Ok(SearchResults::default())
//!     }
//! }
//! tonearm_addon::export!(Mine);
//! ```

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The protocol this crate speaks. The app runs add-ons whose manifest names it.
pub const PROTOCOL: u32 = 1;
/// The custom section of the module that holds the manifest (JSON).
pub const MANIFEST_SECTION: &str = "tonearm-addon";

/// What an add-on offers, in its manifest's `provides`.
pub mod provides {
    /// Searches: the app shows a section of results on its search page.
    pub const SEARCH: &str = "search";
    /// Lists what it's doing (downloads, say) on its page.
    pub const ACTIVITY: &str = "activity";
    /// Checks its settings (that the address answers, that the token works).
    pub const CHECK: &str = "check";
    /// Renders interactive tabs (lists, actions, forms) on its own page.
    pub const PAGE: &str = "page";
}

/// Who an add-on is and what it may do, read before any of its code runs.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Manifest {
    pub protocol: u32,
    /// Lower-case letters, digits and dashes; unique among add-ons.
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub author: String,
    #[serde(default)]
    pub homepage: String,
    #[serde(default)]
    pub settings: Vec<Setting>,
    /// Origins it may reach whatever the settings say ("https://musicbrainz.org").
    #[serde(default)]
    pub network: Vec<String>,
    /// See [`provides`].
    #[serde(default)]
    pub provides: Vec<String>,
    /// Optional search tabs (for example, Songs, Albums, Artists); the first is selected by default.
    #[serde(default)]
    pub search_tabs: Vec<SearchTab>,
    /// Show this add-on in Tonearm's sidebar for quick access to its page.
    #[serde(default)]
    pub sidebar: bool,
    /// Optional sidebar icon name ("download", "server", "playlist", "radio", "queue", …).
    #[serde(default)]
    pub icon: String,
    /// Tabs on the add-on's page when `provides` includes `page` (Tonearm appends Settings).
    #[serde(default)]
    pub page_tabs: Vec<SearchTab>,
}

/// One tab on the search page, for add-ons that search by kind (Songs, Albums, Artists).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchTab {
    /// Lower-case key handed back in `search`'s `params.tab`.
    pub id: String,
    /// Shown on the tab.
    pub label: String,
}

/// A setting the user fills in, on the add-on's page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub kind: SettingKind,
    #[serde(default)]
    pub placeholder: String,
    #[serde(default)]
    pub help: String,
    /// The add-on may reach the origin of the address typed here (a `url` setting).
    #[serde(default)]
    pub network: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SettingKind {
    #[default]
    Text,
    /// An address; with `network`, the add-on may reach it.
    Url,
    /// A password or token: kept in the system's keychain, never shown again.
    Secret,
    /// On or off: `true` or `false` in [`Context::settings`].
    Switch,
}

/// One call from the app.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Call {
    /// `search`, `action`, `activity` or `check`.
    pub method: String,
    #[serde(default)]
    pub params: Value,
    /// The settings' values by key: strings, and booleans for switches.
    #[serde(default)]
    pub settings: BTreeMap<String, Value>,
    /// The interface's language ("en", "de", …), for the add-on's own words.
    #[serde(default)]
    pub locale: String,
}

/// The answer: `result`, or `error` in words for the user.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// `search`'s answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SearchResults {
    #[serde(default)]
    pub sections: Vec<Section>,
    /// A line above the results ("Two sources didn't answer").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    #[serde(default)]
    pub items: Vec<Item>,
}

/// A thing found: a song, an album, an artist.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// Unique within one answer.
    pub id: String,
    /// `song`, `album`, `artist` or `other`.
    #[serde(default)]
    pub kind: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    /// A quieter line: where it's from, its quality.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration: Option<u32>,
    /// Optional status badge: `waiting`, `working`, `done` or `failed`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub state: String,
    #[serde(default)]
    pub actions: Vec<Action>,
    /// The add-on's own, handed back with an action on this item.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub data: Value,
}

/// A button on an item.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub primary: bool,
}

/// `action`'s parameters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionCall {
    pub action: String,
    pub item: Item,
}

/// `action`'s answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActionResult {
    /// Shown briefly ("Added to the queue").
    #[serde(default)]
    pub message: String,
    /// Optional replacement results (for example, drilling into an artist's albums).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub results: Option<SearchResults>,
}

/// `activity`'s answer: newest first.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    #[serde(default)]
    pub items: Vec<ActivityItem>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub subtitle: String,
    /// `waiting`, `working`, `done` or `failed`.
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

/// `check`'s answer.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    /// "Signed in as alex".
    #[serde(default)]
    pub message: String,
}

/// `page`'s answer: one tab of the add-on's own page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Page {
    /// A quiet summary line at the top.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Top-level buttons (submitted via `submit` with `form = ""`).
    #[serde(default)]
    pub actions: Vec<Action>,
    /// Forms the user can fill in and submit.
    #[serde(default)]
    pub forms: Vec<Form>,
    /// Sections of items (reusing [`Section`] and [`Item`]).
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Auto-refresh interval in seconds while this tab is visible (0 = manual/on-action only).
    #[serde(default)]
    pub refresh_secs: u32,
}

/// A form on an add-on's page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Form {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    #[serde(default)]
    pub fields: Vec<FormField>,
    #[serde(default)]
    pub actions: Vec<Action>,
}

/// One field in a [`Form`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct FormField {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub kind: FieldKind,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub placeholder: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub help: String,
    /// Initial value (string, or bool for `switch`).
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub value: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FieldKind {
    #[default]
    Text,
    Multiline,
    Secret,
    Switch,
}

/// `submit`'s parameters.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SubmitCall {
    #[serde(default)]
    pub form: String,
    pub action: String,
    #[serde(default)]
    pub values: BTreeMap<String, Value>,
}

/// A request the add-on asks the app to make.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<String>,
    /// At most 120.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_secs: Option<u32>,
}

/// The answer to it. Redirects aren't followed: a 3xx comes back as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpResponse {
    pub status: u16,
    /// Lower-case names.
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub body: String,
}

/// What the app hands back for an [`HttpRequest`]: the response, or why there's none (not
/// allowed, unreachable, timed out).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct HttpReply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response: Option<HttpResponse>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// One call's settings and language, and the way out to the network.
pub struct Context {
    pub settings: BTreeMap<String, Value>,
    pub locale: String,
}

impl Context {
    /// A text, address or secret setting; empty when unset.
    pub fn setting(&self, key: &str) -> &str {
        self.settings.get(key).and_then(Value::as_str).unwrap_or("")
    }
    /// A switch.
    pub fn switch(&self, key: &str) -> bool {
        self.settings.get(key).and_then(Value::as_bool).unwrap_or(false)
    }
    /// The interface's language, for an add-on that speaks several.
    pub fn locale(&self) -> &str {
        &self.locale
    }
    pub fn http(&self, req: &HttpRequest) -> Result<HttpResponse, String> {
        host::http(req)
    }
    /// GETs `url` and reads its JSON; any status but 2xx is an error.
    pub fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)]) -> Result<T, String> {
        self.json("GET", url, headers, None)
    }
    /// POSTs `body` as JSON to `url` and reads the JSON answer.
    pub fn post_json<T: serde::de::DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)], body: &impl Serialize) -> Result<T, String> {
        let body = serde_json::to_string(body).map_err(|e| e.to_string())?;
        self.json("POST", url, headers, Some(body))
    }
    /// PUTs `body` as JSON to `url` and reads the JSON answer.
    pub fn put_json<T: serde::de::DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)], body: &impl Serialize) -> Result<T, String> {
        let body = serde_json::to_string(body).map_err(|e| e.to_string())?;
        self.json("PUT", url, headers, Some(body))
    }
    /// DELETEs `url` and reads the JSON answer.
    pub fn delete_json<T: serde::de::DeserializeOwned>(&self, url: &str, headers: &[(&str, &str)]) -> Result<T, String> {
        self.json("DELETE", url, headers, None)
    }
    fn json<T: serde::de::DeserializeOwned>(&self, method: &str, url: &str, headers: &[(&str, &str)], body: Option<String>) -> Result<T, String> {
        let mut h: Vec<(String, String)> = headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        h.push(("accept".into(), "application/json".into()));
        if body.is_some() {
            h.push(("content-type".into(), "application/json".into()));
        }
        let resp = self.http(&HttpRequest { method: method.into(), url: url.into(), headers: h, body, timeout_secs: None })?;
        if !(200..300).contains(&resp.status) {
            return Err(status_error(&resp));
        }
        serde_json::from_str(&resp.body).map_err(|e| format!("unexpected answer from {url}: {e}"))
    }
    /// Writes to the app's log (development builds show it).
    pub fn log(&self, message: &str) {
        host::log(message);
    }
}

/// "the server answered 401: Invalid token", from a JSON `detail`/`error`/`message` when the
/// body has one.
pub fn status_error(resp: &HttpResponse) -> String {
    let detail = serde_json::from_str::<Value>(&resp.body)
        .ok()
        .and_then(|v| ["detail", "error", "message"].iter().find_map(|k| v.get(*k).and_then(Value::as_str).map(str::to_string)))
        .unwrap_or_else(|| resp.body.chars().take(200).collect());
    if detail.trim().is_empty() { format!("the server answered {}", resp.status) } else { format!("the server answered {}: {}", resp.status, detail.trim()) }
}

/// Percent-encodes `s` for a URL's query or path.
pub fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// What an add-on does. Each method it doesn't offer answers "not supported".
pub trait Addon {
    fn search(&self, cx: &Context, query: &str) -> Result<SearchResults, String> {
        let _ = (cx, query);
        Err("not supported".into())
    }
    /// Search within one of the manifest's `search_tabs` (empty when none). Defaults to [`Addon::search`].
    fn search_tab(&self, cx: &Context, query: &str, tab: &str) -> Result<SearchResults, String> {
        let _ = tab;
        self.search(cx, query)
    }
    fn action(&self, cx: &Context, action: &str, item: &Item) -> Result<ActionResult, String> {
        let _ = (cx, action, item);
        Err("not supported".into())
    }
    fn activity(&self, cx: &Context) -> Result<Activity, String> {
        let _ = cx;
        Err("not supported".into())
    }
    fn check(&self, cx: &Context) -> Result<CheckResult, String> {
        let _ = cx;
        Err("not supported".into())
    }
    fn page(&self, cx: &Context, tab: &str) -> Result<Page, String> {
        let _ = (cx, tab);
        Err("not supported".into())
    }
    fn submit(&self, cx: &Context, form: &str, action: &str, values: &BTreeMap<String, Value>) -> Result<ActionResult, String> {
        let _ = (cx, form, action, values);
        Err("not supported".into())
    }
}

/// Answers one call (a [`Call`] as JSON) with a [`Reply`] as JSON. [`export!`] calls it; tests
/// can too, with [`mock_http`] standing in for the network.
pub fn handle<A: Addon>(addon: &A, input: &[u8]) -> Vec<u8> {
    let reply = match serde_json::from_slice::<Call>(input) {
        Err(e) => Reply { result: None, error: Some(format!("unreadable call: {e}")) },
        Ok(call) => {
            let cx = Context { settings: call.settings, locale: call.locale };
            let result = match call.method.as_str() {
                "search" => {
                    let query = call.params.get("query").and_then(Value::as_str).unwrap_or("");
                    let tab = call.params.get("tab").and_then(Value::as_str).unwrap_or("");
                    addon.search_tab(&cx, query, tab).and_then(to_value)
                }
                "action" => match serde_json::from_value::<ActionCall>(call.params) {
                    Ok(a) => addon.action(&cx, &a.action, &a.item).and_then(to_value),
                    Err(e) => Err(format!("unreadable action: {e}")),
                },
                "activity" => addon.activity(&cx).and_then(to_value),
                "check" => addon.check(&cx).and_then(to_value),
                "page" => {
                    let tab = call.params.get("tab").and_then(Value::as_str).unwrap_or("");
                    addon.page(&cx, tab).and_then(to_value)
                }
                "submit" => match serde_json::from_value::<SubmitCall>(call.params) {
                    Ok(s) => addon.submit(&cx, &s.form, &s.action, &s.values).and_then(to_value),
                    Err(e) => Err(format!("unreadable submit: {e}")),
                },
                other => Err(format!("unknown method {other}")),
            };
            match result {
                Ok(v) => Reply { result: Some(v), error: None },
                Err(e) => Reply { result: None, error: Some(e) },
            }
        }
    };
    serde_json::to_vec(&reply).unwrap_or_else(|_| br#"{"error":"unwritable reply"}"#.to_vec())
}

fn to_value<T: Serialize>(v: T) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// Stands in for the network in tests of an add-on built for the host (not wasm32): every
/// request on this thread goes to `f`.
pub fn mock_http(f: impl FnMut(&HttpRequest) -> Result<HttpResponse, String> + 'static) {
    host::MOCK.with(|m| *m.borrow_mut() = Some(Box::new(f)));
}

#[cfg(target_arch = "wasm32")]
mod host {
    use super::{HttpReply, HttpRequest, HttpResponse};

    #[link(wasm_import_module = "tonearm")]
    unsafe extern "C" {
        /// Makes the request (JSON at `ptr`); answers the length of the reply, which `take`
        /// copies out.
        #[link_name = "http"]
        fn host_http(ptr: *const u8, len: usize) -> usize;
        #[link_name = "take"]
        fn host_take(dst: *mut u8);
        #[link_name = "log"]
        fn host_log(ptr: *const u8, len: usize);
    }

    thread_local! {
        pub static MOCK: std::cell::RefCell<Option<Box<dyn FnMut(&HttpRequest) -> Result<HttpResponse, String>>>> = const { std::cell::RefCell::new(None) };
    }

    pub fn http(req: &HttpRequest) -> Result<HttpResponse, String> {
        let req = serde_json::to_vec(req).map_err(|e| e.to_string())?;
        // SAFETY: the app reads `len` bytes at `ptr`, then writes `n` bytes into `buf`.
        let n = unsafe { host_http(req.as_ptr(), req.len()) };
        let mut buf = vec![0u8; n];
        unsafe { host_take(buf.as_mut_ptr()) };
        let reply: HttpReply = serde_json::from_slice(&buf).map_err(|e| e.to_string())?;
        match (reply.response, reply.error) {
            (Some(r), _) => Ok(r),
            (None, e) => Err(e.unwrap_or_else(|| "no answer".into())),
        }
    }

    pub fn log(message: &str) {
        unsafe { host_log(message.as_ptr(), message.len()) }
    }
}

#[cfg(not(target_arch = "wasm32"))]
mod host {
    use super::{HttpRequest, HttpResponse};

    type Mock = Box<dyn FnMut(&HttpRequest) -> Result<HttpResponse, String>>;
    thread_local! {
        pub static MOCK: std::cell::RefCell<Option<Mock>> = const { std::cell::RefCell::new(None) };
    }

    pub fn http(req: &HttpRequest) -> Result<HttpResponse, String> {
        MOCK.with(|m| match m.borrow_mut().as_mut() {
            Some(f) => f(req),
            None => Err("no network outside Tonearm (tests: tonearm_addon::mock_http)".into()),
        })
    }

    pub fn log(message: &str) {
        eprintln!("[addon] {message}");
    }
}

/// The exports the app calls, for an add-on built for wasm32: `export!(MyAddon);` where
/// `MyAddon` is a unit struct implementing [`Addon`].
#[macro_export]
macro_rules! export {
    ($addon:expr) => {
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tonearm_alloc(len: usize) -> *mut u8 {
            let mut v = ::std::vec::Vec::<u8>::with_capacity(len);
            let p = v.as_mut_ptr();
            ::std::mem::forget(v);
            p
        }

        /// Answers the call at `ptr` (from `tonearm_alloc`); the reply's address in the high
        /// 32 bits, its length in the low.
        #[cfg(target_arch = "wasm32")]
        #[unsafe(no_mangle)]
        pub extern "C" fn tonearm_call(ptr: *mut u8, len: usize) -> u64 {
            // SAFETY: the app wrote `len` bytes into the buffer `tonearm_alloc(len)` gave it.
            let input = unsafe { ::std::vec::Vec::from_raw_parts(ptr, len, len) };
            let out = $crate::handle(&$addon, &input);
            let (p, n) = (out.as_ptr() as u64, out.len() as u64);
            ::std::mem::forget(out);
            (p << 32) | n
        }
    };
}

/// Puts the manifest (a JSON file, relative to the calling source file) into the module:
/// `tonearm_addon::manifest!("../addon.json");`
#[macro_export]
macro_rules! manifest {
    ($path:literal) => {
        #[cfg(target_arch = "wasm32")]
        #[unsafe(link_section = "tonearm-addon")]
        #[used]
        static TONEARM_ADDON_MANIFEST: [u8; include_bytes!($path).len()] = *include_bytes!($path);
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Echo;
    impl Addon for Echo {
        fn search(&self, cx: &Context, query: &str) -> Result<SearchResults, String> {
            let r = cx.http(&HttpRequest { method: "GET".into(), url: format!("{}/q={}", cx.setting("url"), encode(query)), ..Default::default() })?;
            Ok(SearchResults { sections: vec![Section { title: r.body, items: vec![] }], note: String::new() })
        }
    }

    #[test]
    fn answers_calls() {
        mock_http(|r| Ok(HttpResponse { status: 200, headers: vec![], body: r.url.clone() }));
        let call = serde_json::json!({"method": "search", "params": {"query": "a b&c"}, "settings": {"url": "http://x"}});
        let reply: Reply = serde_json::from_slice(&handle(&Echo, call.to_string().as_bytes())).unwrap();
        let found: SearchResults = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert_eq!(found.sections[0].title, "http://x/q=a%20b%26c");

        let reply: Reply = serde_json::from_slice(&handle(&Echo, br#"{"method":"activity"}"#)).unwrap();
        assert_eq!(reply.error.as_deref(), Some("not supported"));
        let reply: Reply = serde_json::from_slice(&handle(&Echo, b"nonsense")).unwrap();
        assert!(reply.error.unwrap().starts_with("unreadable call"));
    }

    #[test]
    fn errors_name_the_detail() {
        let r = HttpResponse { status: 401, headers: vec![], body: r#"{"detail":"Invalid token"}"#.into() };
        assert_eq!(status_error(&r), "the server answered 401: Invalid token");
        let r = HttpResponse { status: 502, headers: vec![], body: String::new() };
        assert_eq!(status_error(&r), "the server answered 502");
    }

    #[test]
    fn search_tabs_and_drill_results() {
        struct Tabbed;
        impl Addon for Tabbed {
            fn search_tab(&self, _cx: &Context, query: &str, tab: &str) -> Result<SearchResults, String> {
                Ok(SearchResults { sections: vec![Section { title: format!("{tab}:{query}"), items: vec![] }], note: String::new() })
            }
            fn action(&self, _cx: &Context, _action: &str, item: &Item) -> Result<ActionResult, String> {
                Ok(ActionResult {
                    message: String::new(),
                    results: Some(SearchResults { sections: vec![Section { title: item.title.clone(), items: vec![] }], note: String::new() }),
                })
            }
        }
        let call = serde_json::json!({"method": "search", "params": {"query": "x", "tab": "albums"}});
        let reply: Reply = serde_json::from_slice(&handle(&Tabbed, call.to_string().as_bytes())).unwrap();
        let found: SearchResults = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert_eq!(found.sections[0].title, "albums:x");

        let call = serde_json::json!({"method": "action", "params": {"action": "open", "item": {"id": "1", "title": "Artist"}}});
        let reply: Reply = serde_json::from_slice(&handle(&Tabbed, call.to_string().as_bytes())).unwrap();
        let act: ActionResult = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert_eq!(act.results.unwrap().sections[0].title, "Artist");
    }

    #[test]
    fn page_and_submit() {
        struct Paged;
        impl Addon for Paged {
            fn page(&self, _cx: &Context, tab: &str) -> Result<Page, String> {
                Ok(Page { note: format!("tab:{tab}"), refresh_secs: 5, ..Default::default() })
            }
            fn submit(&self, _cx: &Context, form: &str, action: &str, values: &BTreeMap<String, Value>) -> Result<ActionResult, String> {
                let v = values.get("u").and_then(Value::as_str).unwrap_or("");
                Ok(ActionResult { message: format!("{form}:{action}:{v}"), results: None })
            }
        }
        let call = serde_json::json!({"method": "page", "params": {"tab": "queue"}});
        let reply: Reply = serde_json::from_slice(&handle(&Paged, call.to_string().as_bytes())).unwrap();
        let page: Page = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert_eq!((page.note.as_str(), page.refresh_secs), ("tab:queue", 5));

        let call = serde_json::json!({"method": "submit", "params": {"form": "add", "action": "save", "values": {"u": "https://x"}}});
        let reply: Reply = serde_json::from_slice(&handle(&Paged, call.to_string().as_bytes())).unwrap();
        let act: ActionResult = serde_json::from_value(reply.result.unwrap()).unwrap();
        assert_eq!(act.message, "add:save:https://x");
    }
}
