//! Tonearm Sync: the listening logs of every computer you use, in one place.
//!
//! Each computer keeps its own log (`crate::listens`), which only ever grows, until it's
//! cleared. Clearing starts a new *generation*, a random name. A Tonearm Sync server keeps an
//! exact copy of each computer's log for each library (a Navidrome server and user, by the
//! account's tag). Syncing does two things. It sends this computer's new listens, from where the
//! server's copy ends. It copies the other computers' logs here, into `<tag>.devices/`, so the
//! Statistics page counts them without the network.
//!
//! The server is an add-on: with it off, nothing here runs and the statistics count this
//! computer alone. The API is `docs/sync-api.md`.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::cloud::{Api, Error};

/// Listens sent or asked for per request (the server takes at most this many).
const BATCH: usize = 5000;
/// The largest listen the server keeps, in bytes of JSON.
const MAX_LISTEN: usize = 4096;
/// What a sync answers when the server holds more of this computer's log than there is here
/// (a log restored from a backup): the log needs a new generation, and the sync goes again.
pub const NEEDS_NEW_GENERATION: &str = "this computer's log is shorter than the sync server's copy";

/// A computer that syncs, as the server lists it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub generation: String,
    #[serde(default)]
    pub count: u64,
    /// Seconds since the epoch.
    #[serde(default)]
    pub updated: u64,
}

/// Where to sync and as whom.
#[derive(Clone, Debug)]
pub struct Target {
    /// "https://sync.example.com", without the trailing slash.
    pub url: String,
    pub token: String,
    /// This computer.
    pub device: String,
    pub device_name: String,
}

/// What a sync found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Report {
    /// The other computers with listens in this library.
    pub others: Vec<Device>,
    /// Listens sent from here.
    pub sent: u64,
    /// Listens taken in from the others.
    pub received: u64,
}

/// "https://sync.example.com/" as "https://sync.example.com"; a bare host gets https.
pub fn normalize_url(url: &str) -> String {
    let url = url.trim().trim_end_matches('/');
    if url.is_empty() || url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

/// A new name for this computer, or for a log's generation: 16 hex characters.
pub fn random_id() -> String {
    let mut b = [0u8; 8];
    if getrandom::fill(&mut b).is_err() {
        // No randomness from the system: the clock, which is unique enough for a name.
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        b = (t as u64).to_le_bytes();
    }
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// This computer's name, as the system calls it ("Alex's MacBook Air").
pub fn computer_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("scutil").args(["--get", "ComputerName"]).output()
        && out.status.success()
    {
        let name: String = String::from_utf8_lossy(&out.stdout).trim().chars().take(100).collect();
        if !name.is_empty() {
            return name;
        }
    }
    for var in ["COMPUTERNAME", "HOSTNAME"] {
        if let Ok(name) = std::env::var(var)
            && !name.trim().is_empty()
        {
            return name.trim().chars().take(100).collect();
        }
    }
    if cfg!(target_os = "macos") {
        "Mac".into()
    } else if cfg!(target_os = "windows") {
        "Windows PC".into()
    } else {
        "Computer".into()
    }
}

/// The other computers' logs, as the last sync left them: `<device>.jsonl` and its
/// `<device>.json` (the [`Device`] it copies).
pub fn devices_dir(log_file: &Path) -> PathBuf {
    log_file.with_extension("devices")
}

/// The other computers' copies kept here, by what was last copied of each.
pub fn cached_devices(dir: &Path) -> Vec<Device> {
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out: Vec<Device> = rd
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
        .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok())
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.id.cmp(&b.id)));
    out
}

/// Forgets the other computers' copies (sync turned off, or pointed elsewhere).
pub fn forget_others(log_file: &Path) {
    let _ = std::fs::remove_dir_all(devices_dir(log_file));
}

/// Every listen of the other computers kept here.
pub fn read_others(log_file: &Path) -> Vec<crate::listens::Listen> {
    let dir = devices_dir(log_file);
    let mut out = Vec::new();
    for d in cached_devices(&dir) {
        let Ok(f) = std::fs::File::open(dir.join(format!("{}.jsonl", d.id))) else { continue };
        out.extend(std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<crate::listens::Listen>(&l).ok()));
    }
    out
}

/// The listens of a log as the JSON objects the server keeps. Lines that aren't objects (a write
/// cut short) are skipped, the same way every time, so the positions stay put.
fn own_listens(file: &Path) -> Vec<Value> {
    let Ok(f) = std::fs::File::open(file) else { return Vec::new() };
    std::io::BufReader::new(f).lines().map_while(Result::ok).filter_map(|l| serde_json::from_str::<Value>(&l).ok()).filter(Value::is_object).map(fit).collect()
}

