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
- **Bit-perfect where the hardware allows.** On macOS the output device switches to each song's
  sample rate (44.1, 48, 96, 192 kHz…), so nothing is resampled; at 100% volume with ReplayGain
  off, the samples reach the DAC as they are in the file. The player bar's dot turns green and
  says *Bit-perfect* when that holds. Where a device can't run at the song's rate (Windows
  shared mode mixes at one rate), Tonearm resamples once, in high quality (FFT, `rubato`).
- **Gapless.** The next song is lined up while the current one plays and follows it sample for
  sample: live albums and DJ mixes play without a gap, encoder delay and padding are trimmed.
- **Little memory, or as much as you like.** Downloads go to a temporary file, not to memory,
  so a 200 MB hi-res FLAC costs kilobytes of RAM; the audio ring holds ¾ s. Cover art is fetched
  at the size it's shown, cached on disk and held in memory under a budget (40 MB by default, up
  to 8 GB in Settings). Settings can also stream songs into memory instead of disk, and download
  the next 1 to 50 songs ahead. Lists build only the rows on screen, and an idle window draws
  nothing.
- **Your library:** Home (continue listening, recently played and added, most played, favorites,
  discover), Albums (nine sorts, infinite scroll), Artists (with radio, top songs, similar
  artists and biography), Songs, Genres, Favorites and Playlists.
- **Search** across artists, albums and songs as you type.
- **Queue:** add to the front or end of the queue (from a song's hover buttons or menu), play a
  song from the button over its cover or number, remove, clear, shuffle (and back to the original order),
  repeat all and one. The queue and position sync with the server, so you can resume on another
  device (and Tonearm resumes yours at launch).
- **Radio from any song or artist:** the server's similar songs, topped up from the artist and
  the genre, and extended automatically as it plays.
- **Library management:** favorite songs, albums and artists; rate songs 1–5 stars; create,
  rename and delete playlists and add or remove songs; sort a playlist's view (title, artist,
  album, duration, year, recently added, most played, rating) or reverse it, without changing the
  playlist; ask the server to rescan.
- **Statistics:** the library in numbers (albums, artists, songs, hours, plays), the most played
  albums and artists, albums by decade, the biggest genres, this session's listening, and where
  memory and disk go.
- **Now Playing:** the cover large on a wash of its colours, with synced lyrics (click a line to
  jump to it) or what's up next.
- **Looks like the music:** the accent colour follows the cover that plays; light and dark
  themes follow the system.
- **System integration:** media keys, Now Playing in macOS Control Center, the Windows media
  overlay, scrobbling (play counts, Last.fm via the server), native context menus.
- **Credentials stay safe:** the password is never stored, only the salted Subsonic token, in
  the macOS Keychain or the Windows Credential Manager.

Keys: <kbd>Space</kbd> play/pause, <kbd>⌘/Ctrl</kbd>+<kbd>←</kbd>/<kbd>→</kbd> previous/next,
<kbd>←</kbd>/<kbd>→</kbd> seek 10 s, <kbd>⌘/Ctrl</kbd>+<kbd>↑</kbd>/<kbd>↓</kbd> volume,
<kbd>⌘/Ctrl</kbd>+<kbd>F</kbd> search, <kbd>⌘/Ctrl</kbd>+<kbd>L</kbd> Now Playing,
<kbd>⌘/Ctrl</kbd>+<kbd>[</kbd>/<kbd>]</kbd> back/forward, <kbd>⌘/Ctrl</kbd>+<kbd>R</kbd> refresh,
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

**GitHub Actions** (`.github/workflows/build.yml`) builds both on every push and attaches
`Tonearm-<version>-macos.zip` and `Tonearm-<version>-windows-x64.zip` to a release for a `v*`
tag.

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

`TONEARM_VIRTUAL_OUTPUT=<speed>` plays to a virtual device (for machines without sound);
`TONEARM_SYNC=1` with `TONEARM_SERVER`, `_USER` and `_PASS` makes server calls synchronous, for
Rune's headless snapshots: `tonearm --snap home.png --size 1320x860`.
