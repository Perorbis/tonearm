//! Running an add-on: one call in a fresh instance, with budgets. WebAssembly can only compute;
//! everything else an add-on does goes through the three functions given to it here, in the
//! import module `tonearm`:
//!
//! - `http(ptr, len) -> len`: makes the request (an `HttpRequest` as JSON) if it goes to an
//!   origin the add-on may reach, and keeps the reply (an `HttpReply`) for `take`;
//! - `take(ptr)`: copies that reply into the add-on's memory (it allocated room for it);
//! - `log(ptr, len)`: a line for development builds' output.
//!
//! The add-on exports `memory`, `tonearm_alloc(len) -> ptr` and
//! `tonearm_call(ptr, len) -> (ptr << 32 | len)`: the app writes the call (a `Call`) into room
//! it allocated, and reads the reply (a `Reply`) where the add-on says.

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use serde_json::Value;
use tonearm_addon::{Call, HttpReply, HttpRequest, HttpResponse, Reply};
use wasmi::{Caller, Config, Engine, Extern, Linker, Memory, Module, Store, StoreLimits, StoreLimitsBuilder};

use super::{Origin, origin};
use crate::i18n::{tr, trf};

/// Instructions one call may run (a few seconds of work).
const FUEL: u64 = 4_000_000_000;
/// Memory one call may use.
const MEMORY: usize = 128 << 20;
/// Requests one call may make, and how long they may take together.
const MAX_REQUESTS: u32 = 40;
const MAX_TIME: Duration = Duration::from_secs(300);
/// A response's body, at most.
const MAX_BODY: u64 = 16 << 20;
/// What the add-on hands over (a request, a reply, a log line), at most.
const MAX_MESSAGE: usize = 32 << 20;
/// Headers a request may not set: the app sets those.
const RESERVED_HEADERS: &[&str] = &["host", "content-length", "transfer-encoding", "connection", "upgrade", "te", "trailer", "keep-alive", "proxy-authorization", "proxy-connection"];

pub fn engine() -> &'static Engine {
    static ENGINE: OnceLock<Engine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        let mut config = Config::default();
        config.consume_fuel(true);
        Engine::new(&config)
    })
}

/// What the module asks for and offers matches the protocol.
pub fn check_module(module: &Module) -> Result<(), String> {
    for import in module.imports() {
        if import.module() != "tonearm" || !["http", "take", "log"].contains(&import.name()) {
            let what = format!("{}.{}", import.module(), import.name());
            return Err(trf("This add-on needs {what}, which Tonearm doesn't give add-ons.", &[("what", &what)]));
        }
    }
    let exports: Vec<&str> = module.exports().map(|e| e.name()).collect();
    for need in ["memory", "tonearm_alloc", "tonearm_call"] {
        if !exports.contains(&need) {
            return Err(trf("This add-on's manifest is invalid: {why}", &[("why", &format!("the module has no {need} export"))]));
        }
    }
    Ok(())
}

struct Host {
    limits: StoreLimits,
    allowed: Vec<Origin>,
    user_agent: String,
    /// The reply `take` copies out next.
    held: Vec<u8>,
    requests: u32,
    started: Instant,
}