/// A listen as the server takes it: no NUL characters (PostgreSQL can't keep them), and at most
/// [`MAX_LISTEN`] bytes, long names shortened. The server refuses a whole batch for one listen
/// it can't keep, which would hold this computer's log back for good.
fn fit(mut l: Value) -> Value {
    fn clean(v: &mut Value, max: usize) {
        match v {
            Value::String(s) => {
                if s.contains('\0') {
                    *s = s.replace('\0', "");
                }
                if s.chars().count() > max {
                    *s = s.chars().take(max).collect();
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| clean(v, max)),
            Value::Object(o) => o.values_mut().for_each(|v| clean(v, max)),
            _ => {}
        }
    }
    for max in [usize::MAX, 300, 60] {
        clean(&mut l, max);
        if serde_json::to_vec(&l).map_or(0, |b| b.len()) <= MAX_LISTEN {
            break;
        }
    }
    l
}

/// One sync of `library`: this computer's log (`log_file`, its `generation`) goes out, the
/// others' come in.
pub fn run(target: &Target, library: &str, log_file: &Path, generation: &str) -> Result<Report, String> {
    let api = Api::new(&target.url, &target.token);
    let base = format!("/v1/libraries/{library}/devices");
    #[derive(Deserialize)]
    struct Devices {
        devices: Vec<Device>,
    }
    let listed: Devices = api.get(&base)?;
    let mut report = Report::default();

    // Ours: from where the server's copy ends, or all of it for a new generation.
    let mine = own_listens(log_file);
    let theirs = listed.devices.iter().find(|d| d.id == target.device);
    if theirs.is_some_and(|d| d.generation == generation && d.count > mine.len() as u64) {
        return Err(NEEDS_NEW_GENERATION.into());
    }
    let mut from = match theirs {
        Some(d) if d.generation == generation && d.count <= mine.len() as u64 => d.count,
        _ => 0,
    };
    let unchanged = theirs.is_some_and(|d| d.generation == generation && d.count == mine.len() as u64 && d.name == target.device_name);
    if !unchanged {
        #[derive(Serialize)]
        struct Push<'a> {
            name: &'a str,
            generation: &'a str,
            from: u64,
            listens: &'a [Value],
        }
        #[derive(Deserialize)]
        struct Held {
            /// None for a computer the server doesn't have yet.
            #[serde(default)]
            generation: Option<String>,
            count: u64,
        }
        let url = format!("{base}/{}/listens", target.device);
        let mut retried = false;
        loop {
            let end = (from as usize + BATCH).min(mine.len());
            let push = Push { name: &target.device_name, generation, from, listens: &mine[from as usize..end] };
            match api.post::<_, Held>(&url, &push) {
                Ok(held) => {
                    report.sent += (end as u64).saturating_sub(from);
                    from = held.count;
                    if end >= mine.len() {
                        break;
                    }
                    retried = false;
                }
                // Out of step (another copy of this computer's settings, or a sync cut short):
                // start again where the server says, once.
                Err(Error::Conflict(body)) if !retried => {
                    retried = true;
                    let held: Held = serde_json::from_str(&body).map_err(|e| format!("unexpected answer from the sync server: {e}"))?;
                    from = if held.generation.as_deref() == Some(generation) && held.count <= mine.len() as u64 { held.count } else { 0 };
                }
                Err(e) => return Err(e.to_string()),
            }
        }
    }

    // Theirs: what's new since the copy here, all of it for a new generation.
    let dir = devices_dir(log_file);
    let _ = std::fs::create_dir_all(&dir);
    let cached = cached_devices(&dir);
    let mut keep = HashSet::new();
    for d in listed.devices.iter().filter(|d| d.id != target.device && valid_id(&d.id)) {
        keep.insert(d.id.clone());
        let have = cached.iter().find(|c| c.id == d.id);
        let fresh = match have {
            Some(c) if c.generation == d.generation && c.count <= d.count => c.count,
            _ => 0,
        };
        if have.is_some_and(|c| c.generation == d.generation && c.count == d.count) {
            if have.is_some_and(|c| c.name != d.name) {
                write_meta(&dir, d, d.count);
            }
            continue;
        }
        let got = pull(&api, &format!("{base}/{}/listens", d.id), &dir.join(format!("{}.jsonl", d.id)), fresh, d.count)?;
        report.received += got.saturating_sub(fresh);
        write_meta(&dir, d, got);
    }
    // Computers the server no longer has.
    for c in cached.iter().filter(|c| !keep.contains(&c.id)) {
        let _ = std::fs::remove_file(dir.join(format!("{}.jsonl", c.id)));
        let _ = std::fs::remove_file(dir.join(format!("{}.json", c.id)));
    }
    report.others = cached_devices(&dir);
    Ok(report)
}

