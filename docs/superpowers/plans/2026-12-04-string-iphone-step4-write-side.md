# String for iPhone, milestone 4: the write side Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Likes, new playlists, playlist additions and removals, and listening made on the phone reach String on the PC,
each applied once, newest change winning, with nothing lost while the PC is off.

**Architecture:** The phone numbers each change and keeps it in `changes.json` until String has it; what the phone
shows is String's last library with those changes applied on top. Each sync posts them to the hub's new
`/v1/changes` before fetching the library. The hub's listening thread hands the batch to String's main loop, which
applies it through the code String's own screens use and remembers, per phone install, the last number applied, in the
same file as what it wrote (state.json, listening.json). String now records when a song was unliked and when an entry
left a playlist, so an older change never undoes a newer one. A switch in Settings → Phone, off by default, keeps the
write side shut until it has been reviewed.

**Tech Stack:** Rust 2024 (string-app, string-core, serde_json, chrono, tiny_http); Swift 6, SwiftUI, URLSession,
XCTest; Python 3 for the CI fake hub; GitHub Actions (`windows-latest` for Rust, `macos-26-intel` for the phone).

**Spec:** `docs/superpowers/specs/2026-12-04-string-iphone-step4-write-side-design.md`, which builds on
`docs/superpowers/specs/2026-12-03-string-iphone-design.md` (The hub: write side; Away from the PC; While it's being
built). Builds on plans 2b (the hub), 2c (pairing, the snapshot) and 3 (the player).

## Global Constraints

- Wire: `POST /v1/changes`, bearer token as `/v1/snapshot` uses, body `{"device": String, "changes": [Change]}` at
  most 1 MiB; a Change is `{"seq": u64, "at": i64 ms, "kind": "like"|"unlike"|"newPlaylist"|"add"|"remove"|"heard",
  ...}` with `song`, `playlist`, `name`, `title`, `artist`, `seconds`, `counted` as the kind needs. Answer
  `{"applied": u64, "waiting": bool, "skipped": [{"seq": u64, "why": String}]}`; 401 without a token, 405 for another
  method, 413 over 1 MiB, 400 for JSON it can't read, 503 when the main loop doesn't answer within 5 s.
- Switch `set.phoneChanges` (bool, absent = off). Off: answer `{"applied": 0, "waiting": true, "skipped": []}` and
  apply nothing.
- Bookkeeping keys: state.json `unliked` `{song: ms}`, each playlist's `removed` `{song: ms}`, `phoneApplied`
  `{device: seq}`; listening.json top field `phoneHeard` `{device: seq}`. Unknown keys round-trip; never rename them.
- Newest wins: `like` skipped when `unliked[song]` > at; `unlike` skipped when `liked[song]` > at; `add` skipped when
  already in or `removed[song]` > at; `remove` skipped when the entry's `at` > at. A missing playlist: skipped, logged
  to errors.log (kind "phone link"), reported.
- A play counts by String's rule: position past `min(30, duration / 2)` seconds. Phone seconds go to `add_phone`,
  split at local hour boundaries from the play's start. Plays: `plays[id] = [n + 1, at]`.
- Never counted twice: a change applies to a file only when its `seq` is above that file's mark for the device.
- The person's real profile never takes phone changes before the second agent's review: tried on a copy (`--data`).
- Rust tests run on GitHub's Windows machine; the person's PC builds nothing unless they say it is free.
- Phone: iOS 26, Swift 6, no third-party packages, always dark (`check-dark.py`). Names in fixtures are made up.
- Public repository: no names, user paths, PC names or tool names in code, comments, tests, docs or logs.

## Review Focus

- A phone away for days sends a like for a song unliked later on the PC: it stays unliked. Task 3.
- The answer is lost and the phone sends the same batch again: nothing is applied or counted twice. Task 3 and Task 4.
- String crashes after saving state.json but before listening.json: the resend counts the missing seconds once and
  the plays not at all. Task 3.
- A playlist made on the phone and filled before String has seen it arrives whole, in order. Task 3 and Task 5.
- iOS closes the app mid-song: the time heard up to the last update is kept and sent after the next start. Task 5 and
  Task 8.

