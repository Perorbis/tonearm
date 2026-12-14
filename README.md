# Tonearm

A native music player for your [Navidrome](https://www.navidrome.org) server, for macOS and
Windows. It plays your library in its original quality, takes little memory, and is built on
[Rune](https://github.com/anomalyco/rune), a GPU-drawn Rust UI framework: no web view, no
Electron.

![Album](docs/album.png)

## What it does

- **Original quality.** Songs stream untouched (`format=raw`, no transcoding) and decode
  losslessly: FLAC, ALAC, WAV, AIFF, MP3, AAC, Vorbis and Opus. 16- and 24-bit samples convert to
  32-bit float exactly.
- **Or less data, when you want it.** Settings → Streaming quality has the server transcode to
  Opus (192 to 64 kbps) or MP3 (320 to 128 kbps): Opus at 128 kbps is about 58 MB an hour
  instead of up to 300 MB for lossless files. **On mobile internet it switches by itself**
  (Opus 128 kbps by default): macOS and Windows say when a connection is metered (a phone's
  hotspot, mobile data, a capped network), and Tonearm streams the smaller format until it isn't.
- **Bit-perfect on Windows too:** exclusive mode (Settings, Windows) takes the device for
  Tonearm alone and opens it at each song's rate and bit depth, past the Windows mixer; when the
  device refuses, it falls back to shared mode.
- **Bit-perfect where the hardware allows.** On macOS the output device switches to each song's
  sample rate (44.1, 48, 96, 192 kHz…), so nothing is resampled; at 100% volume with ReplayGain
  off, the samples reach the DAC as they are in the file. The player bar's dot turns green and
  says *Bit-perfect* when that holds. Where a device can't run at the song's rate (Windows
  shared mode mixes at one rate), Tonearm resamples once, in high quality (FFT, `rubato`).
- **Gapless.** The next song is lined up while the current one plays and follows it sample for
  sample: live albums and DJ mixes play without a gap, encoder delay and padding are trimmed.
- **Little memory, or as much as you like.** Downloads go to a temporary file, not to memory,
  so a 200 MB hi-res FLAC costs kilobytes of RAM; the audio ring holds ¾ s. Cover art is fetched
  at the size it's shown, cached on disk (up to 500 MB, the least recently used go first) and
  held in memory under a budget (40 MB by default, up to 8 GB in Settings). Settings can also stream songs into memory instead of disk, and download
  the next 1 to 50 songs ahead. Lists build only the rows on screen, and an idle window draws
  nothing.
- **Offline downloads:** download an album or a playlist (the button on its page, or its menu)
  to keep it on disk, as the original files or as Opus to save space. Downloads play from disk
  before the network, and when the server can't be reached Tonearm opens on them.
- **Crossfade** (2 to 12 seconds), never between songs of the same album, so live records and
  mixes stay gapless.
- **Headphone EQ:** search 5,000+ headphones and earphones measured by
  [AutoEq](https://github.com/jaakkopasanen/AutoEq) and apply the correction, pick a built-in
  preset, or import a ParametricEQ.txt; it runs in the audio callback, so changes are heard at
  once, and off it touches nothing.
- **Cast to speakers:** the speaker button in the player bar lists the AirPlay, Chromecast and
  UPnP/DLNA speakers on the network (it looks only while the list is open). Chromecast and UPnP
  speakers fetch each song from the server themselves (originals where they can play them, else
  MP3 320), so the server must be reachable from them; Tonearm keeps the queue, radio, scrobbles
  and history going and follows along. AirPlay speakers get the sound from Tonearm (lossless
  16-bit/44.1 kHz ALAC, about two seconds behind, as AirPlay works), so gapless, crossfade and the
  EQ apply. Speakers that need **AirPlay 2** (a Mac's AirPlay Receiver, speakers that ask for a
  code) get AirPlay 2: Tonearm pairs with them as an iPhone does (HomeKit pairing, encrypted audio).
  When a speaker shows a code (or asks for its AirPlay password), the speaker list asks for it
  once; Tonearm keeps the pairing in `airplay.json` in its settings folder. Speakers that take
  only AirPlay 1 with a password aren't supported.
- **Sleep timer:** stop after 15 minutes to 1½ hours (fading out), or at the end of the song or
  the album.
- **Several servers:** sign in to more than one Navidrome and switch between them in Settings or
  quick navigation.
- **Quick navigation** (<kbd>⌘/Ctrl</kbd>+<kbd>K</kbd>): type to jump to any page, playlist,
  album, artist or song, switch servers, or run an action (play, shuffle, sleep timer…).
- **Drag and drop:** drag a song by its grip (or an album by its cover) onto a playlist in the
  sidebar or into the queue; reorder the queue, and a playlist in its own order.
- **Share links:** "Copy Share Link" on a song, album or playlist makes a public link with the
  server (Navidrome needs `ND_ENABLESHARING=true`).
- **Your library:** Home (continue listening, recently played and added, most played, favorites,
  discover), Albums (nine sorts, infinite scroll), Artists (with radio, top songs, similar
  artists and biography), Songs, Genres, Favorites and Playlists.
- **Search** across artists, albums, playlists (by name) and songs as you type.
- **Queue:** add to the front or end of the queue (from a song's hover buttons or menu), play a
  song from the button over its cover or number, remove, clear, shuffle (and back to the original order),
  repeat all and one, and save what's in it as a playlist. The queue and position sync with the
  server, so you can resume on another device (and Tonearm resumes yours at launch).
- **Radio from any song or artist:** the server's similar songs, topped up from the artist and
  the genre, and extended automatically as it plays.
- **Playlist folders:** sort playlists into folders in the sidebar, and folders into folders:
  drag a playlist or folder onto a folder (or onto PLAYLISTS to take it out), or use its menu →
  Move to Folder. Open and close them, rename them, make a playlist or folder right in one.
  Folders are kept on this computer, per server account, since Navidrome has none.
- **Your sidebar:** hide pages or the playlists (right-click → Hide from Sidebar) and reorder them
  in Settings → Sidebar; hidden pages stay a ⌘/Ctrl+K or shortcut away.
- **Last.fm and ListenBrainz:** Settings → Integrations connects your Navidrome account to them,
  so the server scrobbles every song Tonearm reports. Last.fm opens in the browser to allow it;
  ListenBrainz takes your user token. Tonearm asks for your Navidrome password once to sign in to
  Navidrome's own API and never stores it.
- **Lyrics from LRCLIB:** when the server has no lyrics for a song, Tonearm can look them up on
  lrclib.net (off by default; sends only the title, artist, album and length).
- **Open on Last.fm and MusicBrainz** from an album's or artist's menu (MusicBrainz pages when the
  tags carry MusicBrainz ids, a search when they don't).
- **Smart playlists:** Navidrome's smart playlists (`.nsp` files) are marked as such, refresh on
  each visit and stay read-only, as do other people's playlists.
- **Listening history:** every song played past its halfway mark (or four minutes) is kept on
  this computer, by day, on the History page; pause or clear it there or in Settings.
- **Song info:** a song's menu → Song Info (<kbd>⌘/Ctrl</kbd>+<kbd>I</kbd> for the one that
  plays) says its format, bit rate, size and ReplayGain, how often and when it was last played,
  when it joined the library and where its file is.
- **Library management:** favorite songs, albums and artists; rate songs, albums and artists 1–5 stars; create,
  rename and delete playlists (deleting asks first) and add or remove songs; a song a playlist
  already has isn't added twice unless you say so, and a playlist's menu removes the songs that
  are in it twice; sort a playlist's view (title, artist,
  album, duration, year, recently added, most played, rating) or reverse it, without changing the
  playlist; ask the server to rescan.
- **Statistics:** what you've played on this computer, over all the time you've used Tonearm
  there: hours listened, this week against the last, songs played and skipped, day streaks, the
  longest session, the busiest day and favourite hour, the last 30 days, listening by time of day
  and weekday, and the most played songs, playlists (how often each was started), albums, artists
  and genres. Every song heard is kept in a small log on this computer (it begins with what the
  History already holds, follows the History's pause switch and can be cleared on its own). Also
  the library in numbers from the server (albums, artists, songs, hours, plays, the years it
  spans), its most played albums and artists, albums by decade, the biggest genres, this
  session's listening, and where memory and disk go.
- **Tonearm Sync (add-on):** connect Settings → Tonearm Sync to a sync server and the
  Statistics page counts every computer you use (switch between *This computer* and *All
  computers*), and the server shows them on the web. Each computer sends its own listening log
  and keeps a copy of the others', so the numbers are there offline too. Without it, nothing
  leaves the computer. `docs/sync-api.md` is the API. With a Tonearm Sync account, also:
  - **Settings that follow you:** theme, language, EQ, crossfade, ReplayGain, shortcuts, the
    sidebar, playlist folders and sorting, newest change wins per setting. What belongs to one
    computer (output device, memory, streaming quality, downloads) stays there.
  - **Recaps:** weekly, monthly and yearly, each switched on by itself; on the web, on the
    Statistics page, by email if you like, and shareable with a public link.
  - **Remote control:** your phone (the browser at `<server>/remote` today, the phone app later)
    sees what plays and plays, pauses, skips, seeks and sets the volume. Off by default.
  - **Listen together:** start a session and share its code; whoever joins hears what you play,
    in step, from their own Navidrome server (the same song by id on the same server, found by
    title and artist on another).
- **Add-ons:** features others make, installed from a `.tonearm-addon` file under Settings →
  Add-ons, for example finding music on a service you run and having it fetched into your
  library: the search page then offers to ask the add-on, and its page shows its settings and
  what it's doing. Add-ons run sandboxed (WebAssembly): they can't read your files or your
  Navidrome password, and reach only the addresses they show before you install them.
  [docs/addons.md](docs/addons.md) says how to write one.
- **Now Playing:** the cover large on a wash of its colours, with synced lyrics that follow
  the song (click a line to jump to it) or what's up next.
- **Fits any window:** below about 1080 points wide the sidebar becomes a rail of icons (search
  moves to the top bar, playlists into a menu), the queue floats over the page instead of
  squeezing it, the player bar drops the format readout, and Now Playing sizes the cover to the
  height there is.
- **Looks like the music:** the accent colour follows the cover that plays; light and dark
  themes follow the system.
- **System integration:** media keys, Now Playing in macOS Control Center, the Windows media
  overlay, scrobbling (play counts, Last.fm via the server), native context menus.
- **In your language:** English, Deutsch, Español, Français, Italiano, Nederlands, Português and
  Svenska, following the system unless Settings → Language says otherwise.
- **Credentials stay safe:** the password is never stored, only the salted Subsonic token, in
  the macOS Keychain or the Windows Credential Manager.

Keys (all of them can be changed in Settings → Keyboard shortcuts): <kbd>Space</kbd> play/pause, <kbd>⌘/Ctrl</kbd>+<kbd>←</kbd>/<kbd>→</kbd> previous/next,
<kbd>←</kbd>/<kbd>→</kbd> seek 10 s, <kbd>⌘/Ctrl</kbd>+<kbd>↑</kbd>/<kbd>↓</kbd> volume,
<kbd>⌘/Ctrl</kbd>+<kbd>F</kbd> search, <kbd>⌘/Ctrl</kbd>+<kbd>K</kbd> quick navigation, <kbd>⌘/Ctrl</kbd>+<kbd>L</kbd> Now Playing,
<kbd>⌘/Ctrl</kbd>+<kbd>[</kbd>/<kbd>]</kbd> back/forward, <kbd>⌘/Ctrl</kbd>+<kbd>R</kbd> refresh,
<kbd>⌘/Ctrl</kbd>+<kbd>Y</kbd> history, <kbd>⌘/Ctrl</kbd>+<kbd>I</kbd> song info, <kbd>⌘/Ctrl</kbd>+<kbd>U</kbd> queue, <kbd>⌘/Ctrl</kbd>+<kbd>S</kbd> shuffle,
<kbd>⌘/Ctrl</kbd>+<kbd>,</kbd> settings. Double-click a song to play it with the list around it;
right-click anything for more.

## Build

You need [Rust](https://rustup.rs) (stable).

**macOS** (Apple silicon or Intel; builds a universal app):

```sh
packaging/macos/bundle.sh
open target/macos/Tonearm.app
```

The app is signed ad hoc, which runs on the Mac that built it. To share it, set
`SIGN_IDENTITY="Developer ID Application: …"` (and notarize), or have others right-click →
Open the first time.

**Windows** (x64, with the Visual Studio C++ build tools rustup asks for):

```powershell
powershell -ExecutionPolicy Bypass -File packaging/windows-package.ps1
target\windows\Tonearm.exe
```

Or cross-compiled on Linux, as CI does, with [cargo-xwin](https://github.com/rust-cross/cargo-xwin),
clang, lld, llvm and zip: `packaging/windows-cross.sh` (`task build:windows`).

**GitHub Actions** (`.github/workflows/build.yml`) tests and builds Windows on every push, builds
macOS on `v*` tags and manual runs, and attaches `Tonearm-<version>-macos.zip` and
`Tonearm-<version>-windows-x64.zip` to a release for a `v*` tag.

For development, `cargo run` opens the window on macOS, Windows or Linux.

## How it's put together

| Part | Where |
| --- | --- |
| Subsonic/OpenSubsonic client (blocking, on worker threads) | `src/subsonic/` |
| Playback engine: download → decode → convert → device, on one thread | `src/audio/mod.rs` |
| Streaming into a temp file with HTTP range jumps for seeks | `src/audio/source.rs` |
| Decoding (symphonia; Opus through opuscule), gapless trims, exact seeks | `src/audio/decode.rs` |
| The device (cpal), a lock-free ring, flushes without waiting | `src/audio/output.rs` |
| ReplayGain, resampling only when needed, channel layouts | `src/audio/convert.rs` |
| Queue, shuffle and repeat | `src/queue.rs` |
| App state, server calls, playback control | `src/app/` |
| Cover art: disk cache, memory budget, dominant colour | `src/art.rs` |
| Views: pages, player, Now Playing, settings | `src/ui/` |
| Media keys and system Now Playing (souvlaki) | `src/media.rs` |
| Crossfade (in the engine), headphone EQ (in the device callback) | `src/audio/mod.rs`, `src/audio/eq.rs` |
| Windows exclusive mode (WASAPI) | `src/audio/wasapi.rs` |
| Metered-connection detection (Network.framework, Windows connection cost) | `src/network.rs` |
| Offline downloads | `src/offline.rs`, `src/app/downloads.rs` |
| Quick navigation, sleep timer, drag and drop, EQ presets | `src/app/palette.rs`, `sleep.rs`, `drag.rs`, `eq.rs` |
| Song info and the questions asked first (deleting a playlist, adding a song twice) | `src/app/dialogs.rs`, `src/ui/dialogs.rs` |
| Casting: discovery (mDNS, SSDP), Chromecast (Cast v2), UPnP AVTransport | `src/cast/`, `src/app/cast.rs` |
| AirPlay output (RAOP: RTSP, RTP, uncompressed ALAC, timing and resends) | `src/audio/raop.rs` |
| Listening history, keyboard shortcuts | `src/history.rs`, `src/app/shortcuts.rs` |
| Sidebar pages and playlist folders | `src/app/sidebar.rs` |
| Integrations: Navidrome's own API (Last.fm, ListenBrainz links), LRCLIB lyrics | `src/navidrome.rs`, `src/app/integrations.rs`, `src/lrclib.rs` |
| Statistics: the listening log, counting it and the library | `src/listens.rs`, `src/app/stats.rs`, `src/ui/stats.rs` |
| Tonearm Sync: the client, and the server it talks to | `src/stats_sync.rs`, `src/app/stats_sync.rs`, `docs/sync-api.md` |
| Tonearm Sync's premium features: settings, recaps, remote, listening together | `src/cloud.rs`, `src/app/cloud.rs`, `src/app/remote.rs`, `src/app/together.rs` |
| Add-ons: reading and installing them, the sandbox, the pages | `src/addons/`, `src/app/addons.rs`, `src/ui/addons.rs`, `addon-sdk/`, `docs/addons.md` |
| Translations (`tr`/`trf`, a table per language) | `src/i18n/` |

## License

Tonearm is free software: you can redistribute it and change it under the terms of the
[GNU General Public License, version 3](LICENSE) (`GPL-3.0-only`). It comes without any
warranty. Copyright © Perorbis GmbH and the contributors.

Contributions are welcome; [CONTRIBUTING.md](CONTRIBUTING.md) says how, including the
contributor agreement each contributor signs once.

### Third-party notices

Settings → About → Open-source licenses shows the notices of the components compiled into the
app whose licenses require them (MIT, BSD, ISC, Apache-2.0, MPL-2.0, Unicode, CDLA, and the
Inter typeface's OFL); components a license-free option covers (Zlib, CC0, Unlicense, BSL…) are
left out. The same text ships as `THIRD-PARTY-LICENSES.txt` in the app bundle and the Windows zip.
After changing dependencies, regenerate both (CI fails while they're out of date):

```sh
python3 packaging/licenses.py
```

## Tests

```sh
cargo test
```

The live tests run against a Navidrome when these are set (otherwise they skip):

```sh
TONEARM_TEST_SERVER=http://localhost:4533 TONEARM_TEST_USER=admin TONEARM_TEST_PASS=… cargo test
```

They exercise the whole API surface Tonearm uses (stars, ratings, playlists, the play queue),
stream and decode every song in the library, check that a 24-bit FLAC decodes bit for bit as
ffmpeg decodes it (`TONEARM_TEST_REFERENCE=<ffmpeg -f s32le output>`), seek ahead of a download,
and play an album through the queue on a virtual device at 16× speed, checking gapless hand-offs,
the device following each song's sample rate, scrobbles and the queue sync.

`TONEARM_TEST_AIRPLAY=host:port` also plays a song to an AirPlay receiver, such as
shairport-sync in classic mode (`docker run --net host --entrypoint shairport-sync
mikebrady/shairport-sync:classic --port=5011 -m metadata -o stdout > out.raw`), and checks the
clock, pausing and seeking. UPnP is tested against a pretend renderer, and the translation tables
against every string the code marks (`tr`/`trf`).

`TONEARM_VIRTUAL_OUTPUT=<speed>` plays to a virtual device (for machines without sound);
`TONEARM_SYNC=1` with `TONEARM_SERVER`, `_USER` and `_PASS` makes server calls synchronous, for
Rune's headless snapshots: `tonearm --snap home.png --size 1320x860`.