/// Copies a computer's listens from `from` up to `count` into `file` (replacing it when `from`
/// is 0), and says how many the copy holds.
fn pull(api: &Api, url: &str, file: &Path, from: u64, count: u64) -> Result<u64, String> {
    #[derive(Deserialize)]
    struct Page {
        listens: Vec<Value>,
    }
    let tmp = file.with_extension("jsonl.tmp");
    let mut out = if from == 0 {
        std::fs::File::create(&tmp)
    } else {
        std::fs::OpenOptions::new().append(true).open(file)
    }
    .map_err(|e| e.to_string())?;
    let mut at = from;
    while at < count {
        let page: Page = api.get(&format!("{url}?from={at}&limit={BATCH}"))?;
        if page.listens.is_empty() {
            break;
        }
        let mut buf = Vec::new();
        for l in &page.listens {
            if let Ok(line) = serde_json::to_vec(l) {
                buf.extend_from_slice(&line);
                buf.push(b'\n');
            }
        }
        out.write_all(&buf).map_err(|e| e.to_string())?;
        at += page.listens.len() as u64;
    }
    drop(out);
    if from == 0 {
        std::fs::rename(&tmp, file).map_err(|e| e.to_string())?;
    }
    Ok(at)
}

fn write_meta(dir: &Path, d: &Device, count: u64) {
    let meta = Device { count, ..d.clone() };
    if let Ok(json) = serde_json::to_vec(&meta) {
        let file = dir.join(format!("{}.json", d.id));
        let tmp = file.with_extension("json.tmp");
        if std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(tmp, file);
        }
    }
}