---

### Task 1: The PC's tests on GitHub

**Files:** Create `.github/workflows/native.yml`.

- [ ] **Step 1:** A workflow for the `iphone` branch and by hand,
  `paths: ['native/**', '.github/workflows/native.yml']`,
  `permissions: contents: read`, concurrency `native-${{ github.ref }}` cancelling, `runs-on: windows-latest`,
  `timeout-minutes: 60`. Steps: checkout; cache `~/.cargo/registry`, `~/.cargo/git` and `native/target` keyed on
  `native/Cargo.lock`; `cargo test --release -p string-core -p string-app` in `native` (the toolchain file pins MSVC
  stable; rustup is on the image).
- [ ] **Step 2: Push and read the run.** Expected: every existing test passes. A test that needs something the image
  lacks (FFmpeg, a GPU) is filtered out by name in the workflow, with a ledger ruling naming it.
- [ ] **Step 3: Commit** "PC tests on GitHub's Windows machine".

### Task 2: String records when a like or a playlist entry goes

**Files:** Modify `native/string-app/src/playback.rs` (`toggle_like`, `add_to_playlist`, tests module),
`native/string-app/src/ui/menus.rs` (`impl Session`: `playlist_remove`).

**Interfaces:** Produces `Session::set_like(&mut self, id: &str, liked: bool, at: i64) -> bool` (true when it changed
anything; applies the newest-wins rule; maintains `liked` and `unliked`) and `Session::count_play(&mut self, id: &str,
at: i64)` (the body now inline in the playback tick, moved out unchanged; the tick calls it).

- [ ] **Step 1: Tests.** `unliking_records_when` (toggle a liked song: `unliked[id]` is a number; toggle again: liked,
  no `unliked[id]`); `leaving_a_playlist_records_when` (`playlist_remove` puts `removed[song]` on the playlist;
  `add_to_playlist` of that song clears it); `set_like_keeps_the_newer_change` (`unliked = 200`: `set_like(id, true,
  100)` returns false and leaves it unliked; `set_like(id, true, 300)` likes at 300 and clears `unliked`; `liked = 500`:
  `set_like(id, false, 400)` returns false); `count_play_counts_once_per_call` (`[1, at]` then `[2, at2]`).
- [ ] **Step 2: Run on GitHub.** Expected: compile errors or failures in these four only.
- [ ] **Step 3: Implement** as the interfaces say; `toggle_like` uses `set_like` with the current time.
- [ ] **Step 4: Run on GitHub.** Expected: all pass. **Commit** "Remember when a like or a playlist entry goes".

### Task 3: Applying a phone's changes

**Files:** Create `native/string-app/src/integration/phone_link/changes.rs`; modify `phone_link/mod.rs` (`pub mod
changes;`).

**Interfaces:**
- Consumes `set_like`, `count_play` (Task 2), `Session::add_to_playlist`, `Session::playlist_remove`,
  `Listening::add_phone`, `Listening::top_field` / `set_top_field`, `fixture::session` for tests.
- Produces `Batch { device: String, changes: Vec<Change> }`, `Change { seq: u64, at: i64, kind: Kind }` (serde,
  `kind` tag in camelCase, unknown kinds a parse error), `Outcome { applied: u64, skipped: Vec<(u64, String)> }`, and
  `pub fn apply(s: &mut Session, batch: &Batch) -> Outcome`, plus `fn split_hours(start: NaiveDateTime, seconds: f64)
  -> Vec<(NaiveDateTime, f64)>`.

