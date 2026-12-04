# String for iPhone, step 2b: the phone link in String (read side) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** String on the PC can pair with the person's phone and hands it a versioned snapshot of the library as String
shows it, over Tailscale only, off by default.

**Architecture:** A new module `native/string-app/src/integration/phone_link/` owns it. `addr.rs` decides who may
connect and finds the PC's Tailscale address. `phones.rs` keeps paired phones and the pairing code. `snapshot.rs` turns
the session's models into the wire document. `serve.rs` routes requests as a pure function, with a `tiny_http` loop
around it. `mod.rs` has `PhoneLink`, which lives on `Platform`, is ticked once a frame from `App::logic` (as `genres`
is), and copies what the snapshot needs out of the session, so the server thread never locks it. Navidrome's song ids
come from a new reader in `string-extras/src/phone.rs`. Settings gets a Phone panel with the pairing code as a QR code.
The hub's Stats and lyrics routes come with step 5 and its write side with step 4; the phone's side of pairing and
syncing is a plan of its own after this one and step 2a.

**Tech Stack:** Rust 2024 (the workspace in `native/`), `tiny_http` 0.12 and `qrcode` 0.14 (new, both MIT/Apache),
`flate2`, `sha2` 0.11 and `getrandom` 0.3 (already in `Cargo.lock`), `rusqlite` (string-extras), egui 0.37.

