# Tonearm Sync API

The HTTP API between Tonearm and a Tonearm Sync server: the statistics of all of a person's
computers in one place, and with an account the premium features (settings that follow you,
recaps, remote control, listening together). The app's side is `src/stats_sync.rs` (the
listening logs) and `src/cloud.rs` (everything else); the two change with this document.

## How it stores listens

Every Tonearm device keeps its own listening log: one JSON object per listen,
append-only. The only exception is *clear*, which empties the log and starts a new
**generation**, a random string the device picks.

The server holds an exact copy of that log per account, per **library** and per
**device**. A library is a 12-hex-character tag that names the Navidrome server and
user. For each device the server holds `generation`, `count` (the number of listens
it holds) and the listens in order, `seq` 0 to `count - 1`. A device uploads from
where the server's copy ends. Any device can download any other device's log of the
same account.

The server treats a listen as an **opaque JSON object** and stores it unchanged as
jsonb. jsonb keeps the values but not the key order, whitespace or duplicate keys.
The dashboard reads only these keys, and treats a value of the wrong type as absent:

| Key | Meaning |
|---|---|
| `t` | start time, unix seconds |
| `s` | seconds heard |
| `c` | counted as a play (bool; absent means false) |
| `i` | song id |
| `n` | title |
| `a` | artist |
| `ai` | artist id |
| `l` | album |
| `li` | album id |
| `g` | genre |
| `d` | duration, seconds |
| `h` | came from history (bool) |

Example: `{"t":1764150000,"s":200,"c":true,"i":"abc","n":"Song","a":"Artist","l":"Album","d":210}`

## HTTP API v1

Requests and responses are JSON. Every `/v1` route needs `Authorization: Bearer <token>`.
The path ids `library` and `device` must match `^[a-z0-9-]{1,64}$`.

Errors have the body `{"error":"<message>"}`. The exceptions are the push conflict
(409), whose body is described below, and a missing feature (403), which also names
the feature. Status codes:

- **401**: the token is missing or unknown. This check comes before every other one,
  and the response carries `WWW-Authenticate: Bearer`.
- **403**: the account's plan lacks the route's feature (checked right after the
  token, before ids and bodies): `{"error":"not in your plan","feature":"<name>"}`.
  Some routes also answer 403 for something only someone else may do (see below).
- **400**: an id fails validation, a query parameter or body is malformed, or a listen
  is not acceptable.
- **404**: the thing is unknown (see each route).
- **409**: a push does not continue the stored log; a listen-together session is full.
- **413**: a body is over its route's limit (below), or a push carries more than 5000
  listens, or a setting or the settings document is too large.
- **429**: too many pending remote commands, players or hosted sessions.

### Features

Each account has a list of **features**, its plan. Every route group needs one:

| Feature | Routes |
|---|---|
| `stats` | `/v1/libraries/…` (listens and devices) and the `/stats` page |
| `settings` | `/v1/settings` |
| `recaps` | `/v1/recaps…`, the `/recaps` pages, and the scheduler; a shared link stops working without it |
| `remote` | `/v1/remote/…` and the `/remote` page |
| `together` | hosting: `POST /v1/together` and `PUT …/state`. Joining, polling, leaving and ending need only a valid account |

`GET /v1/me` and `/healthz` need none. Which features an account has depends on its
plan.

Body limits per route: listens push 8 MB; settings 2 MB; recap settings, together
create and join, and web remote commands 4 KB; remote and together state 32 KB.

### `GET /healthz`

No authentication. Returns `200 ok` when the database answers, otherwise
`503 database unavailable` (plain text).

### `GET /v1/me`

```json
{"account": "<account name>", "features": ["stats", "settings", "recaps", "remote", "together"]}
```

`features` lists what the account may use, in this order.

### `GET /v1/libraries/{library}/devices`

All devices of the account in this library, ordered by id. An unknown library has no
devices. `updated` is the time of the last successful push, in unix seconds.

```json
{"devices": [{"id": "mac", "name": "Alex's MacBook", "generation": "g1", "count": 1234, "updated": 1764150000}]}
```

### `POST /v1/libraries/{library}/devices/{device}/listens`

Uploads listens. The body may be at most 8 MB and carry at most 5000 listens.

```json
{"name": "Alex's MacBook", "generation": "g1", "from": 0, "listens": [{"t": 1764150000, "s": 200, "c": true}]}
```

- `name` is the device's display name: a string of up to 200 characters, which may
  be empty.
- `generation` is a string of 1 to 128 characters.
- `from` is a non-negative integer: the `seq` of the first listen in `listens`.
- Each listen must be a JSON object. It may be at most 4096 bytes when serialised as
  compact UTF-8 JSON, and it must not contain the character U+0000, which PostgreSQL
  cannot store. Otherwise the push returns 400 and nothing of it is stored; the error
  message names the listen's index (`"listen 3 is 5012 bytes, more than 4096"`).
  Because a log is append-only, a device must never record a listen it could not
  upload.