/// Calls `method` with `params`: the add-on's `result`, or its error in words for the user.
/// Blocks for as long as the add-on's requests take: run it on a worker.
pub fn call(module: &Module, id: &str, allowed: Vec<Origin>, call: &Call) -> Result<Value, String> {
    let host = Host {
        limits: StoreLimitsBuilder::new().memory_size(MEMORY).memories(1).tables(4).table_elements(100_000).instances(1).build(),
        allowed,
        user_agent: format!("Tonearm/{} (add-on {id})", env!("CARGO_PKG_VERSION")),
        held: Vec::new(),
        requests: 0,
        started: Instant::now(),
    };
    let mut store = Store::new(engine(), host);
    store.limiter(|h| &mut h.limits);
    store.set_fuel(FUEL).map_err(|e| e.to_string())?;
    let mut linker = Linker::<Host>::new(engine());
    let fail = |e: wasmi::Error| explain(&e);
    linker
        .func_wrap("tonearm", "http", |mut caller: Caller<'_, Host>, ptr: i32, len: i32| -> Result<i32, wasmi::Error> {
            let mem = memory(&caller)?;
            let raw = read(mem.data(&caller), ptr, len)?.to_vec();
            let reply = serde_json::to_vec(&http(caller.data_mut(), &raw)).map_err(|e| wasmi::Error::new(e.to_string()))?;
            let n = reply.len() as i32;
            caller.data_mut().held = reply;
            Ok(n)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("tonearm", "take", |mut caller: Caller<'_, Host>, ptr: i32| -> Result<(), wasmi::Error> {
            let mem = memory(&caller)?;
            let held = std::mem::take(&mut caller.data_mut().held);
            let (data, _) = mem.data_and_store_mut(&mut caller);
            write(data, ptr, &held)
        })
        .map_err(|e| e.to_string())?;
    linker
        .func_wrap("tonearm", "log", |caller: Caller<'_, Host>, ptr: i32, len: i32| -> Result<(), wasmi::Error> {
            let mem = memory(&caller)?;
            let line = String::from_utf8_lossy(read(mem.data(&caller), ptr, len.min(4096))?).into_owned();
            if cfg!(debug_assertions) {
                eprintln!("[add-on] {line}");
            }
            Ok(())
        })
        .map_err(|e| e.to_string())?;

    let instance = linker.instantiate_and_start(&mut store, module).map_err(fail)?;
    let mem = instance.get_memory(&store, "memory").ok_or_else(|| explain(&wasmi::Error::new("no memory")))?;
    let alloc = instance.get_typed_func::<i32, i32>(&store, "tonearm_alloc").map_err(fail)?;
    let run = instance.get_typed_func::<(i32, i32), i64>(&store, "tonearm_call").map_err(fail)?;
    let input = serde_json::to_vec(call).map_err(|e| e.to_string())?;
    let len = i32::try_from(input.len()).map_err(|e| e.to_string())?;
    let at = alloc.call(&mut store, len).map_err(fail)?;
    write(mem.data_mut(&mut store), at, &input).map_err(fail)?;
    let packed = run.call(&mut store, (at, len)).map_err(fail)? as u64;
    let (ptr, n) = ((packed >> 32) as u32 as i32, (packed & 0xffff_ffff) as u32 as i32);
    let out = read(mem.data(&store), ptr, n).map_err(fail)?;
    let reply: Reply = serde_json::from_slice(out).map_err(|e| trf("This add-on answered something unreadable: {e}", &[("e", &e)]))?;
    match (reply.result, reply.error) {
        (_, Some(e)) => Err(e),
        (Some(v), None) => Ok(v),
        (None, None) => Ok(Value::Null),
    }
}

fn memory(caller: &Caller<'_, Host>) -> Result<Memory, wasmi::Error> {
    caller.get_export("memory").and_then(Extern::into_memory).ok_or_else(|| wasmi::Error::new("no memory"))
}

fn span(size: usize, ptr: i32, len: i32) -> Result<std::ops::Range<usize>, wasmi::Error> {
    let (start, len) = (ptr as u32 as usize, len as u32 as usize);
    if len > MAX_MESSAGE {
        return Err(wasmi::Error::new("message too large"));
    }
    match start.checked_add(len) {
        Some(end) if end <= size => Ok(start..end),
        _ => Err(wasmi::Error::new("out of bounds")),
    }
}

fn read(data: &[u8], ptr: i32, len: i32) -> Result<&[u8], wasmi::Error> {
    Ok(&data[span(data.len(), ptr, len)?])
}

fn write(data: &mut [u8], ptr: i32, bytes: &[u8]) -> Result<(), wasmi::Error> {
    let len = i32::try_from(bytes.len()).map_err(|e| wasmi::Error::new(e.to_string()))?;
    let r = span(data.len(), ptr, len)?;
    data[r].copy_from_slice(bytes);
    Ok(())
}

/// A trap or a failed link, in words for the user.
fn explain(e: &wasmi::Error) -> String {
    match e.as_trap_code() {
        Some(wasmi::TrapCode::OutOfFuel) => tr("The add-on took too long and was stopped.").into(),
        Some(code) => trf("The add-on stopped with an error ({code}).", &[("code", &code)]),
        None => trf("The add-on couldn't run: {e}", &[("e", &e)]),
    }
}