Changes are applied in `seq` order. State changes (and a `heard`'s play) apply only above `phoneApplied[device]`; a
`heard`'s seconds only above `phoneHeard[device]`; both marks then move to the batch's highest `seq`. `newPlaylist`
with an id that exists is a no-op; otherwise it appends `{id, name, created: at, updated: at, items: []}`. `add` and
`remove` work on the song's entry; `remove` takes it out only when its `at` ≤ the change's. A `heard` song String
doesn't know is recorded under the phone's title and artist. `applied` is the new mark (the old one for an empty
batch). Skipped words: "That playlist is gone from String."

- [ ] **Step 1: Tests** (made-up ids, `fixture::session`): `like_and_unlike_apply`; `an_old_like_leaves_a_newer_unlike`;
  `an_old_unlike_leaves_a_newer_like`; `a_new_playlist_keeps_the_phones_id_and_order` (newPlaylist then add ONE, add
  TWO: items `[ONE, TWO]`); `an_old_remove_leaves_a_song_added_again`; `an_old_add_leaves_a_song_removed_later`;
  `a_missing_playlist_is_skipped_and_said`; `heard_counts_phone_seconds_and_a_play` (61.5 s, counted: day `p` 61.5,
  `plays[id][0]` 1); `a_short_listen_is_no_play`; `split_hours_at_the_boundary` (10:59:30 + 90 s → 30 then 60);
  `a_resent_batch_changes_nothing`; `after_a_crash_between_saves_nothing_counts_twice` (`phoneApplied` 5,
  `phoneHeard` 3, resend 1..=5 with heard at 4 and 5: their seconds once, no plays);
  `an_unknown_song_keeps_the_phones_names`.
- [ ] **Step 2: Run on GitHub.** Expected: these fail (compile errors first).
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run on GitHub.** Expected: all pass. **Commit** "Apply a phone's changes once, newest first".

### Task 4: The hub takes changes

**Files:** Modify `phone_link/serve.rs` (route, hand-over),
`phone_link/mod.rs` (`tick` takes `&mut Session`, applies
the inbox), `native/string-app/src/app.rs` (passes `&mut s`), `native/string-core/src/state.rs` (`"phoneChanges"` in
the boolean settings), `native/string-app/src/screens/settings.rs` (the switch under Phone), `DEVELOPING.md` (Phone
link: changes, the switch, the marks).

**Interfaces:** Consumes `changes::{Batch, Outcome, apply}`. Produces in `Shared`: `writes: AtomicBool` (set by
`tick` from `set.phoneChanges`), `inbox: Mutex<Vec<(Batch, mpsc::Sender<Outcome>)>>`, `wait: Duration` (5 s; tests
shorten it); `pub(crate) fn drain(shared: &Shared, s: &mut Session, log: &ErrorLog)` used by `tick` and the tests.
The listening thread calls `ctx.request_repaint()` after queuing a batch.

- [ ] **Step 1: Tests** in `serve.rs`/`mod.rs`: `changes_need_a_token` (401); `changes_are_post_only` (405);
  `changes_over_a_mebibyte_are_413`; `unreadable_changes_are_400`; `changes_wait_while_the_switch_is_off` (200,
  `waiting` true, `applied` 0, state unchanged); `changes_are_applied_by_the_main_loop` (a thread calls `drain` on a
  fixture session; the answer has `applied` = 2 and the like is in the session); `a_silent_main_loop_is_503`;
  `tick_applies_the_inbox_and_logs_skips`.
- [ ] **Step 2: Run on GitHub.** Expected: these fail.
- [ ] **Step 3: Implement**, the switch labelled "Take likes, playlists and listening from the phone", with one quiet
  line under it: "Off: the phone keeps its changes until this is on."
- [ ] **Step 4: Run on GitHub.** Expected: all pass. **Commit** "The phone link takes changes from the phone (off by
  default)".

### Task 5: The phone keeps its changes and shows them

**Files:** Create `ios/String/Hub/Change.swift`, `ios/String/Hub/ChangeLog.swift`; modify
`ios/String/Model/Library.swift`
(`applying`); tests `ios/StringTests/ChangeLogTests.swift`, `ios/StringTests/LibraryChangesTests.swift`.