**Spec:** `docs/superpowers/specs/2026-12-03-string-iphone-design.md` (The hub; While it's being built; Testing).

## Global Constraints

- **Off by default.** `set.phoneLink == true` turns it on; absent or anything else is off. Add `"phoneLink"` to the
  booleans in `State::from` (`string-core/src/state.rs`, the `settings.retain` list). Never reuse `phoneStats` or
  `phoneUser`, which belong to the Navidrome import.
- **Listens only on the PC's Tailscale IPv4 address, port `47533`.** With `--smoke-test` it listens on `127.0.0.1:0`
  instead and never on a network.
- **Answers only** peers in `100.64.0.0/10`, `fd7a:115c:a1e0::/48`, `127.0.0.0/8` and `::1`, IPv4-mapped IPv6 forms
  included. Everyone else gets `403` with an empty body.
- **Tokens:** 32 bytes from `getrandom::fill`, sent as base64url without padding, in `Authorization: Bearer <token>`.
  The file keeps only each token's SHA-256 as lowercase hex.
- **Paired phones live in `<data>\phone-link.json`**, written like `cover_server::write_atomic` (a `.tmp` beside it,
  then rename). Never state.json, which goes into the backups.
- **Read only.** Nothing in this plan changes state.json, listening.json or library.json. The write side is step 4.
- **Hidden songs never leave the PC**, not in songs, albums, artists, likes, playlists or `lyricsShift`.
- **Public code:** no names, user paths, Tailscale names or song names from this PC in code, tests or docs. Test paths
  look like `d:\music\artist\album\01 song.flac`; names are made up.
- **Errors** go to `errors.log` through `Platform.log` with the place `"phone link"`.
- **Plain words** in the Settings panel; String's own panel widgets (`panel::*`), nothing bright. The QR code is
  modules in `Palette` bg on a `muted` grey ground (142,142,150), never white.

## The wire format, version 1

The contract the phone app (a later plan) is built against. JSON, camelCase. Times are milliseconds since 1970.

- `POST /v1/pair`, body `{"code": "K7QM-3XDP", "name": "iPhone"}` (at most 4 KiB) → `200 {"token": "...", "phone":
  "<phone id>"}`. A wrong, used or expired code → `403 {"error": "<plain words>"}`. The only route without a token.
- `GET /v1/hello` → `200 {"api": 1, "string": "<String's version>", "version": "<snapshot version>", "complete": bool}`.
- `GET /v1/snapshot` → `200` with `ETag: "<version>"` and the snapshot. `If-None-Match` equal to the current ETag →
  `304` with no body. `Content-Encoding: gzip` when `Accept-Encoding` contains `gzip`.
- No token or an unknown one → `401`. Unknown path → `404`. Wrong method on a known path → `405`.
- **Version:** the first 16 hex digits of the SHA-256 of the uncompressed snapshot body. Same content, same version,
  across String restarts.
- **Snapshot:**

```json
{
  "api": 1,
  "complete": true,
  "tint": "mono",
  "art": "tinted",
  "songs": [{ "id": "d:\\music\\a\\b\\01 x.flac", "navidrome": "f1e2d3", "title": "X", "artist": "A",
              "album": "B", "albumKey": "...", "artistKey": "...", "duration": 215.3, "number": 1, "disc": 1,
              "year": 2019 }],
  "albums": [{ "key": "...", "name": "B", "artist": "A", "year": 2019, "songs": ["<song id>"] }],
  "artists": [{ "key": "...", "name": "A", "songs": ["<song id>"] }],
  "liked": [{ "song": "<song id>", "at": 1764806400000 }],
  "playlists": [{ "id": "...", "name": "Road", "songs": ["<song id>"] }],
  "lyricsShift": { "<song id>": 0.3 }
}
```

  - `songs` in `Models::songs` order (String's Songs page); text as `Song` has it (Edit info applied); `navidrome` is
    `null` when Navidrome has no file at that path.
  - `albums` and `artists` in `catalog.albums` / `catalog.artists` order, their `songs` in the group's order, with
    hidden ids dropped and groups left empty dropped. An album's `artist` and `year` come from `models.album_info`.
  - `liked` newest first, `at` the number state.json `liked` holds for that id.
  - `playlists` in `models.playlists` order; ids of songs not in `songs` are dropped.
  - `tint`: `set.tint` when it is `"arc"` or `"ember"`, else `"mono"`. `art`: `"colour"` when `set.artMono == false`,
    else `"tinted"`.
  - `complete`: true only when the library has been scanned in this run with no issues and no scan is running. The
    phone removes songs only on a complete snapshot.

## Review Focus

- A phone asking while String has just started (library from library.json, first scan still running) must get
  `complete: false`. Test: `snapshot_incomplete_until_clean_scan` (Task 4).
- Tailscale not running, or started after String: no crash, the panel says so in plain words, and String starts
  listening within 30 s of Tailscale coming up. Test: `no_tailscale_status` (Task 4), plus the pure `pick` tests (Task 2).
- A path with capitals or non-ASCII letters in Navidrome's database must still match String's lowercased id. Test:
  `media_ids_match_string_ids_by_lowercased_path` (Task 1).
- Turning the switch off, or closing String, while a phone is mid-request: the listener stops, the port is free, and
  String closes without waiting on the phone. Test: `stops_listening_when_dropped` (Task 4).
- A broken `phone-link.json` (half written, hand-edited): String starts with no phones paired and logs it, never
  crashes. Test: `broken_file_reads_as_no_phones` (Task 2).

---

### Task 1: Navidrome's id for each song

**Files:**
- Modify: `native/string-extras/src/phone.rs` (factor the path join out of `navidrome_plays`, add the reader)
- Test: `native/string-extras/tests/phone.rs`

**Interfaces:**
- Produces: `pub fn navidrome_media_ids(db: &Path) -> Result<HashMap<String, String>, Error>`: key = the song's full
  path lowercased exactly as `string_core::library::track_id` does it, value = `media_file.id`. A missing database is
  an empty map. `fn full_path(rel: &str, library: &str) -> String` (private), now shared by both readers.

- [ ] **Step 1: Write the failing tests** in `tests/phone.rs`, using `fixture()`:
  - `media_ids_match_string_ids_by_lowercased_path`: every play path that `navidrome_plays` returns for the fixture,
    passed through `track_id`, is a key of the map, and its value is that row's `media_file.id` (read it straight from
    the fixture database with rusqlite in the test). Add one fixture row whose path has capitals and a non-ASCII
    letter (`Ä`) if `tests/fake-navidrome.js` has none; its key must equal `track_id` of the same path.
  - `media_ids_absent_database_is_empty`: a path that doesn't exist → `Ok` with an empty map.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo test --release -p string-extras --test phone media_ids`.
  Expected: compile error, `navidrome_media_ids` not found.
- [ ] **Step 3: Implement** `full_path` (the closure body at `phone.rs` ~107-122 moved out unchanged) and
  `navidrome_media_ids`: the same read-only open and busy timeout as `navidrome_plays`, then `SELECT m.id,
  COALESCE(m.path,''), COALESCE(l.path,'') FROM media_file m LEFT JOIN library l ON l.id = m.library_id`.
- [ ] **Step 4: Run all phone tests.** Run: `cargo test --release -p string-extras --test phone`. Expected: all pass,
  including the existing play tests (the path join didn't change).
- [ ] **Step 5: Commit** `Read Navidrome's id for each song by path`.

### Task 2: Who may connect, and paired phones

**Files:**
- Create: `native/string-app/src/integration/phone_link/mod.rs` (module declarations only for now),
  `.../phone_link/addr.rs`, `.../phone_link/phones.rs`
- Modify: `native/string-app/src/integration.rs` (or wherever `integration` declares its modules): `pub mod phone_link;`
- Modify: `native/string-app/Cargo.toml`: `sha2 = "0.11"`, `getrandom = "0.3"`

**Interfaces:**
- Produces, in `addr.rs`: `pub fn allowed(peer: IpAddr) -> bool`; `pub fn pick(local: IpAddr) -> Option<Ipv4Addr>`
  (the address only if it's IPv4 inside 100.64.0.0/10); `pub fn tailscale_v4() -> Option<Ipv4Addr>` (bind a UDP
  socket to `0.0.0.0:0`, `connect` it to `100.100.100.100:53`, which sends nothing, and `pick` its `local_addr`).
- Produces, in `phones.rs`:
  - `pub struct PhoneInfo { pub id: String, pub name: String, pub paired: i64, pub seen: i64 }`
  - `pub struct Phones` with `load(data: &Path) -> (Phones, Option<String>)` (the string is a problem to log),
    `new_code(&mut self, now: i64) -> String`, `code(&self, now: i64) -> Option<(&str, i64 /*expires*/)>`,
    `cancel_code(&mut self)`, `pair(&mut self, code: &str, name: &str, now: i64) -> Result<(String /*token*/, String
    /*phone id*/), PairError>`, `authorize(&mut self, token: &str, now: i64) -> Option<String /*phone id*/>` (sets
    `seen` in memory), `list(&self) -> Vec<PhoneInfo>`, `remove(&mut self, id: &str) -> io::Result<()>`,
    `save(&self) -> io::Result<()>`.
  - `pub enum PairError { NoCode, Expired, Wrong, Voided }`, each with a plain-words `Display` for the 403 body.
- Values: code alphabet `ABCDEFGHJKMNPQRSTUVWXYZ23456789`, shown `XXXX-XXXX`, compared ignoring case, spaces and
  dashes; one code at a time (a new one replaces the old); good for 10 minutes; used once; voided after 5 wrong
  tries. Phone ids `p-` + 8 hex. A name is trimmed, control characters removed, at most 40 characters, `Phone` if
  empty. File shape: `{"phones": [{"id", "name", "token", "paired", "seen"}]}` where `token` is the hash.
  `pair` and `remove` save at once; `seen` is saved by `save()` (called when the link stops).

- [ ] **Step 1: Write the failing tests** (`#[cfg(test)]` in each file):
  - `allows_tailscale_and_loopback`: `100.64.0.1`, `100.127.255.254`, `127.0.0.1`, `::1`, `fd7a:115c:a1e0::1`,
    `::ffff:100.100.1.2` → true.
  - `refuses_everything_else`: `100.63.255.255`, `100.128.0.0`, `192.168.1.20`, `10.0.0.5`, `0.0.0.0`,
    `fd7a:115c:a1e1::1`, `2001:db8::1`, `::ffff:192.168.1.20` → false.
  - `pick_takes_only_tailscale_v4`: `100.101.102.103` → Some; `192.168.1.20` and `fd7a:115c:a1e0::1` → None.
  - `code_pairs_once`: `pair` with the code → Ok; the same code again → `Err(NoCode)`.
  - `code_ignores_case_spaces_and_dash`: `k7qm 3xdp` pairs a `K7QM-3XDP` code (build the code through a test-only
    setter so the value is known).
  - `code_expires_after_ten_minutes`: `now + 600_001` → `Err(Expired)`; `now + 599_000` → Ok.
  - `five_wrong_tries_void_the_code`: four `Wrong`, the fifth `Voided`, then the right code → `Err(NoCode)`.
  - `file_keeps_only_token_hashes`: after `pair`, `phone-link.json` doesn't contain the token and does contain the
    hex SHA-256 of it.
  - `removed_phone_is_refused`: `authorize(token)` → Some; `remove(id)`; `authorize(token)` → None; `load` again →
    still None.
  - `broken_file_reads_as_no_phones`: `{"phones": [` in the file → `load` gives no phones and Some(problem).
- [ ] **Step 2: Run them to see them fail.** Run: `cargo test --release -p string-app phone_link`. Expected: compile
  errors for the missing items.
- [ ] **Step 3: Implement** `addr.rs` and `phones.rs` to the interfaces above. Compare token hashes in constant time
  (fold XOR over the bytes).
- [ ] **Step 4: Run them to see them pass.** Same command. Expected: all pass.
- [ ] **Step 5: Commit** `Phone link: who may connect, pairing codes and paired phones`.

### Task 3: The snapshot

**Files:**
- Create: `native/string-app/src/integration/phone_link/snapshot.rs`

**Interfaces:**
- Consumes: `Session` (`models`, `state`, `setting`, `field`), `navidrome_media_ids`'s map (Task 1).
- Produces:
  - `pub struct Source` (owned copies only: no references into the session) with
    `pub fn from_session(s: &Session, complete: bool) -> Source`.
  - `pub struct Built { pub version: String, pub body: Vec<u8>, pub gzip: Vec<u8> }` and
    `pub fn build(source: &Source, navidrome: &HashMap<String, String>) -> Built`, serialised with serde structs
    matching the wire format above.
  - `pub fn complete(scan_running: bool, last_clean: Option<bool>) -> bool` (`!scan_running && last_clean ==
    Some(true)`).

- [ ] **Step 1: Write the failing tests.** Build sessions as `playback.rs`'s `player_tests::session` does (tracks from
  JSON with tags, then state fields, then `s.rebuild()`):
  - `hidden_songs_never_leave`: a hidden song that is liked, in a playlist, on an album with others and has a
    `lyricsShift` appears nowhere in the parsed body; its album still lists the others.
  - `names_are_strings_after_edit_info`: an `edits` title and artist show in `songs`, and the album's `artist`.
  - `albums_join_as_string_shows_them`: two folders of one album by one album artist come out as one album with every
    song, in `catalog.albums` order.
  - `liked_newest_first_with_time` and `playlists_drop_unknown_songs`.
  - `navidrome_ids_by_path`: a song whose lowercased path is in the map gets that id; one that isn't gets `null`.
  - `tint_and_art_settings`: unset → `mono`/`tinted`; `arc`, `artMono: false` → `arc`/`colour`; `"pink"` → `mono`.
  - `version_follows_content`: the same source built twice → the same version; after a like changes → another.
  - `gzip_is_the_same_body`: decompressing `gzip` gives `body`.
  - `snapshot_incomplete_until_clean_scan`: `complete(true, Some(true))`, `complete(false, None)`,
    `complete(false, Some(false))` → false; `complete(false, Some(true))` → true.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo test --release -p string-app phone_link::snapshot`.
  Expected: compile errors.
- [ ] **Step 3: Implement** `snapshot.rs`. The source reads `models.songs`, `models.by_id`, `models.catalog`,
  `models.album_info`, `models.liked`, `models.playlists`, state `liked` times, `set.tint`, `set.artMono` and the
  `lyricsShift` field; nothing is recomputed (album keys come from the built models, as `join_albums` left them).
- [ ] **Step 4: Run them to see them pass.** Same command. Expected: all pass.
- [ ] **Step 5: Commit** `Phone link: the library snapshot`.

### Task 4: Serving it, and turning it on and off

**Files:**
- Create: `native/string-app/src/integration/phone_link/serve.rs`
- Modify: `.../phone_link/mod.rs` (`PhoneLink`), `native/string-app/src/platform.rs` (field + constructor),
  `native/string-app/src/app.rs` (tick it in `logic`, after `self.platform.genres.tick(&s)`),
  `native/string-app/src/scan.rs` (`last_clean`), `native/string-core/src/state.rs` (the `phoneLink` boolean),
  `native/string-app/Cargo.toml` (`tiny_http = "0.12"`, `flate2 = "1"`)

**Interfaces:**
- Consumes: Tasks 2 and 3.
- Produces:
  - In `serve.rs`: `pub struct Req { pub peer: IpAddr, pub method: String, pub path: String, pub token:
    Option<String>, pub if_none_match: Option<String>, pub gzip: bool, pub body: Vec<u8> }`, `pub struct Reply {
    pub status: u16, pub headers: Vec<(&'static str, String)>, pub body: Vec<u8> }` and `pub fn route(req: &Req,
    shared: &Shared, now: i64) -> Reply`; `pub fn run(server: Arc<tiny_http::Server>, shared: Arc<Shared>)`, which
    reads at most 4 KiB of body (more → `413`) and turns each request into a `Req` and back.
  - `pub struct Shared { pub phones: Mutex<Phones>, pub source: Mutex<Option<Arc<Source>>>, built: Mutex<...>,
    navidrome: Mutex<(Instant, HashMap<String, String>)>, pub db: PathBuf, pub version: &'static str }`: the built
    snapshot is cached for its `Arc<Source>`; Navidrome's map is read again when older than 60 s.
  - In `mod.rs`: `pub enum LinkStatus { Off, Listening(SocketAddr), NoTailscale, Failed(String) }` and `pub struct
    PhoneLink` with `new(root: &Path, smoke: bool, log: Arc<ErrorLog>) -> Self`, `tick(&mut self, s: &Session,
    complete: bool, ctx: &egui::Context)`, `status(&self) -> &LinkStatus`, `start_pairing(&self) -> String`,
    `pairing(&self) -> Option<(String /*code*/, i64 /*expires*/, String /*QR text*/)>`, `cancel_pairing(&self)`,
    `phones(&self) -> Vec<PhoneInfo>`, `remove(&self, id: &str)`, and `Drop` (stop, join, `save`).
  - `Platform.phone_link: PhoneLink` (the name `phone` is the Navidrome import's). `Scanner.last_clean:
    Option<bool>`, set where `poll` accepts a scan's result: `Some(report.issues.is_empty())`.
- Behaviour:
  - `new` loads `phone-link.json` into `Shared` (logging a problem `load` reports), whether or not the link is on, so
    Settings can list and remove phones with the switch off.
  - `tick` returns at once while off with nothing listening. Otherwise it does the work: start when
    `set.phoneLink` is true and nothing listens (smoke: `127.0.0.1:0`; else `tailscale_v4()` at port 47533,
    re-tried every 30 s while there's none, and re-checked every 30 s while listening, restarting if the address
    changed); stop when the setting goes off. Copy a new `Source` into `Shared` when `s.generation`, `complete`,
    `set.tint`, `set.artMono` or the `lyricsShift` field differ from the last copy.
  - The thread is named `string-phone-link`. Stopping calls `server.unblock()` and joins.
  - QR text: `string-phone://pair?h=<address>&p=<port>&c=<code without dash>`.
  - Database path: `string_extras::phone::database_path()`, or `<data>\navidrome.db` in a self-test (as `Phone::new`).

- [ ] **Step 1: Write the failing tests** (`serve.rs` and `mod.rs`):
  - `refuses_outside_addresses`: a valid token from `192.168.1.20` → 403, empty body.
  - `needs_a_token`: `/v1/snapshot` with none, and with a made-up one → 401.
  - `pair_then_snapshot`: pair with the code from `start_pairing` → 200 with a token; `/v1/snapshot` with it → 200,
    `ETag` equals `/v1/hello`'s `version`, the body parses and lists the session's songs.
  - `same_version_is_304`: `If-None-Match` with that ETag → 304, empty body.
  - `gzip_when_asked`: `gzip: true` → `Content-Encoding: gzip` and the body decompresses to the plain one.
  - `wrong_route_and_method`: `/v2/x` → 404; `POST /v1/snapshot` → 405.
  - `stops_listening_when_dropped` (`mod.rs`): a `PhoneLink::new(.., smoke: true, ..)` ticked on with a session, its
    port answers `/v1/hello` from `127.0.0.1`; after `drop`, connecting to the port fails within 2 s.
  - `no_tailscale_status`: with the address finder returning None (inject it: `PhoneLink` holds `find: fn() ->
    Option<Ipv4Addr>`, `tailscale_v4` by default), ticking on gives `LinkStatus::NoTailscale` and nothing listens.
- [ ] **Step 2: Run them to see them fail.** Run: `cargo test --release -p string-app phone_link`. Expected: compile
  errors for `serve`, `PhoneLink`.
- [ ] **Step 3: Implement** `serve.rs`, `PhoneLink`, the `Platform` field, the tick in `App::logic` (with `complete =
  snapshot::complete(self.scan.running(), self.scan.last_clean)`), `Scanner.last_clean` and the `phoneLink` boolean.
  Log bind failures and request errors to `errors.log` once per kind, not per request.
- [ ] **Step 4: Run them to see them pass,** then the workspace. Run: `cargo test --release -p string-app
  phone_link`, then `cargo test --workspace --release > ..\test-runs\phone-link-tests.txt 2>&1` and read its tail.
  Expected: all pass.
- [ ] **Step 5: Commit** `Phone link: serve the snapshot over Tailscale, off by default`.

### Task 5: Settings → Phone, the self-test and the docs

**Files:**
- Modify: `native/string-app/src/screens/settings.rs` (a `phone` panel after `discord`; `panels` becomes 8 long;
  `reveal_panel` for Updates moves from 5 to 6; smoke helpers for the new panel), `native/string-app/src/smoke.rs`
  (two cases after `42b-settings-cover-server`), `native/string-app/Cargo.toml` (`qrcode = { version = "0.14",
  default-features = false }`), `DEVELOPING.md` (a "Phone link" paragraph in the String 2.0 section)
- Create: `native/string-app/src/ui/qr.rs` (draws a `qrcode::QrCode` with egui rects)

**Interfaces:**
- Consumes: `PhoneLink` (Task 4) through `v.platform.phone_link`.
- Produces: `pub fn qr(ui: &mut Ui, text: &str, size: f32) -> Response` in `ui/qr.rs`; smoke cases
  `42e-settings-phone` and `42f-phone-link-snapshot`.
- The panel (`panel::panel_h(ui, "Phone", "String on your iPhone", tint)`):
  - Switch "Let my phone connect" → `set(v, "phoneLink", ..)`.
  - One note under it, by status: off "Off. Your phone keeps playing what it already has."; listening "On at
    <address>. Only your own devices on Tailscale can reach it."; no Tailscale "Tailscale isn't running on this PC, so
    your phone can't reach String."; failed "Couldn't start: <reason>".
  - When listening: "Pair a phone" (`panel::Btn`). While a code is live: the QR (220 px) with a quiet zone of 4
    modules, the code in Cascadia Mono beside it, the address and port to type instead, "Good for <m> more minutes",
    and Cancel.
  - Paired phones: name, "Paired <date>", "Last seen <date time>" (or "Not seen yet"), and Remove, which asks first
    (`panel::ask`: "Remove <name>? It can't sync until you pair it again.").
  - A small note: "Windows Firewall has to let Tailscale devices reach port 47533, as it does for Navidrome."
- Smoke cases:
  - `42e-settings-phone`: prepare turns `phoneLink` on, reveals the panel, starts pairing; ready when the status is
    `Listening` on 127.0.0.1 and the QR has been drawn this frame.
  - `42f-phone-link-snapshot`: prepare starts a thread that pairs with the live code over loopback (ureq), fetches
    `/v1/snapshot`, then fetches it again with `If-None-Match`; ready when the thread is done and: 200 then 304, the
    song count equals `models.songs.len()`, and the phone list shows the paired phone. Any mismatch →
    `crate::smoke::fail` with what differed.

- [ ] **Step 1: Write the failing self-test cases** in `smoke.rs` and their helpers in `settings.rs` (the panel isn't
  drawn yet, so the QR flag is never set).
- [ ] **Step 2: Run the self-test to see it fail.** Run: `cargo build --release -p string-app`, then
  `target\release\String.exe --smoke-test --data ..\test-runs\phone-link-smoke\data --out
  ..\test-runs\phone-link-smoke\out` (a fresh folder). Expected: nonzero exit, `42e-settings-phone` timed out.
- [ ] **Step 3: Implement** `ui/qr.rs` and the panel.
- [ ] **Step 4: Run the self-test again** into a new folder. Expected: exit 0, every case passed. Open
  `42e-settings-phone.png` and `42f-phone-link-snapshot.png`: nothing light but the grey QR ground, nothing that
  could pass for a bug, and the panel lines up with Discord's.
- [ ] **Step 5: Write the DEVELOPING.md paragraph** (what it is, off by default, the port, who may connect, the
  token file, the wire format's place in this plan, the self-test steps). Run the privacy scan used before pushes
  (the words in `%USERPROFILE%\.string-release\private-words.txt` and this PC's user name over the diff). Expected:
  nothing found.
- [ ] **Step 6: Run the whole workspace once more** (`cargo test --workspace --release` to a file, read its tail).
  Expected: all pass. **Commit** `Settings: Phone, to pair String with a phone` and push the `iphone` branch.

### Task 6: A live check on this PC (with the person)

Not code. String must be closed for it, so it waits for the person's yes.

- [ ] **Step 1:** Ask the person whether their String may be closed for about ten minutes. On yes: build the dev
  String, copy the profile to `test-runs\phone-link-live\data` and open the build on that copy (`--data`), which shares
  the single-instance names, so the real String must be closed first.
- [ ] **Step 2:** The person turns on Settings → Phone. Windows Firewall may ask about String: that dialog is theirs.
  Then from this PC: `curl` `/v1/hello` at the Tailscale address (expect 401 without a token), pair with the shown
  code, and fetch `/v1/snapshot`. Expected: the song count matches String's Songs page; Navidrome ids filled for
  nearly every song (count the `null`s and say how many).
- [ ] **Step 3:** Close the dev build, delete the copied profile, reopen the person's own String, and say so.