fn reply_error(e: impl Into<String>) -> HttpReply {
    HttpReply { response: None, error: Some(e.into()) }
}

/// One request an add-on asked for: made if it may, else why not.
fn http(host: &mut Host, raw: &[u8]) -> HttpReply {
    let req: HttpRequest = match serde_json::from_slice(raw) {
        Ok(r) => r,
        Err(e) => return reply_error(format!("unreadable request: {e}")),
    };
    let method = req.method.to_ascii_uppercase();
    if !["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"].contains(&method.as_str()) {
        return reply_error(format!("method {method} isn't allowed"));
    }
    let Some(to) = origin(&req.url) else { return reply_error(format!("{} isn't a web address", req.url)) };
    if !host.allowed.contains(&to) {
        return reply_error(format!("not allowed to reach {to}: it isn't in the add-on's settings or manifest"));
    }
    if let Some((name, _)) = req.headers.iter().find(|(_, v)| !v.bytes().all(|b| b == b'\t' || (b' '..=b'~').contains(&b))) {
        return reply_error(format!("the {name} header can only hold ASCII letters, digits, spaces and symbols"));
    }
    host.requests += 1;
    if host.requests > MAX_REQUESTS {
        return reply_error("too many requests in one call");
    }
    let Some(left) = MAX_TIME.checked_sub(host.started.elapsed()) else { return reply_error("out of time") };
    let timeout = Duration::from_secs(u64::from(req.timeout_secs.unwrap_or(30).clamp(1, 120))).min(left);
    match send(&host.user_agent, &method, &req, timeout) {
        Ok(r) => HttpReply { response: Some(r), error: None },
        Err(e) => reply_error(e),
    }
}