The server applies the push like this:

1. If the device is unknown, it accepts the push only when `from == 0`, and creates
   the device.
2. If `generation` differs from the stored generation, it accepts the push only when
   `from == 0`. The push replaces all stored listens and sets the new generation. A
   cleared log may be pushed with an empty `listens` array.
3. If the generation is the same, it accepts the push only when `from == count`, and
   appends the listens. An empty `listens` array is allowed; it updates only the name
   and `updated`.
4. Anything else is answered with **409**, carrying what the server holds, so the
   device can resend from the right place:
   ```json
   {"generation": "<stored generation>", "count": 1234}
   ```
   For an unknown device the body is `{"generation": null, "count": 0}`.

On success the server returns **200** with the new state:

```json
{"generation": "g1", "count": 1235}
```

Each push runs in one transaction, and the device row is locked. When two pushes for
the same device arrive at once, one of them gets the conflict, and `seq` stays
gapless.

A device's sync loop, in short: push from the `count` it last saw. On a 409, if the
returned `generation` is its own, push again from the returned `count`. Otherwise,
or when it is `null`, push its whole log from 0.

### `GET /v1/libraries/{library}/devices/{device}/listens?from=N&limit=M`

Downloads a device's listens, starting at `seq` `from` (default 0) and in order. The
response holds at most `limit` listens (default 5000; larger values count as 5000).
A `from` at or beyond `count` returns an empty list. An unknown device returns 404.
`generation`, `count` and `listens` come from one consistent snapshot.

```json
{"generation": "g1", "count": 1234, "listens": [{"t": 1764150000, "s": 200, "c": true}]}
```

To download everything, request pages until `from + listens.length >= count`. If the
`generation` changes between pages, start again from 0.

### `DELETE /v1/libraries/{library}/devices/{device}`

Deletes the device and its listens and returns **204**. It also returns 204 when the
device is already gone.

## Settings sync (feature `settings`)

One JSON document per account, merged key by key; the last writer wins.

### `GET /v1/settings`

```json
{"keys": {"ui.theme": {"value": "dark", "at": 1764150000000, "device": "mac"}}}
```

`value` is any JSON value, `at` the time it was set in ms since the epoch (as the
writing device said), `device` the device that wrote it. Without a document yet:
`{"keys": {}}`.

### `POST /v1/settings`

```json
{"device": "mac", "keys": {"ui.theme": {"value": "dark", "at": 1764150000000}, "eq.preset": {"value": null, "at": 1764150000000}}}
```

The server merges in one transaction with the account's row locked:

- An incoming entry replaces the stored one only if its `at` is greater. On a tie the
  stored entry stays. A key that is not stored yet is always taken.
- An `at` more than 5 minutes ahead of the server's clock is stored as the server's
  now.
- `value: null` means unset. It is stored like any value (a tombstone), so it wins
  against older writes from other devices, and it counts toward the key limit.
- The answer is the whole merged document, the same shape as `GET`.

Limits: keys match `^[a-z0-9_.:-]{1,128}$`; `device` matches the usual id rule;
`at` is a non-negative integer and `value` must be present (400 otherwise). A value
may be at most 64 KB as compact JSON (413) and must not contain U+0000 (400). The
document holds at most 300 keys and at most 1 MB (the compact JSON of `keys`); a write
that would go over either is 413 and changes nothing.

## Recaps (feature `recaps`)

A recap summarises one finished week, month or year of one library, across all its
devices. Accounts opt in per kind.

### `GET /v1/recaps/settings`, `PUT /v1/recaps/settings`

```json
{"weekly": false, "monthly": false, "yearly": false, "email": null, "utc_offset_minutes": 0}
```

`PUT` takes this body (every field required) and answers with what it stored.
`email` is `null` or a plausible address of at most 254 characters (an empty string
counts as `null`); `utc_offset_minutes` is in −840..=840. The server remembers when
each kind was turned on; that moment stays while the kind stays on.

### Periods

In the account's offset, a week runs from Monday 00:00 to the next Monday 00:00;
months and years follow the calendar. `start` and `end` are unix seconds of those
local midnights, `end` exclusive. A listen belongs to the period its start `t` falls
in.

### Scheduler

Every 10 minutes (and once with `tonearm-sync recaps run`), for each account with
the `recaps` feature and a kind on, and each library the account has devices in, the
server makes the recap of the last completed period of each kind that is on. It also
catches up on periods missed while it was down, at most 10 per kind, but never on
periods that ended before the kind was turned on, except the single most recent
completed one. It makes a recap only

