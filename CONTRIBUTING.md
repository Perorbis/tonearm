# Contributing to Tonearm

Thank you for helping. Bug reports, translations and pull requests are all welcome.

## Before you start

- For anything larger than a fix, open an issue first, so we can agree on the approach.
- Tonearm is free software under the [GPL-3.0](LICENSE). Your contribution is published
  under it too.

## The contributor agreement

Before your first pull request can be merged, you sign the
[Tonearm Contributor Agreement](docs/CLA.md) once, by commenting on the pull request with:

> I have read the Contributor Agreement and I hereby sign it

The agreement gives Perorbis GmbH, which maintains Tonearm, the rights to your contribution,
including the right to offer Tonearm under other licenses as well, for example in app stores
whose terms don't fit the GPL. Tonearm itself stays available under the GPL-3.0. If you
contribute as part of your job, make sure your employer allows it.

## Making a change

You need [Rust](https://rustup.rs) (stable). On Linux, also
`libasound2-dev libxkbcommon-dev libwayland-dev libssl-dev pkg-config`.

```sh
cargo run      # the app
cargo test     # the tests; task check runs everything CI runs
```

- Every string the interface shows goes through `tr`/`trf` and needs a translation in each
  table in `src/i18n/` (a test checks it). Write the English as plainly as the rest of the app.
- After changing dependencies, run `python3 packaging/licenses.py`. New dependencies need a
  license compatible with the GPL-3.0.
- Features that send anything anywhere but the user's own server are off by default and say
  what they send.
- Keep pull requests focused, and describe what changes for the person using Tonearm.