fn send(user_agent: &str, method: &str, req: &HttpRequest, timeout: Duration) -> Result<HttpResponse, String> {
    use ureq::tls::{TlsConfig, TlsProvider};
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(TlsConfig::builder().provider(TlsProvider::NativeTls).build())
        .timeout_connect(Some(Duration::from_secs(10).min(timeout)))
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        // A redirect could lead anywhere: the add-on gets the 3xx and asks again if it may.
        .max_redirects(0)
        .max_redirects_will_error(false)
        .user_agent(user_agent)
        .build()
        .into();
    let headers: Vec<&(String, String)> = req.headers.iter().filter(|(k, _)| !RESERVED_HEADERS.contains(&k.to_ascii_lowercase().as_str())).take(50).collect();
    macro_rules! with_headers {
        ($b:expr) => {{
            let mut b = $b;
            for (k, v) in &headers {
                b = b.header(k.as_str(), v.as_str());
            }
            b
        }};
    }
    let body = req.body.clone().unwrap_or_default();
    let result = match method {
        "GET" => with_headers!(agent.get(&req.url)).call(),
        "HEAD" => with_headers!(agent.head(&req.url)).call(),
        "DELETE" => with_headers!(agent.delete(&req.url)).call(),
        "POST" => with_headers!(agent.post(&req.url)).send(body.as_bytes()),
        "PUT" => with_headers!(agent.put(&req.url)).send(body.as_bytes()),
        _ => with_headers!(agent.patch(&req.url)).send(body.as_bytes()),
    };
    let mut resp = result.map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let headers = resp.headers().iter().filter_map(|(k, v)| Some((k.as_str().to_ascii_lowercase(), v.to_str().ok()?.to_string()))).collect();
    let body = resp.body_mut().with_config().limit(MAX_BODY).read_to_vec().map_err(|e| e.to_string())?;
    Ok(HttpResponse { status, headers, body: String::from_utf8_lossy(&body).into_owned() })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// Escapes every byte for a WAT string.
    fn wat_str(s: &str) -> String {
        s.bytes().map(|b| format!("\\{b:02x}")).collect()
    }

    fn manifest(id: &str) -> String {
        format!(r#"{{"protocol":1,"id":"{id}","name":"Sample","version":"1.0","network":["https://allowed.example"],"provides":["search"]}}"#)
    }

    /// An add-on that answers every call with an empty search.
    pub fn sample() -> Vec<u8> {
        let reply = r#"{"result":{"sections":[]}}"#;
        wat::parse_str(format!(
            r#"(module
              (memory (export "memory") 1)
              (data (i32.const 16) "{reply}")
              (func (export "tonearm_alloc") (param i32) (result i32) (i32.const 1024))
              (func (export "tonearm_call") (param i32 i32) (result i64)
                (i64.or (i64.shl (i64.const 16) (i64.const 32)) (i64.const {n})))
              (@custom "tonearm-addon" "{manifest}"))"#,
            reply = wat_str(reply),
            n = reply.len(),
            manifest = wat_str(&manifest("sample")),
        ))
        .unwrap()
    }

    /// An add-on whose every call makes `request` and answers `{"result": <the reply>}`.
    fn fetcher(request: &str) -> Vec<u8> {
        wat::parse_str(format!(
            r#"(module
              (import "tonearm" "http" (func $http (param i32 i32) (result i32)))
              (import "tonearm" "take" (func $take (param i32)))
              (memory (export "memory") 2)
              (global $heap (mut i32) (i32.const 65536))
              (data (i32.const 0) "{req}")
              (data (i32.const 4096) "{{\"result\":")
              (func (export "tonearm_alloc") (param i32) (result i32)
                (local $p i32)
                (local.set $p (global.get $heap))
                (global.set $heap (i32.add (global.get $heap) (local.get 0)))
                (local.get $p))
              (func (export "tonearm_call") (param i32 i32) (result i64)
                (local $n i32)
                (local.set $n (call $http (i32.const 0) (i32.const {len})))
                (call $take (i32.const 4106))
                (i32.store8 (i32.add (i32.const 4106) (local.get $n)) (i32.const 125))
                (i64.or (i64.shl (i64.const 4096) (i64.const 32)) (i64.extend_i32_u (i32.add (local.get $n) (i32.const 11)))))
              (@custom "tonearm-addon" "{manifest}"))"#,
            req = wat_str(request),
            len = request.len(),
            manifest = wat_str(&manifest("fetcher")),
        ))
        .unwrap()
    }

    fn run(wasm: &[u8], allowed: Vec<Origin>) -> Result<Value, String> {
        let a = super::super::read(wasm)?;
        call(&a.module, a.id(), allowed, &Call { method: "search".into(), ..Default::default() })
    }

    #[test]
    fn answers_a_call() {
        assert_eq!(run(&sample(), vec![]).unwrap(), serde_json::json!({"sections": []}));
    }

    /// A one-shot HTTP server on a free port: answers `body` to the first request.
    fn serve(body: &'static str) -> (u16, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut c, _) = listener.accept().unwrap();
            let mut buf = vec![0u8; 8192];
            let n = c.read(&mut buf).unwrap();
            let got = String::from_utf8_lossy(&buf[..n]).into_owned();
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
            got
        });
        (port, handle)
    }

    #[test]
    fn reaches_only_allowed_origins() {
        let (port, server) = serve(r#"{"ok":true}"#);
        let url = format!("http://127.0.0.1:{port}/find?q=x");
        let req = format!(r#"{{"method":"GET","url":"{url}","headers":[["X-Token","abc"],["Host","evil.example"]]}}"#);
        let wasm = fetcher(&req);

        // Not allowed: no request leaves.
        let denied = run(&wasm, vec![origin("https://allowed.example").unwrap()]).unwrap();
        assert!(denied["error"].as_str().unwrap().starts_with("not allowed to reach http://127.0.0.1:"), "{denied}");

        let ok = run(&wasm, vec![origin(&url).unwrap()]).unwrap();
        assert_eq!(ok["response"]["status"], 200);
        assert_eq!(ok["response"]["body"], r#"{"ok":true}"#);
        let seen = server.join().unwrap();
        assert!(seen.starts_with("GET /find?q=x HTTP/1.1"), "{seen}");
        assert!(seen.to_ascii_lowercase().contains("x-token: abc"));
        // The app sets the host, whatever the add-on says.
        assert!(!seen.contains("evil.example"));
        assert!(seen.contains("Tonearm/"));
    }

    #[test]
    fn header_values_must_be_plain_ascii() {
        let wasm = fetcher(r#"{"method":"GET","url":"https://allowed.example/","headers":[["X-Api-Key","schlüssel"]]}"#);
        let r = run(&wasm, vec![origin("https://allowed.example").unwrap()]).unwrap();
        assert_eq!(r["error"], "the X-Api-Key header can only hold ASCII letters, digits, spaces and symbols", "{r}");
    }

    #[test]
    fn runaway_add_ons_are_stopped() {
        let spin = wat::parse_str(format!(
            r#"(module (memory (export "memory") 1)
              (func (export "tonearm_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "tonearm_call") (param i32 i32) (result i64) (loop $l (br $l)) (i64.const 0))
              (@custom "tonearm-addon" "{}"))"#,
            wat_str(&manifest("spin"))
        ))
        .unwrap();
        let started = Instant::now();
        assert_eq!(run(&spin, vec![]).unwrap_err(), "The add-on took too long and was stopped.");
        assert!(started.elapsed() < Duration::from_secs(60));

        // Memory beyond the budget isn't there to take.
        let greedy = wat::parse_str(format!(
            r#"(module (memory (export "memory") 1)
              (func (export "tonearm_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "tonearm_call") (param i32 i32) (result i64)
                (if (i32.eq (memory.grow (i32.const 4096)) (i32.const -1)) (then unreachable))
                (i64.const 0))
              (@custom "tonearm-addon" "{}"))"#,
            wat_str(&manifest("greedy"))
        ))
        .unwrap();
        assert!(run(&greedy, vec![]).unwrap_err().starts_with("The add-on stopped with an error"));

        // A reply pointing outside its memory is refused, not read.
        let liar = wat::parse_str(format!(
            r#"(module (memory (export "memory") 1)
              (func (export "tonearm_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "tonearm_call") (param i32 i32) (result i64) (i64.const 0x0000fff0_00001000))
              (@custom "tonearm-addon" "{}"))"#,
            wat_str(&manifest("liar"))
        ))
        .unwrap();
        assert!(run(&liar, vec![]).is_err());
    }

    #[test]
    fn add_ons_get_only_what_tonearm_gives() {
        let wants_more = wat::parse_str(format!(
            r#"(module (import "wasi_snapshot_preview1" "fd_write" (func (param i32 i32 i32 i32) (result i32)))
              (memory (export "memory") 1)
              (func (export "tonearm_alloc") (param i32) (result i32) (i32.const 0))
              (func (export "tonearm_call") (param i32 i32) (result i64) (i64.const 0))
              (@custom "tonearm-addon" "{}"))"#,
            wat_str(&manifest("files"))
        ))
        .unwrap();
        assert!(super::super::read(&wants_more).err().unwrap().contains("wasi_snapshot_preview1.fd_write"));
    }

    /// The add-on built from `TONEARM_ADDON_TEST_WASM`, called with the settings in
    /// `TONEARM_ADDON_TEST_SETTINGS` (JSON) for `TONEARM_ADDON_TEST_METHOD` (default `check`)
    /// and `TONEARM_ADDON_TEST_QUERY`. Skipped without them.
    #[test]
    fn live_addon() {
        let Ok(path) = std::env::var("TONEARM_ADDON_TEST_WASM") else { return };
        let a = super::super::read(&std::fs::read(path).unwrap()).unwrap();
        let settings: std::collections::BTreeMap<String, Value> = serde_json::from_str(&std::env::var("TONEARM_ADDON_TEST_SETTINGS").unwrap_or_else(|_| "{}".into())).unwrap();
        let method = std::env::var("TONEARM_ADDON_TEST_METHOD").unwrap_or_else(|_| "check".into());
        let params = serde_json::json!({"query": std::env::var("TONEARM_ADDON_TEST_QUERY").unwrap_or_default()});
        let allowed = super::super::allowed(&a.manifest, &settings);
        let started = Instant::now();
        let r = call(&a.module, a.id(), allowed, &Call { method, params, settings, locale: "en".into() });
        eprintln!("{} in {:?}:\n{}", a.manifest.name, started.elapsed(), serde_json::to_string_pretty(&r).unwrap());
        assert!(r.is_ok(), "{r:?}");
    }
}
