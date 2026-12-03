# Tonearm add-ons

An add-on adds a feature to Tonearm without being part of it: for example, finding music on a
service you run and having it fetched into your library. Tonearm works the same without any.
This page is for people who write one. The protocol's types and the glue for Rust are the
[`tonearm-addon`](../addon-sdk) crate, under MIT or Apache-2.0, so an add-on can be under any
license.

## What an add-on is

One WebAssembly module (`wasm32-unknown-unknown`), shared as a file ending in
`.tonearm-addon` (or `.wasm`). Its manifest is inside it, in a custom section named
`tonearm-addon`, so Tonearm reads who it is and what it may do before running any of its code.
Users install it under Settings → Add-ons, with the Open dialog or by dropping the file there,
after seeing its name, author, description and the addresses it may reach. Tonearm keeps the
file in its data folder (`addons/<id>.wasm`); installing a module with the same id again updates
it and keeps its settings.

## The sandbox

WebAssembly can only compute. Everything else an add-on does goes through the three functions
Tonearm gives it, so it can't read files, start programs, see the user's Navidrome account or
another add-on's settings. In particular:

- **Network:** an add-on asks Tonearm to make HTTP requests, and Tonearm makes only those to
  the origins (scheme, host and port) its manifest lists under `network`, or that the user typed
  into one of its `url` settings marked `"network": true`. Redirects aren't followed: the add-on
  gets the 3xx and asks again, if it may. The app sets `Host`, `Content-Length`, `Connection`
  and the user agent itself. Header values hold printable ASCII only (letters, digits, spaces
  and symbols): a request with anything else, such as `ü` or `€`, gets an error and isn't sent.
- **Budgets per call:** about four billion WebAssembly instructions, 128 MB of memory, 40
  requests, 120 seconds a request and five minutes in all. A call that runs out is stopped and
  the user sees why.
- **Each call starts fresh:** Tonearm instantiates the module for every call and drops it after,
  so nothing survives between calls but the settings.
- **Secrets** (settings of kind `secret`) are kept in the system's keychain and handed to the
  add-on only for its calls.

## Manifest

```json
{
  "protocol": 1,
  "id": "my-addon",
  "name": "My Add-on",
  "version": "1.0.0",
  "author": "Your name",
  "description": "One sentence: what it adds.",
  "homepage": "https://example.com/my-addon",
  "settings": [
    { "key": "url", "label": "Address", "kind": "url", "placeholder": "https://…", "help": "Where your server answers.", "network": true },
    { "key": "token", "label": "API key", "kind": "secret" },
    { "key": "lossless", "label": "Prefer lossless", "kind": "switch" }
  ],
  "network": ["https://musicbrainz.org"],
  "provides": ["search", "activity", "check", "page"],
  "sidebar": true,
  "icon": "download",
  "search_tabs": [
    { "id": "songs", "label": "Songs" },
    { "id": "albums", "label": "Albums" },
    { "id": "artists", "label": "Artists" }
  ],
  "page_tabs": [
    { "id": "queue", "label": "Queue" },
    { "id": "playlists", "label": "Playlists" }
  ]
}
```

- `id`: lower-case letters, digits, `-` and `_`, at most 40; unique among add-ons.
- `settings[].kind`: `text`, `url`, `secret` or `switch`. Only a `url` may be `network`.
- `provides`: what Tonearm calls it for, below. Tonearm checks the manifest when installing and
  refuses one it can't honour (a newer `protocol`, an invalid origin, a duplicate key).
- `sidebar` (optional): adds the add-on to Tonearm's sidebar (`icon`: `"download"`, `"server"`,
  `"playlist"`, `"radio"`, `"queue"`, `"search"`, `"songs"`, `"album"`, `"artist"`).
- `search_tabs` (optional): tabs shown under the add-on's heading on the search page, defaulting
  to the first. Tonearm passes the active tab's `id` as `params.tab` to `search`.
- `page_tabs` (optional): tabs shown on the add-on's own page when `provides` includes `page`.
  Tonearm appends a *Settings* tab automatically.

## Calls

Tonearm calls an add-on with a JSON object and gets one back:

```json
{ "method": "search", "params": { "query": "…" }, "settings": { "url": "…", "token": "…", "lossless": true }, "locale": "de" }
```

The answer is `{ "result": … }`, or `{ "error": "words for the user" }`. `locale` is the
interface's language, for an add-on that speaks several.

| Method | When | `params` | `result` |
| --- | --- | --- | --- |
| `search` | The user presses *Search &lt;name&gt;* (or switches search tab) on the search page | `query`, and `tab` when `search_tabs` is set | `SearchResults`: `sections` of `items`, and an optional `note` |
| `action` | The user presses one of an item's buttons | `action` (its id), `item` (as the add-on gave it) | `ActionResult`: a `message` to show, and optional replacement `results` (shown with a *Back* button) |
| `activity` | Every five seconds while the add-on's page shows (when `page` isn't provided) | none | `Activity`: `items` with a `state` (`waiting`, `working`, `done`, `failed`), and an optional `note` |
| `page` | When one of the add-on's `page_tabs` is opened or refreshes | `tab` | `Page`: `note`, top-level `actions`, `forms`, `sections` of `items` (with optional `state`), and `refresh_secs` |
| `submit` | When a form or top-level button on `page` is pressed | `form`, `action`, `values` | `ActionResult`: a `message` to show |
| `check` | The user presses *Check* on the add-on's page | none | `CheckResult`: a `message` ("Connected as …") |

An item has an `id`, a `kind` (`song`, `album`, `artist` or `other`), a `title`, an optional
`subtitle`, `detail` and `duration` (seconds), its buttons (`actions`: `id`, `label`,
`primary`) and `data`, which is the add-on's own and comes back with an action. The crate's
documentation has every field.

## The functions Tonearm gives

In the import module `tonearm`:

- `http(ptr: i32, len: i32) -> i32`: makes the request (an `HttpRequest` as JSON at `ptr`)
  and returns the length of the reply (an `HttpReply`: the `response`, or an `error` such as
  "not allowed to reach …").
- `take(ptr: i32)`: copies that reply to `ptr`, where the add-on made room for it.
- `log(ptr: i32, len: i32)`: a line for development builds' output.

The add-on exports `memory`, `tonearm_alloc(len: i32) -> i32` (room for the call) and
`tonearm_call(ptr: i32, len: i32) -> i64` (the reply's address in the high 32 bits, its length
in the low 32).

## Writing one in Rust

```toml
# Cargo.toml
[lib]
crate-type = ["cdylib", "rlib"]

[dependencies]
tonearm-addon = { git = "https://github.com/Perorbis/tonearm" }
serde_json = "1"
```

```rust
use tonearm_addon::*;

tonearm_addon::manifest!("../addon.json");

pub struct Mine;
tonearm_addon::export!(Mine);

impl Addon for Mine {
    fn search(&self, cx: &Context, query: &str) -> Result<SearchResults, String> {
        let url = format!("{}/find?q={}", cx.setting("url").trim_end_matches('/'), encode(query));
        let found: serde_json::Value = cx.get_json(&url, &[("authorization", &format!("Bearer {}", cx.setting("token")))])?;
        // … turn `found` into sections of items
        Ok(SearchResults::default())
    }
}
```

```sh
rustup target add wasm32-unknown-unknown
cargo build --release --target wasm32-unknown-unknown
cp target/wasm32-unknown-unknown/release/my_addon.wasm my-addon.tonearm-addon
```

Test it as an ordinary crate: `tonearm_addon::mock_http` stands in for the network, and
`tonearm_addon::handle` answers a call as Tonearm would make it. To run the built module inside
Tonearm's sandbox from a checkout of Tonearm:

```sh
TONEARM_ADDON_TEST_WASM=my-addon.tonearm-addon \
TONEARM_ADDON_TEST_SETTINGS='{"url": "https://…", "token": "…"}' \
TONEARM_ADDON_TEST_METHOD=search TONEARM_ADDON_TEST_QUERY='…' \
cargo test live_addon -- --nocapture
```

Keep the module small (`opt-level = "s"`, `lto = true`, `panic = "abort"`): Tonearm refuses
modules over 32 MB.