**Interfaces:** Produces `struct Change: Codable, Equatable, Sendable { let seq: Int; let at: Int64; let kind: Kind;
var open = false }` with `enum Kind: Equatable, Sendable { case like(song: String), unlike(song: String),
newPlaylist(id: String, name: String), add(playlist: String, song: String), remove(playlist: String, song: String),
heard(song: String, title: String, artist: String, seconds: Double, counted: Bool) }` encoded flat with `kind`
(`open` never sent); `@MainActor @Observable final class ChangeLog` with `init(file: URL, now: @escaping () -> Date =
Date.init)`, `static func standard() -> ChangeLog` (Application Support `String/changes.json`, out of backup), `let
device: String` (a UUID made once), `private(set) var pending: [Change]`, `var sendable: [Change]` (not open),
`@discardableResult func record(_ kind: Change.Kind) -> Change`, `func play(_ kind: Change.Kind, started: Date, ended:
Bool)` (updates the one open `heard`, or closes it), `func drop(through seq: Int)`; `extension Library { func
applying(_ changes: [Change]) -> Library }` (likes newest first, a new playlist last, adds once, removes; changes to
playlists it doesn't have are ignored; `heard` ignored).

- [ ] **Step 1: Tests.** ChangeLog: `test_changesAreNumberedAndKept` (three records, a new ChangeLog on the same file
  has them and numbers the next 4); `test_appliedChangesLeave`; `test_anOpenPlayIsntSentUntilItEnds`;
  `test_anOpenPlayEndsAtTheNextStart`; `test_theWireShape` (a like encodes to exactly `seq`, `at`, `kind`, `song`; a
  heard to `seq`, `at`, `kind`, `song`, `title`, `artist`, `seconds`, `counted`). Library: `test_aLikeShowsFirst`,
  `test_anUnlikeLeaves`, `test_aNewPlaylistFillsInOrder`, `test_aRemoveTakesTheSongOut`,
  `test_changesForAMissingPlaylistAreIgnored`.
- [ ] **Step 2: Push with placeholders; see them fail** on GitHub (only these suites).
- [ ] **Step 3: Implement. Step 4:** push with Task 6's tests and placeholders; Task 5 green. **Commit** "The phone
  keeps its changes until String has them".

### Task 6: Sending the changes

**Files:** Modify `ios/String/Hub/HubClient.swift` (`send`), `ios/String/Hub/LibraryStore.swift` (holds a ChangeLog,
`library` = String's library with `changes.pending` applied, sends before fetching, the like/playlist methods, the
line), `ios/String/Main/StringPhoneApp.swift`, `ios/String/Screens/HomeScreen.swift` (the line), `ios/ci/fake-hub.py`
(`POST /v1/changes`, `--changes <file>` appends each batch as a JSON line, `--hold-changes` answers waiting),
`ios/ci/test_fake_hub.py`; tests in `HubClientTests.swift`, `LibraryStoreTests.swift`.

**Interfaces:** Produces `HubClient.send(token: String, device: String, changes: [Change]) async throws(HubError) ->
ChangesReply` (`struct ChangesReply: Decodable, Sendable { let applied: Int; let waiting: Bool; let skipped:
[Skipped] }`); on `LibraryStore`: `like(_ song: String)`, `unlike(_ song: String)`, `newPlaylist(named: String) ->
String` (16 hex digits), `add(_ song: String, to playlist: String)`, `remove(_ song: String, from playlist:
String)`, each recording and then syncing; `changesLine: String?`: "1 change will reach String when it's open on
your PC." / "N changes …" (away), "String on your PC isn't taking changes from this phone yet." (waiting), "String
skipped N changes: That playlist is gone from String." (skipped, until the next sync).

- [ ] **Step 1: Tests.** `test_sendingChanges` (POST `/v1/changes`, the token, the body's device and changes, the reply
  read); `test_syncSendsChangesBeforeTheLibrary`; `test_appliedChangesLeaveThePhone`; `test_waitingChangesStayAndSaySo`;
  `test_awayChangesSayTheyWillReachString`; `test_skippedChangesAreSaid`;
  `test_aLikeShowsAtOnce` (like → `library.liked`
  first before any sync answers). Python: `test_changes_are_logged`, `test_held_changes_wait`.
- [ ] **Step 2–4:** fail with placeholders, implement, pass on GitHub. **Commit** "The phone sends its changes before
  each sync".

### Task 7: The controls

**Files:** Modify `ios/String/UI/SongRow.swift`, `ios/String/UI/MiniPlayer.swift`,
`ios/String/Screens/NowPlayingScreen.swift`, `ios/String/Screens/PlaylistScreen.swift`,
`ios/String/Screens/HomeScreen.swift`, `ios/String/Main/ScreenRoute.swift` (mockup routes `addtoplaylist`,
`newplaylist`), `ios/String/Main/StringPhoneApp.swift` (`-try-changes`), `ios/ci/screenshots.sh`,
`ios/ci/review-page.py`; create `ios/String/UI/PlaylistPicker.swift`.

**Interfaces:** Consumes the `LibraryStore` methods (Task 6), read through the environment
(`@Environment(LibraryStore.self) private var hub: LibraryStore?`); the mockups have none, and their controls do
nothing.

- Every heart is a button that likes or unlikes. Now Playing's Add to playlist opens `PlaylistPicker` (playlists
  newest first; New playlist with a name field; a playlist already holding the song is marked and not offered).
  Home's New playlist tile asks for a name and opens the new playlist. A song in a playlist goes with a left swipe
  (`swipeActions`, "Remove") or a long press ("Remove from this playlist"). All inside String's look.
