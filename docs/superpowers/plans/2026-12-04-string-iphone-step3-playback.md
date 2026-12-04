# String for iPhone, milestone 3: the phone's copy and playback Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The phone keeps its own copy of every song (the original files, from Navidrome over Tailscale while the PC
is on) and plays the library with the PC off: Opus included, without gaps between songs, in the background, on the
lock screen and in Control Center, with headphone buttons, pausing for calls and when headphones come out.

**Architecture:** String's own decoder (`string-audio`'s Symphonia setup with `symphonia-opus`, gapless trimming and
the resampler) is built for iOS as a static library behind a small C interface, `string-phone-audio`, packaged as an
XCFramework on the build machine. Swift feeds its 48 kHz stereo frames to one `AVAudioPlayerNode`, scheduling the next
song's first buffers before the current one ends, so songs join sample for sample. `NavidromeClient` speaks the
Subsonic API with token login; `SongStore` keeps the files and a manifest in Application Support (excluded from
backup) and works out what to fetch and what to remove from each snapshot. `PlayerEngine` owns the queue, the audio
session, Now Playing info and the remote commands. Pure parts (download list, scheduler arithmetic, queue) are XCTest'd
with fakes; the decoder is tested on made-up tones on the PC and in the simulator.

**Tech Stack:** Rust (symphonia 0.6.1, symphonia-opus 0.1.3, rubato) for `aarch64-apple-ios`, `aarch64-apple-ios-sim`
and `x86_64-apple-ios`; Swift 6, SwiftUI, AVFoundation (AVAudioEngine, AVAudioSession), MediaPlayer
(MPNowPlayingInfoCenter, MPRemoteCommandCenter), URLSession, Security; Python 3 for the CI fake Navidrome.