- if the period had at least one listen, and
- if no recap of that kind and library exists that covers the middle of the period.
  This makes it unique on account, library, kind and start (also a database
  constraint), and keeps a changed offset from producing a second recap of nearly the
  same week.

Listens synced after a recap was made are not in it.

When the account has an `email` and SMTP is configured, the recap is mailed: the main
numbers and a link to `/recaps/{id}` on `TONEARM_SYNC_PUBLIC_URL`. The server marks a
recap mailed before it hands the mail to the SMTP server, so a restart never sends
twice; a send that fails is retried on later runs for up to 3 days. Recaps made while
SMTP was not configured (or without an email) are never mailed later.

### Recap data

```json
{"secs": 27000, "plays": 117, "listens": 131, "skips": 14, "songs": 12, "artists": 7, "albums": 7,
 "new_songs": 0, "active_days": 7,
 "top_songs": [{"name": "Northern Lights", "sub": "Aurora Fields", "plays": 26, "secs": 6120}],
 "top_artists": [{"name": "Aurora Fields", "sub": "", "plays": 39, "secs": 8640}],
 "top_albums": [{"name": "Polar Hours", "sub": "Aurora Fields", "plays": 39, "secs": 8640}],
 "top_genres": [{"name": "Ambient", "secs": 8640}],
 "by_weekday": [4320, 3420, 4440, 4380, 3840, 3000, 3660],
 "by_hour": [2160, 0, 0, 0, 0, 0, 0, 0, 2760, …],
 "busiest_day": {"day": 1763420400, "secs": 4440},
 "previous_secs": 36500}
```

- All seconds are whole numbers (rounded). `secs` sums `s` over every listen of the
  period; `listens` counts them, `plays` those with `c: true`.
- `skips`: listens with `c` not true, `s < 30` and `d > 30`.
- `songs`, `artists`, `albums`: how many different ones were played (`c: true`), as on
  the dashboard. The `top_*` lists hold up to 10 of them, by plays, then seconds, then
  name; `plays` counts plays, `secs` sums all listens of the entry. `sub` is the artist
  of a song or album, and empty for an artist.
- `top_genres`: up to 5 genres (`g`) by seconds.
- `new_songs`: songs listened to in the period whose first listen ever in the library
  (on any device) falls in the period.
- `active_days`: local days with at least one listen.
- `by_weekday` (Monday first) and `by_hour` (0–23): seconds, by the local time a listen
  started.
- `busiest_day`: the local day with most seconds (`day` is the unix time of its local
  midnight), or `null`.
- `previous_secs`: the seconds of the period before, for the change shown.

### `GET /v1/recaps?library=<id>`

The account's recaps, newest period first, at most 100; `library` is optional.

```json
{"recaps": [{"id": "e93fb802d8342ce4fbb3ffa51fccdbbb", "library": "0123456789ab", "kind": "week",
             "start": 1763247600, "end": 1763852400, "created": 1764165000, "secs": 27000, "plays": 117}]}
```

`kind` is `week`, `month` or `year`; `created` is unix seconds. Ids are 32 hex digits.

### `GET /v1/recaps/{id}`

```json
{"id": "…", "library": "…", "kind": "week", "start": 1763247600, "end": 1763852400,
 "created": 1764165000, "data": {…}, "share": null}
```

`share` is the public link while the recap is shared. An unknown id is 404.

### `POST /v1/recaps/{id}/share`, `DELETE /v1/recaps/{id}/share`

`POST` answers `{"url": "<TONEARM_SYNC_PUBLIC_URL>/r/<token>"}`, the same URL if it is
already shared. The token is 32 random hex digits (128 bits). `DELETE` answers 204;
the old link then answers 404, and sharing again makes a new token. Without
`TONEARM_SYNC_PUBLIC_URL` the URL is the relative path `/r/<token>`.

## Remote control (feature `remote`)

A **player** is Tonearm on a computer, identified by account and device id. It
publishes its state and long-polls for commands; a **remote** (the web page now, a
phone app later) lists players and sends commands. Players and commands are not kept
across a restart of the server: a player publishes its state again and carries on.

### `PUT /v1/remote/players/{device}`

```json
{"name": "Alex's MacBook", "state": {…}}
```

`name` is at most 200 characters; `state` is a JSON object of at most 16 KB, opaque to
the server. Answers `{"ok": true}` and marks the player seen. At most 50 players per
account (429).

The state the app publishes, which the web remote reads:

```json
{"playing": true, "position": 74.2, "duration": 243.0, "volume": 0.7,
 "song": {"id": "…", "title": "…", "artist": "…", "album": "…"},
 "queue": [{"title": "…", "artist": "…"}], "index": 4, "at": 1764165000000}
```