- `-try-changes`: once the library is in, like its second song and make "Road trip" with its first two songs.
- [ ] **Step 1:** Mockup shots `addtoplaylist` and `newplaylist`; hub shots `hub-changes-liked` (Liked shows the new
  like first) and `hub-changes-playlist` (Road trip); CI checks the fake hub's changes file holds `like`,
  `newPlaylist` and two `add`. **Step 2:** push, read the run, look at every new shot (dark, nothing clipped).
- [ ] **Step 3:** Show the person the shots; go on with Task 8 meanwhile and fold in what they ask. **Commit** "Hearts,
  playlists and Add to playlist on the phone".

### Task 8: Listening on the phone

**Files:** Modify `ios/String/Playback/PlayerEngine.swift` (an optional `heard:` callback in `init`),
`ios/String/Main/StringPhoneApp.swift` (passes `changes.play`); tests in `PlayerEngineTests.swift`.

**Interfaces:** Produces `PlayerEngine.init(..., heard: (@MainActor (Change.Kind, Date, Bool) -> Void)? = nil, ...)`:
`(kind, started, ended)` with `kind = .heard(song:title:artist:seconds:counted:)`. Seconds count only frames played
for that song (pauses and skipped ranges don't count); `counted` turns true once the position passes `min(30,
duration / 2)`; an open report after every 10 heard seconds; `ended` true when the song changes, the list ends, or a
new list starts.

- [ ] **Step 1: Tests** (offline output; tones of 48,000 frames for songs of 1 s): `test_aPlayHeardToTheEndIsReported`
  (one ended report, 1.0 s, counted); `test_aShortListenIsNoPlay` (12,000 frames then Next: 0.25 s, not counted);
  `test_pausedTimeIsntHeard`; `test_aLongPlayIsReportedEveryTenSeconds` (a 30 s tone, 11 s rendered: one open report
  of at least 10 s, none ended).
- [ ] **Step 2–4:** fail, implement, pass on GitHub. **Commit** "Listening on the phone goes to String's Stats".

### Task 9: The second agent's review

- [ ] **Step 1:** Ask the second agent to review the milestone's commits (PC and phone): the newest-wins rules, the
  marks, the hand-over and its timeout, the saved list, and anything that could harm the person's profile, marking which
  findings a real user would hit.
- [ ] **Step 2:** Each finding a real user would hit: a failing test first, the fix, the suites green on GitHub. One
  recheck of the fixes. Edge cases go to the ledger.

### Task 10: Ready for the try on a copy

- [ ] **Step 1:** DEVELOPING.md says how the write side works and how to try it on a copy (`--data <copy>`, the
  switch on in that copy only).
- [ ] **Step 2:** Tell the person what's left for them: when TestFlight is in, close String for a while so a copy can
  be tried with the real phone; turn the switch on for the real profile only after that try.