**Spec:** `docs/superpowers/specs/2026-12-03-string-iphone-design.md` (Goals 2; The phone app: the phone's copy,
playback, the queue, away from the PC; Testing). Builds on plans 2a (screens), 2b (the hub) and 2c (pairing and the
snapshot, which carries each song's Navidrome id).

## Global Constraints

- iOS 26, Swift 6, SwiftUI; no third-party Swift packages. Always dark; every new screen passes `check-dark.py`.
- Ogg Opus is decoded by the app itself, never converted. The files on the phone are Navidrome's originals, unchanged
  (`/rest/download`), with covers from `/rest/getCoverArt`.
- Gapless between songs using exact sample counts (encoder delay and padding trimmed, as `string-audio` does).
- Background audio mode `audio`; session category `.playback`; Now Playing info and remote commands (play, pause,
  toggle, next, previous, seek); interruptions (a call pauses, resumes only when the system says to) and route changes
  (headphones out pauses).
- The first fill runs while the app is open, on Wi-Fi, with its progress shown; later syncs fetch new songs. A song is
  removed from the phone only when a snapshot marked `complete` lacks it; more than 20 at once asks first.
- Until a song is on the phone it streams from Navidrome when the PC answers; otherwise it shows as not yet downloaded.
- Secrets (Navidrome password, hub token) only in the Keychain. Song files and covers excluded from iCloud backup.
- Not in this milestone: crossfade, seek-bar loops, writing likes or listening back (milestone 4).
- No build tool or Rust target is installed on the person's PC; iOS builds happen on the build machine only.
- Names in fixtures are made up; test sounds are generated tones.

## Review Focus

- A song whose file is missing or unreadable on the phone (deleted, half downloaded, a format Symphonia refuses): it
  is skipped with a quiet note and the next one plays; nothing crashes or stalls. Task 5.
- An incomplete snapshot (String still reading): nothing is removed from the phone, however many songs it lacks.
  Task 4.
- Opus → AAC → FLAC hand-overs at different sample rates join without a gap or a click (exact frame totals). Task 2
  and Task 5.
- The app in the background for an hour with the screen locked keeps playing through song changes (the scheduler
  never runs dry). Task 6, checked on the real phone.
- Navidrome refusing the login, or the PC off mid-download: the downloads pause and say why in plain words; the files
  already fetched stay. Task 3 and Task 4.

---

### Task 1: String's decoder as a library the phone can call

**Files:**
- Modify: `native/string-audio/Cargo.toml` (an `output` feature, on by default, for cpal and the player; off for the
  phone), `native/string-audio/src/lib.rs` (`pub struct Stream`: open, info, seek, read at 48 kHz stereo)
- Create: `native/string-phone-audio/` (`crate-type = ["staticlib", "rlib"]`, `src/lib.rs` with the C interface,
  `include/string_phone_audio.h`), workspace member
- Create: `ios/StringTests/Fixtures/tones/` (2 s made-up tones: `tone.opus`, `tone.m4a` (AAC), `tone.flac`,
  `tone.mp3`, 44.1 and 48 kHz, made with FFmpeg on the PC and committed)
- Test: `native/string-phone-audio/tests/tones.rs`

**Interfaces:**
- Produces (C): `spa_open(path: *const c_char) -> *mut SpaStream` (null on failure, `spa_last_error()` says why),
  `spa_frames(s) -> u64` (exact playable frames at 48 kHz), `spa_read(s, out: *mut f32, frames: u32) -> u32`
  (interleaved stereo; 0 at the end), `spa_seek(s, frame: u64) -> bool`, `spa_close(s)`.

- [ ] Test first: each tone decodes to its exact length at 48 kHz (2 s → 96,000 frames, within the resampler's
  rounding of ±1), Opus included; reading in 1,000-frame pieces gives the same samples as one read; seek to frame
  48,000 then read equals the second half; a text file renamed `.opus` returns null with an error.
- [ ] Run on the PC (`cargo test -p string-phone-audio --release`): RED, then GREEN. `cargo test --workspace
  --release` stays green and String's own build is unchanged (`output` on by default).

### Task 2: The decoder on the phone

**Files:**
- Modify: `.github/workflows/ios.yml` (`rustup target add` the three iOS targets on the build machine, `cargo build
  --release -p string-phone-audio` for each, `lipo` the two simulator slices, `xcodebuild -create-xcframework` into
  `ios/build/StringPhoneAudio.xcframework`; never committed), `ios/project.yml` (link the framework, a module map)
- Create: `ios/String/Playback/Decoder.swift` (`final class Decoder`: `init(url:) throws(DecodeError)`, `frames`,
  `read(into: AVAudioPCMBuffer) -> Int`, `seek(to:)`)
- Test: `ios/StringTests/DecoderTests.swift` (the tones from Task 1, copied into the test bundle)

- [ ] Test first: in the simulator, each tone decodes to 96,000 ± 1 frames; an Opus buffer is not silence; a broken
  file throws `DecodeError.unreadable`. Push: RED (no `Decoder`), then GREEN.

### Task 3: Navidrome on the phone

**Files:**
- Create: `ios/String/Navidrome/NavidromeClient.swift` (token login: `u`, `t = md5(password + salt)`, `s`, `v=1.16.1`,
  `c=String`, `f=json`; `ping()`, `download(id:to:)`, `coverArt(id:size:to:)`), `ios/String/Navidrome/NavidromeLogin.swift`
  (Keychain, like `KeychainPairingStore`)
- Modify: `SettingsScreen.swift` (the Navidrome panel works: address, user, password, Check, plain-word result)
- Create: `ios/ci/fake-navidrome.py` (+ `test_fake_navidrome.py`): `ping`, `download`, `getCoverArt` for the fixture's
  `nd0001` and `nd0007`, serving the tones; a wrong password answers Subsonic error 40.
- Test: `ios/StringTests/NavidromeClientTests.swift` (with `StubProtocol`)

- [ ] Test first: the token is md5 of password + salt with a fresh salt per call; a Subsonic `status: failed` with
  code 40 reads "Navidrome didn't take that user and password."; connection refused reads "Navidrome isn't answering
  on your PC."; the download is written to a temporary file, then moved.

### Task 4: The phone's copy

**Files:**
- Create: `ios/String/Library/SongStore.swift` (manifest `songs.json`: song id → Navidrome id, file name, bytes;
  files in Application Support/String/songs, excluded from backup), `ios/String/Library/DownloadPlan.swift` (pure:
  snapshot + manifest → to fetch, to remove, needs asking), `ios/String/Library/Downloader.swift` (a sliding window of
  4 downloads at a time in a foreground session; on Wi-Fi only for the first fill; progress)
- Modify: Home and Settings (progress line and Storage panel from the store), `LibraryStore` (hands each new snapshot
  to the store)
- Test: `ios/StringTests/DownloadPlanTests.swift`, `ios/StringTests/SongStoreTests.swift`

- [ ] Test first (`DownloadPlan`): songs with a Navidrome id and no file are fetched; songs without an id are listed
  as "not in Navidrome"; an incomplete snapshot removes nothing; a complete one removes what it lacks; 21 removals
  need asking, 20 don't; a renamed song (same Navidrome id, new song id) moves in the manifest without a new download.
- [ ] Test (`SongStore`): the manifest survives a restart; a file missing on disk is fetched again; the folder is
  excluded from backup.

### Task 5: Playing, gapless

**Files:**
- Create: `ios/String/Playback/Schedule.swift` (pure: which song and frame each scheduled buffer holds, the playing
  position from the node's sample time), `ios/String/Playback/PlayerEngine.swift` (`@MainActor @Observable`: queue,
  play(list:from:), toggle, next, previous, seek; one `AVAudioEngine` with one `AVAudioPlayerNode` at 48 kHz stereo;
  a decoding queue keeps ~2 s scheduled and starts the next song's buffers before the current one's end)
- Modify: `NowPlaying` comes from the engine; `Shell` shows the mini player and Now Playing when something plays
- Test: `ios/StringTests/ScheduleTests.swift`, `ios/StringTests/PlayerEngineTests.swift` (a fake decoder)

- [ ] Test first: the position across a hand-over is exact (song A's last frame, then song B's frame 0); a song that
  fails to open is skipped and the next plays; previous within 3 s goes back a song, after 3 s restarts it; the end of
  a list continues as String does for the common cases (`string-core/src/queue/continuation.rs`: the album's or
  artist's next, Songs from the top).

### Task 6: A phone player: background, lock screen, headphones, calls

**Files:**
- Modify: `ios/project.yml` (`UIBackgroundModes: [audio]`), `PlayerEngine.swift` (AVAudioSession `.playback`,
  activate on play; MPNowPlayingInfoCenter title, artist, album, duration, elapsed, rate, cover; MPRemoteCommandCenter
  play, pause, toggle, next, previous, changePlaybackPosition; `interruptionNotification`: pause, resume only with
  `.shouldResume`; `routeChangeNotification` `.oldDeviceUnavailable`: pause)
- Test: `ios/StringTests/SessionEventsTests.swift` (the decisions as pure functions: interruption began/ended with and
  without shouldResume, each route-change reason)

- [ ] Test first, then the simulator shots: Now Playing playing, the mini player, a song not yet on the phone.
- [ ] On the real phone (the person, once TestFlight is set up): lock screen controls, AirPods, a call, an hour in the
  background.

### Task 7: Streaming what isn't downloaded yet

**Files:**
- Modify: `PlayerEngine.swift` (a song not on the phone, with the PC answering: fetched first through the downloader at
  the front of the line, played as soon as it's whole; otherwise "Not on your phone yet" and skipped)
- Test: `PlayerEngineTests.swift`

- [ ] Ruling to confirm with the person in the morning summary: playing waits for the whole file (a few seconds on
  Tailscale) rather than streaming part of it, so the decoder always reads a complete file.
