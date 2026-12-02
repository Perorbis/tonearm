# AGENTS.md: Tonearm

Rules and context for coding agents in this repository.

## What it is

Tonearm is a native music player for Navidrome servers on macOS and Windows, written in Rust
on the GPU-drawn Rune UI framework (no web view). `README.md` describes what it does and how it's
put together. With an account, **Tonearm Sync** adds statistics across computers and premium
features; its server is not in this repository, and `docs/sync-api.md` is the API between them.
The player must always work fully without it. **Add-ons** (`docs/addons.md`) are sandboxed
WebAssembly modules others write; the app must work fully without them too.

Tonearm is free software under the GPL-3.0 (`LICENSE`). Contributions come in under the
contributor agreement (`docs/CLA.md`, signed in the pull request).

## Commands

The standard command layer is in `Taskfile.yml`:

```sh
task test      # cargo test; live tests run with TONEARM_TEST_SERVER/_USER/_PASS
               # (Navidrome) or TONEARM_SYNC_TEST_URL/_TOKEN (a Tonearm Sync server) set
task lint      # the bundled license notices are current
task check     # lint + test, green before every merge
task build     # release build for this system
```

On Linux the app needs `libasound2-dev libxkbcommon-dev libwayland-dev libssl-dev pkg-config`
to build (CI installs them).

## Rules

- **Updates are sacred.** `src/update.rs` holds the feed URLs and the public half of the release
  signing key that every installed copy trusts. Never change `PUBLIC_KEY`, never drop a feed
  that copies in the field still use, and never rename `Tonearm-<version>-<os>` assets or the
  signed comment `tonearm <version> <file>`. A mistake there strands installed copies.
- **Nothing leaves the computer unasked.** Every network feature that sends data anywhere but
  the user's own Navidrome server is off by default and says what it sends (LRCLIB, Tonearm
  Sync).
- **Every string the UI shows** goes through `tr`/`trf` and gets a translation in every table in
  `src/i18n/` (a test checks it).
- After changing dependencies, run `python3 packaging/licenses.py` (CI fails while the notices
  are out of date). New dependencies must be under licenses compatible with the GPL-3.0.
- `docs/sync-api.md` is the contract with the sync server; change it only together with the
  server.
- **Add-ons get nothing the sandbox doesn't give them.** Every capability goes through
  `src/addons/runtime.rs` (network only to allowed origins, budgets per call). The protocol
  (`addon-sdk`, `docs/addons.md`, `PROTOCOL`) only grows compatibly; a breaking change is a new
  protocol number. The SDK stays MIT OR Apache-2.0 so add-ons can be under any license.
- **This repository will be public.** No secrets, internal hostnames, addresses, server
  layouts, people's names or e-mail addresses in code, docs, tests or commit messages. Internal
  operations belong in the private Tonearm Sync repository.
- Don't push to `main`; changes go through pull requests.