/// Names the server takes for libraries and computers (they become file names here too).
pub fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 64 && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Asks this computer's sync server to forget it, for every library.
pub fn forget_device(target: &Target, library: &str) -> Result<(), String> {
    Api::new(&target.url, &target.token).delete(&format!("/v1/libraries/{library}/devices/{}", target.device))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// A pretend sync server, holding logs as the real one does (`docs/sync-api.md`).
    #[derive(Default)]
    struct Fake {
        devices: HashMap<String, (Device, Vec<Value>)>,
    }

    fn serve(state: Arc<Mutex<Fake>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let state = state.clone();
                std::thread::spawn(move || handle(stream, &state));
            }
        });
        format!("http://{addr}")
    }

    fn handle(mut s: std::net::TcpStream, state: &Mutex<Fake>) {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 65536];
        let (head, body) = loop {
            let n = s.read(&mut chunk).unwrap_or(0);
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&chunk[..n]);
            if let Some(i) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let head = String::from_utf8_lossy(&buf[..i]).to_string();
                let len = head.lines().find_map(|l| l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse::<usize>().unwrap_or(0))).unwrap_or(0);
                while buf.len() < i + 4 + len {
                    let n = s.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                break (head, buf[i + 4..].to_vec());
            }
        };
        let mut line = head.lines().next().unwrap_or("").split(' ');
        let (method, target) = (line.next().unwrap_or(""), line.next().unwrap_or(""));
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let authed = head.lines().any(|l| l.eq_ignore_ascii_case("authorization: bearer good"));
        let (status, json) = if !authed {
            (401, serde_json::json!({"error": "unknown token"}))
        } else {
            route(method, path, query, &body, &mut state.lock().unwrap())
        };
        let body = json.to_string();
        let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
    }

    fn route(method: &str, path: &str, query: &str, body: &[u8], st: &mut Fake) -> (u16, Value) {
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let q = |k: &str| query.split('&').find_map(|kv| kv.strip_prefix(&format!("{k}="))).and_then(|v| v.parse::<usize>().ok());
        match (method, parts.as_slice()) {
            ("GET", ["v1", "me"]) => (200, serde_json::json!({"account": "alex"})),
            ("GET", ["v1", "libraries", _, "devices"]) => (200, serde_json::json!({"devices": st.devices.values().map(|d| &d.0).collect::<Vec<_>>()})),
            ("POST", ["v1", "libraries", _, "devices", dev, "listens"]) => {
                let push: Value = serde_json::from_slice(body).unwrap();
                let (generation, from) = (push["generation"].as_str().unwrap().to_string(), push["from"].as_u64().unwrap() as usize);
                let listens = push["listens"].as_array().unwrap().clone();
                let e = st.devices.entry(dev.to_string()).or_insert_with(|| (Device { id: dev.to_string(), generation: generation.clone(), ..Default::default() }, Vec::new()));
                if e.0.generation != generation {
                    if from != 0 {
                        return (409, serde_json::json!({"generation": e.0.generation, "count": e.0.count}));
                    }
                    e.1.clear();
                    e.0.generation = generation;
                } else if from != e.1.len() {
                    return (409, serde_json::json!({"generation": e.0.generation, "count": e.0.count}));
                }
                e.1.extend(listens);
                e.0.count = e.1.len() as u64;
                e.0.name = push["name"].as_str().unwrap_or("").to_string();
                (200, serde_json::json!({"generation": e.0.generation, "count": e.0.count}))
            }
            ("GET", ["v1", "libraries", _, "devices", dev, "listens"]) => match st.devices.get(*dev) {
                Some((d, l)) => {
                    let from = q("from").unwrap_or(0).min(l.len());
                    let to = (from + q("limit").unwrap_or(BATCH).min(BATCH)).min(l.len());
                    (200, serde_json::json!({"generation": d.generation, "count": d.count, "listens": &l[from..to]}))
                }
                None => (404, serde_json::json!({"error": "unknown device"})),
            },
            ("DELETE", ["v1", "libraries", _, "devices", dev]) => {
                st.devices.remove(*dev);
                (204, serde_json::json!({}))
            }
            _ => (404, serde_json::json!({"error": "no such route"})),
        }
    }

    fn line(id: &str, at: u64) -> String {
        format!(r#"{{"t":{at},"s":100,"c":true,"i":"{id}","n":"{id}","a":"A","l":"L","d":200}}"#)
    }

    fn write_log(file: &Path, lines: &[String]) {
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, lines.iter().map(|l| format!("{l}\n")).collect::<String>()).unwrap();
    }

    fn target(url: &str, device: &str, token: &str) -> Target {
        Target { url: url.into(), token: token.into(), device: device.into(), device_name: format!("{device} computer") }
    }

    #[test]
    fn two_computers_see_each_other() {
        let url = serve(Arc::new(Mutex::new(Fake::default())));
        let dir = std::env::temp_dir().join(format!("tonearm-sync-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a_log, b_log) = (dir.join("a/listens/lib.jsonl"), dir.join("b/listens/lib.jsonl"));
        write_log(&a_log, &[line("s1", 100), line("s2", 400)]);
        write_log(&b_log, &[line("s3", 200)]);

        assert_eq!(crate::cloud::me(&url, "good").unwrap().account, "alex");
        assert!(crate::cloud::me(&url, "bad").unwrap_err().contains("token"));

        let a = run(&target(&url, "aaaa", "good"), "lib", &a_log, "g1").unwrap();
        assert_eq!((a.sent, a.received, a.others.len()), (2, 0, 0));
        let b = run(&target(&url, "bbbb", "good"), "lib", &b_log, "g1").unwrap();
        assert_eq!((b.sent, b.received), (1, 2));
        assert_eq!(b.others[0].name, "aaaa computer");
        assert_eq!(read_others(&b_log).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["s1", "s2"]);

        // A plays more; only the new listen goes out, and B takes in only that.
        write_log(&a_log, &[line("s1", 100), line("s2", 400), line("s4", 900)]);
        let a = run(&target(&url, "aaaa", "good"), "lib", &a_log, "g1").unwrap();
        assert_eq!((a.sent, a.received), (1, 1));
        let b = run(&target(&url, "bbbb", "good"), "lib", &b_log, "g1").unwrap();
        assert_eq!((b.sent, b.received), (0, 1));
        assert_eq!(read_others(&b_log).len(), 3);

        // A clears its statistics: a new generation replaces its copy everywhere.
        write_log(&a_log, &[line("s9", 1000)]);
        run(&target(&url, "aaaa", "good"), "lib", &a_log, "g2").unwrap();
        run(&target(&url, "bbbb", "good"), "lib", &b_log, "g1").unwrap();
        assert_eq!(read_others(&b_log).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["s9"]);

        // A leaves: B forgets its copy.
        forget_device(&target(&url, "aaaa", "good"), "lib").unwrap();
        let b = run(&target(&url, "bbbb", "good"), "lib", &b_log, "g1").unwrap();
        assert!(b.others.is_empty() && read_others(&b_log).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn big_logs_go_in_batches() {
        let url = serve(Arc::new(Mutex::new(Fake::default())));
        let dir = std::env::temp_dir().join(format!("tonearm-sync-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (a_log, b_log) = (dir.join("a/l.jsonl"), dir.join("b/l.jsonl"));
        let lines: Vec<String> = (0..12_001).map(|i| line(&format!("s{i}"), i)).collect();
        write_log(&a_log, &lines);
        write_log(&b_log, &[]);
        assert_eq!(run(&target(&url, "aaaa", "good"), "lib", &a_log, "g").unwrap().sent, 12_001);
        assert_eq!(run(&target(&url, "bbbb", "good"), "lib", &b_log, "g").unwrap().received, 12_001);
        assert_eq!(read_others(&b_log).len(), 12_001);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn listens_fit_what_the_server_keeps() {
        let long = "x".repeat(10_000);
        let l = fit(serde_json::json!({"t": 1, "n": format!("a\0b{long}"), "p": ["id", long, 5]}));
        let bytes = serde_json::to_vec(&l).unwrap();
        assert!(bytes.len() <= MAX_LISTEN, "{} bytes", bytes.len());
        assert!(l["n"].as_str().unwrap().starts_with("abxxx") && l["t"] == 1 && l["p"][2] == 5);
        let small = serde_json::json!({"t": 1, "n": "Song"});
        assert_eq!(fit(small.clone()), small);
    }

    #[test]
    fn a_log_shorter_than_the_servers_copy_asks_for_a_new_generation() {
        let url = serve(Arc::new(Mutex::new(Fake::default())));
        let dir = std::env::temp_dir().join(format!("tonearm-sync-short-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let log = dir.join("l.jsonl");
        write_log(&log, &[line("a", 1), line("b", 2)]);
        run(&target(&url, "aaaa", "good"), "lib", &log, "g1").unwrap();
        write_log(&log, &[line("a", 1)]);
        assert_eq!(run(&target(&url, "aaaa", "good"), "lib", &log, "g1").unwrap_err(), NEEDS_NEW_GENERATION);
        assert_eq!(run(&target(&url, "aaaa", "good"), "lib", &log, "g2").unwrap().sent, 1);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The same, against a real Tonearm Sync server: TONEARM_SYNC_TEST_URL and
    /// TONEARM_SYNC_TEST_TOKEN, otherwise it skips.
    #[test]
    fn live_server() {
        let (Ok(url), Ok(token)) = (std::env::var("TONEARM_SYNC_TEST_URL"), std::env::var("TONEARM_SYNC_TEST_TOKEN")) else { return };
        let dir = std::env::temp_dir().join(format!("tonearm-sync-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lib = format!("live-{}", random_id());
        let (a_log, b_log) = (dir.join("a/l.jsonl"), dir.join("b/l.jsonl"));
        let mut lines: Vec<String> = (0..7_003).map(|i| line(&format!("s{i}"), 1_000 + i)).collect();
        lines.push(format!(r#"{{"t":9,"s":1,"i":"nul","n":"a\u0000b{}"}}"#, "y".repeat(6000)));
        write_log(&a_log, &lines);
        write_log(&b_log, &[line("b1", 5)]);
        assert!(!crate::cloud::me(&url, &token).unwrap().account.is_empty());
        let a = target(&url, "aaaa", &token);
        let b = target(&url, "bbbb", &token);
        assert_eq!(run(&a, &lib, &a_log, "g1").unwrap().sent, 7_004);
        let rb = run(&b, &lib, &b_log, "g1").unwrap();
        assert_eq!((rb.sent, rb.received, rb.others.len()), (1, 7_004, 1));
        lines.push(line("new", 99_999));
        write_log(&a_log, &lines);
        assert_eq!(run(&a, &lib, &a_log, "g1").unwrap().sent, 1);
        assert_eq!(run(&b, &lib, &b_log, "g1").unwrap().received, 1);
        write_log(&a_log, &[line("fresh", 1)]);
        run(&a, &lib, &a_log, "g2").unwrap();
        run(&b, &lib, &b_log, "g1").unwrap();
        assert_eq!(read_others(&b_log).iter().map(|l| l.id.as_str()).collect::<Vec<_>>(), ["fresh"]);
        forget_device(&a, &lib).unwrap();
        forget_device(&b, &lib).unwrap();
        assert!(run(&b, &lib, &b_log, "g9").unwrap().others.is_empty());
        forget_device(&b, &lib).unwrap();
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn addresses_and_names() {
        assert_eq!(normalize_url(" sync.example.com/ "), "https://sync.example.com");
        assert_eq!(normalize_url("http://10.0.0.2:8080/"), "http://10.0.0.2:8080");
        let id = random_id();
        assert!(id.len() == 16 && valid_id(&id));
        assert!(!valid_id("../x") && !valid_id("") && !valid_id("ABC"));
    }
}