`position` and `duration` are seconds, `volume` 0 to 1, `song` may be `null`. `queue`
is what comes **after** the current song, at most 20 entries; `index` is the current
song's position in the player's whole queue, so `queue[i]` is at `index + 1 + i`.
`at` is when the state was sampled, ms since the epoch; the remote extrapolates
`position` from it while `playing`.

### `GET /v1/remote/players`

```json
{"players": [{"device": "macbook", "name": "Alex's MacBook", "online": true, "seen": 1764165000, "state": {…}}]}
```

`online` means seen (published or polled) within 60 s; `seen` is unix seconds.
Players not seen for 24 h are forgotten.

### `POST /v1/remote/players/{device}/commands`

```json
{"command": "seek", "value": 30.5}
```

`command` is one of `play`, `pause`, `toggle`, `next`, `previous`, `seek` (`value`:
seconds ≥ 0), `volume` (`value`: 0 to 1) or `play_index` (`value`: an integer ≥ 0,
the position in the player's whole queue). An unknown command or a missing or
out-of-range value is 400; a player that never published (or was forgotten or
deleted) is 404. Answers **202** `{"id": 7}`. Ids increase per player from 1. A command
not fetched within 60 s expires; at most 50 can wait (429).

### `GET /v1/remote/players/{device}/commands?after=<id>&wait=<secs>`

The player's long-poll. It answers `{"commands": [{"id": 7, "command": "seek", "value":
30.5, "at": 1764165000000}]}` with the waiting commands whose id is greater than
`after` (default 0): at once if there are any, otherwise as soon as one arrives, or
with an empty list after `wait` seconds (default 0, at most 30; larger values count
as 30). `value` is `null` when none was sent; `at` is when the server received it.
The poll marks the player seen, and acknowledges (drops) the commands up to `after`.
An `after` at or beyond the next id (from before a restart or before the player was
forgotten) counts as 0. Deleting the player ends a waiting poll with an empty list.
An unknown player is 404, so a player publishes its state before it polls.

### `DELETE /v1/remote/players/{device}`

Forgets the player; 204, also when it is unknown.

## Listen together (feature `together` to host)

A host shares what it plays; members follow. A restart of the server ends every
session.

### `POST /v1/together`

`{"name": "Alex", "device": "mac"}` → `{"code": "K7M-Q2X", "now": 1764165000000}`.
Needs the `together` feature. The caller's account and device are the host. `name` is
at most 100 characters. A code is 6 characters of `ABCDEFGHJKMNPQRSTUVWXYZ23456789`
(no 0/O, 1/I or L), shown as `ABC-DEF` and accepted with or without the dash, in any
case. An account hosts at most 10 sessions at a time (429). `now` is the server clock
in ms, for the client to estimate its offset.

### `POST /v1/together/{code}/join`

`{"name": "Guest", "device": "pc"}` →

```json
{"host": "Alex", "members": [{"name": "Alex", "device": "mac", "host": true},
                              {"name": "Guest", "device": "pc", "host": false}], "now": 1764165000000}
```

Any valid account may join. A member is identified by account and device; joining
again only renames. A session holds at most 50 members, the host included (409). An
unknown or ended session is 404 `{"error": "no such session"}`.

### `PUT /v1/together/{code}/state?device=<id>`

`{"state": {…}}` (a JSON object of at most 16 KB) → `{"rev": 3, "now": …}`. Only from
the host's account and device; anyone else is 403. The server stores the state with
`at` = its clock in ms, and `rev` increases by one with every update. An ended session
is 404.

The state the app sends (opaque to the server):

```json
{"song": {"id": "…", "title": "…", "artist": "…", "album": "…", "duration": 243.0, "library": "0123456789ab"},
 "position": 74.2, "playing": true}
```

### `GET /v1/together/{code}/state?device=<id>&after=<rev>&wait=<secs>`

The long-poll of members and the host:

```json
{"rev": 3, "state": {…}, "at": 1764165000000, "now": 1764165000500,
 "members": [{"name": "Alex", "device": "mac", "host": true}], "ended": false}
```

It answers as soon as `rev > after` (default 0), or the session ends, or after `wait`
seconds (0 to 30) with the current values. Before the first update `rev` is 0 and
`state` and `at` are `null`. Only the host and joined members may poll (403
otherwise). A poll keeps the member in; members not seen for 90 s drop out of
`members` and must join again (their polls are then 403). The host never drops out.

A session ends 12 h after the host's last update (or its creation), or when the host
calls `DELETE /v1/together/{code}?device=<id>` (204; anyone else 403), which also
wakes every waiting poll. After it ends, polls answer `ended: true` with the last
state for 10 minutes, then 404; joins and updates are 404 at once.

### `DELETE /v1/together/{code}/members/{device}`

The caller's own member (that account and device) leaves; 204, also when it already
left. The host ends the session instead (403).
