# String for iPhone, step 2a: the phone's look (mockups) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The phone app's main screens drawn in String's look with made-up sample data, plus three heading-font
candidates, shown to the person as simulator screenshots for their yes before anything is wired to real data.

**Architecture:** SwiftUI views over a small `Library` model whose shape mirrors step 2b's wire format, so the later
client plan only fills it from the hub. `SampleLibrary` fills it with made-up music. The look kit is the existing
`Palette` and `Tint`, a `Typeface` (SF Pro for text, a heading face, Cascadia Mono for numbers), `Covers` (String's
stand-in pattern ported from `covers.rs`, tinted the way String tints covers), and a few shared pieces: headings,
hairline panels, the glowing play button, String's record. The shell is String's own tab bar with a mini player above
it whose small record keeps the hero in view. `-screen` and `-heading` arguments pick what opens, and
`ios/ci/screenshots.sh` shoots each. Lyrics and Stats are mocked up with step 5, when they're built; the screens here
are the ones steps 2 to 4 need.

**Tech Stack:** Swift 6, SwiftUI, iOS 26, XCTest, XcodeGen, GitHub Actions `macos-26`; Python 3 + Pillow for the dark
check (in a venv on the runner, and on this PC).

**Spec:** `docs/superpowers/specs/2026-12-03-string-iphone-design.md` (Goals 1 and 3, The phone app, The look).

## Global Constraints

- iOS 26, Swift 6, SwiftUI only; no third-party Swift packages.
- Colours only from `Palette` and `Tint` (they equal `themes.rs` `STRING` exactly). Covers are the only other colour,
  and only when the library's `art` is `.colour`; the sample library uses `.tinted`, String's default (`set.artMono`).
- Always dark: `UIUserInterfaceStyle Dark`, every screen dark in light appearance too, a black launch screen. No white
  or light panels, no bright fills; the brightest things are text, the lit tab and the play button's glow.
- **Sample data is made up:** no real artists, albums, songs or people (String's public rules). Names like "Glass
  Harbour" by "Morrow Lane".
- Fonts must be SIL OFL (or the system's), each with its licence text in `ios/String/Resources/Fonts/licenses/`.
- **Downloading a font file needs the person's yes first** (file name, source, size). Without it, the work goes on
  with SF Pro only and the fonts step waits.
- String's wording for numbers: a song's time is `m:ss` with no hours (`theme.rs::time`: 3723 s → `62:03`); lengths
  are `duration(seconds, short)` from `screens/stats.rs` (`< 1 min`, `47 min`, `1 hr`, `1 hr 12 min`; short `<1m`,
  `47m`, `1h 12m`).
- The screens are mockups: buttons may do nothing, but nothing may look broken or unfinished.
- Push only the `iphone` branch (the person's standing yes for cloud builds).

## Review Focus

- Long and non-Latin names: a 70-character album title and a Japanese title must truncate cleanly and never run into
  the mono times. Sample data carries both; `SampleLibraryTests.test_hasLongAndNonLatinNames` pins it, and the
  screenshots show it (Task 4).
- Larger text (the iPhone's Text Size setting): Home at `extra-extra-extra-large` must still read, nothing clipped
  mid-word. Screenshot `dark-home-xxxl.png` (Task 5).
- Light appearance on the phone: every screen stays dark. `check-dark.py` fails the run otherwise (Task 5).
- Empty and tiny things: an empty playlist says so in plain words; a one-song album and a cover-less album look
  deliberate (the pattern). Sample data has each; `test_hasEmptyPlaylistAndSingle` (Task 1).
- The person's own phone: shots are taken on an "iPhone 17" simulator when the runner has one, so proportions match
  theirs. `pick-simulator.sh` prefers it (Task 5).

---

### Task 1: The library model, sample data and String's wording

**Files:**
- Create: `ios/String/Model/Library.swift`, `ios/String/Model/SampleLibrary.swift`, `ios/String/Model/Format.swift`
- Test: `ios/StringTests/FormatTests.swift`, `ios/StringTests/SampleLibraryTests.swift`

**Interfaces:**
- Produces (`Library.swift`), all `Sendable` value types:
  - `struct Song: Identifiable, Hashable { let id: String; let title, artist, album, albumKey, artistKey: String;
    let duration: Double; let number, disc, year: Int }`
  - `struct Album: Identifiable { var id: String { key }; let key, name, artist: String; let year: Int; let songs:
    [String] }`, `struct Artist { let key, name: String; let songs: [String] }`,
    `struct Playlist: Identifiable { let id, name: String; let songs: [String] }`,
    `struct Like { let song: String; let at: Date }`, `enum CoverArt { case tinted, colour }`
  - `struct Library { let songs: [Song]; let albums: [Album]; let artists: [Artist]; let liked: [Like]; let
    playlists: [Playlist]; let tint: Tint; let art: CoverArt; func song(_ id: String) -> Song?; func album(_ key:
    String) -> Album? }` (lookups through dictionaries built once in `init`).
  - `struct NowPlaying { let song: Song; let position: Double; let playing: Bool }`
- Produces (`SampleLibrary.swift`): `enum SampleLibrary { static let library: Library; static let nowPlaying:
  NowPlaying; static let recent: [String] /* album keys */ }`: 8 albums (two by one artist, one single, one with a
  70-character title, one titled in Japanese, one whose key has no cover), about 45 songs, 12 likes, 3 playlists of
  which one is empty.
- Produces (`Format.swift`): `func clock(_ seconds: Double) -> String`, `func length(_ seconds: Double, short: Bool)
  -> String`.

- [ ] **Step 1: Write the failing tests.**
  - `FormatTests`: `clock(0) == "0:00"`, `clock(5) == "0:05"`, `clock(187.9) == "3:07"`, `clock(3723) == "62:03"`,
    `clock(-4) == "0:00"`; `length(0, short: false) == "0 min"`, `length(30, false) == "< 1 min"`,
    `length(2820, false) == "47 min"`, `length(3600, false) == "1 hr"`, `length(4320, false) == "1 hr 12 min"`,
    `length(30, true) == "<1m"`, `length(4320, true) == "1h 12m"`.
  - `SampleLibraryTests`: `test_everyIdResolves` (album, artist, playlist and like ids are all songs);
    `test_songsSitOnTheirAlbum` (each song's `albumKey` names an album listing it);
    `test_hasLongAndNonLatinNames` (an album name of 60+ characters, and a title with a character above U+3000);
    `test_hasEmptyPlaylistAndSingle` (a playlist with no songs, an album with one song);
    `test_nowPlayingIsInTheLibrary`.
- [ ] **Step 2: Commit (`Phone: tests for the library model`), push the `iphone` branch and watch the run fail.**
  Run: `git push`, then `gh run watch <id> --exit-status` in the background. Expected: the build fails, `clock` /
  `SampleLibrary` not found.
- [ ] **Step 3: Implement** the three files to the interfaces. Times match `theme.rs::time` and `stats.rs::duration`
  rounding exactly (`clock` truncates; `length` rounds to whole seconds first).
- [ ] **Step 4: Commit (`Phone: library model and sample library`), push and watch the run pass.** Expected: green,
  all tests pass (the old three included).

Every later task works the same way: commit the tests and push to see them fail, then commit the code and push to see
them pass. No Mac here, so the runner is the compiler: one push is about six minutes.

### Task 2: Covers as String draws them

**Files:**
- Create: `ios/String/Theme/Covers.swift`
- Test: `ios/StringTests/CoversTests.swift`

**Interfaces:**
- Produces: `enum Covers { static func seed(_ s: String) -> UInt32; static func pattern(seed: String) -> CGImage;
  static func tinted(_ image: CGImage, tint: Tint) -> CGImage }`. `seed` is the FNV-1a fold over UTF-16 code units
  from `covers.rs::pattern` (`2166136261`, `^ unit`, `&* 16777619`). `pattern` is 176×176, the same five styles, lit
  pixels `(61,61,62)`, dark `(12,12,13)`. `tinted` applies `process_image`'s tint step (read it in `covers.rs` below
  `fn process_image`: luminance `(0.213 r + 0.715 g + 0.072 b) / 242`, times the tint's RGB) with its clamping.
- The sample library's covers are `pattern(seed: album.key)` then `tinted`.

- [ ] **Step 1: Write the failing tests.** `test_seedMatchesString`: `seed("Glass Harbour") == 422478428`,
  `seed("Morrow Lane") == 2492052531`, `seed("a") == 3826002220` (values from the Rust formula). `test_styleFollowsSeed`:
  the style index is `seed % 5` (3, 1, 0 for those). `test_patternIsStable`: the same seed gives identical bytes twice;
  every pixel is one of the two colours. `test_tintedWhiteIsTheTint`: a white pixel tinted with `.arc` comes out as
  the formula's value for (255,255,255) (compute it in the test from the formula, written out).
- [ ] **Step 2: Push and watch it fail.** Expected: `Covers` not found.
- [ ] **Step 3: Implement** `Covers.swift`.
- [ ] **Step 4: Push and watch it pass.** Expected: green. Commit message: `Phone: covers drawn and tinted as String does`.

### Task 3: Type: SF Pro, the heading candidates, Cascadia Mono

**Files:**
- Create: `ios/String/Theme/Typeface.swift`, `ios/String/Screens/FontsScreen.swift`,
  `ios/String/Resources/Fonts/*` and `ios/String/Resources/Fonts/licenses/*.txt`
- Modify: `ios/project.yml` (`UIAppFonts` under the app's `info.properties`, one entry per bundled file),
  `ios/String/Main/ScreenRoute.swift` (`.fonts`)
- Test: `ios/StringTests/TypefaceTests.swift`

**Interfaces:**
- Produces: `enum Heading: String, CaseIterable { case sf, barlow, ddin; static func from(arguments: [String]) ->
  Heading /* "-heading <raw>", default .sf */; func font(_ size: CGFloat) -> Font; var label: String }` and
  `enum Typeface { static let heading = Heading.from(arguments: ProcessInfo.processInfo.arguments); static func
  ui(_ size: CGFloat, _ weight: Font.Weight) -> Font; static func mono(_ size: CGFloat) -> Font }` (a `let`, so Swift
  6's concurrency checks accept it).
- Candidates: `sf` = SF Pro, condensed width, semibold (built in). `barlow` = Barlow Semi Condensed SemiBold (OFL,
  github.com/jpt/barlow). `ddin` = D-DIN Bold (Datto, OFL, fontlibrary.org). Mono = Cascadia Mono Regular (OFL,
  github.com/microsoft/cascadia-code releases). Headings are uppercase with letter spacing near String's HUD labels
  (Bahnschrift 600, see the PC screenshots); the candidates differ only in face.
- The fonts screen shows each candidate in turn on one page: its name and licence in small mono, then "RECENTLY
  PLAYED", "ALBUMS · 8", an album title at the album screen's size, and "12 SONGS · 47 MIN".

- [ ] **Step 1: Ask the person** for the three downloads: each file's name, where it comes from, its size, and that
  it's free under the OFL. Read each licence before asking; if a source isn't the font's own (author's or
  publisher's) or isn't OFL, drop that candidate and say so. On no answer yet, do Task 4 with `sf` only and return
  here.
- [ ] **Step 2: Write the failing tests.** `TypefaceTests`: `test_headingFromArguments` (`["-heading","barlow"]` →
  `.barlow`; none or unknown → `.sf`); `test_bundledFontsLoad` (`UIFont(name:size:)` is non-nil for each bundled
  file's PostScript name, read from the file at download time).
- [ ] **Step 3: Push and watch it fail.** Expected: `Heading` not found.
- [ ] **Step 4: Add the files, `UIAppFonts`, `Typeface.swift` and the fonts screen.**
- [ ] **Step 5: Push and watch it pass.** Commit message: `Phone: heading candidates and Cascadia Mono`.

### Task 4: The pieces and the screens

**Files:**
- Create in `ios/String/UI/`: `HeadingText.swift`, `Hairline.swift` (hairline panel and rule), `CoverView.swift`,
  `Record.swift`, `PlayButton.swift`, `SongRow.swift`, `TabBar.swift`, `MiniPlayer.swift`
- Create in `ios/String/Screens/`: `HomeScreen.swift`, `LibraryScreen.swift`, `AlbumScreen.swift`,
  `PlaylistScreen.swift`, `NowPlayingScreen.swift`, `QueueScreen.swift`, `SearchScreen.swift`, `SettingsScreen.swift`
- Delete: `ios/String/Screens/HomePlaceholder.swift`, `ios/String/Screens/AboutScreen.swift` (Settings takes over
  the version and the logo credit)
- Modify: `ios/String/Main/ScreenRoute.swift`, `ios/String/Main/StringPhoneApp.swift`,
  `ios/StringTests/ScreenRouteTests.swift`, `ios/ci/screenshots.sh` (its `for screen in home about` becomes every
  route but `fonts`, so each push shows the new screens)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `enum ScreenRoute: String, CaseIterable { case home, albums, artists, songs, liked, playlist, album,
  nowplaying, queue, search, settings, fonts }` with the existing `from(arguments:)` (unknown → `.home`); `about` is
  gone. `album` opens the sample's first album, `playlist` the first playlist, `nowplaying` and `queue` open over the
  shell with `SampleLibrary.nowPlaying`.
- Layout decisions (the rest is the builder's, judged on the screenshots):
  - Read first, before drawing: the PC self-test's shots in the main checkout's `test-runs/readme-showcase-mono/out/`
    (`03-home`, `05-albums`, `07-album`, `01-songs`, `02-now-playing`, `41-settings`). The phone is String on a
    narrow screen, not a new design.
  - The shell: String's own tab bar (Home, Library, Search; uppercase heading-face labels, a hairline above, the
    current tab lit in the tint with String's soft glow, the others muted), and above it the mini player: a small
    String record with the cover as its label, title and artist, the play button. Not the system tab bar.
  - Library: one screen with a switch along the top for Albums · Artists · Songs · Liked · Playlists (count beside
    each in mono). Albums is a two-column grid of covers.
  - Album: the cover large, the title in the heading face, artist · year · `length` in mono, Play (the glowing round
    button) and Shuffle, then the songs with mono numbers and times.
  - Now Playing: String's record as the hero (grooves, the cover as the label, the tick ring; still, since nothing
    plays in a mockup), title and artist, like, the seek line with mono times, previous / play / next, then Lyrics,
    Queue and Add to playlist as quiet text buttons. The record's motion and the live ring come in step 5.
  - Settings: String pairing ("Not paired yet. Turn on Settings → Phone in String on your PC."), the Navidrome login
    (address, user, password, empty), Storage (songs on this phone, space used: sample numbers), the build ("Version
    0.1.0 (1) · good until <date>" in mono), and the logo credit "Logo by awepollyon" as String shows it.

- [ ] **Step 1: Write the failing test.** `ScreenRouteTests`: every `allCases` raw value parses to itself; `about`
  and `nope` → `.home`; no `-screen` → `.home`.
- [ ] **Step 2: Push and watch it fail.** Expected: `.albums` and the others missing.
- [ ] **Step 3: Build the pieces, then the screens**, a few per push. Each push must build; read the failing log
  before the next.
- [ ] **Step 4: Push and watch it pass,** then download the screenshots and look at every one. Commit messages name
  the screens added.

### Task 5: Shots of every screen, the dark check, and the review page

**Files:**
- Create: `ios/ci/check-dark.py`, `ios/ci/test_check_dark.py`, `ios/ci/review-page.py`
- Modify: `ios/ci/screenshots.sh`, `ios/ci/pick-simulator.sh`, `.github/workflows/ios.yml`

**Interfaces:**
- `check-dark.py <dir>`: for every `.png`, mean luminance (Rec. 709) at most 40 of 255 and at most 4% of pixels at
  200 or above; prints one line per file and exits 1 if any fails.
- `screenshots.sh`: dark appearance for every route except `fonts` (`dark-<route>.png`); light appearance for `home`
  and `nowplaying` (`light-<route>.png`); `fonts` once; each heading candidate on `home`, `album` and `nowplaying`
  (`font-<heading>-<route>.png`); `home` with `xcrun simctl ui <udid> content_size extra-extra-extra-large`
  (`dark-home-xxxl.png`, then back to `large`); the launch shot as now.
- `pick-simulator.sh`: a device named exactly `iPhone 17` on the newest iOS 26+ runtime when there is one, else the
  current rule; the chosen name goes to stderr for the log.
- `review-page.py <dir>`: writes `<dir>/index.html`: a dark page (String's bg and text colours) with the screens in
  order, the font candidates side by side per route, then the light-appearance and larger-text shots, each captioned.
- The workflow runs `check-dark.py` on the screenshots in a venv (`python3 -m venv`, `pip install pillow`) after
  `screenshots.sh`, before the upload, so a bright screen fails the run but the shots still upload (`if: always()` on
  the upload).

- [ ] **Step 1: Write the failing test.** `test_check_dark.py` (plain `unittest`): makes a near-black 100×100 PNG and
  one with a 30×30 white square, and a 100×100 mid-grey (70) one; `check-dark.py` passes the first and fails the other
  two. Run: `python ios/ci/test_check_dark.py`. Expected: fails, the script doesn't exist.
- [ ] **Step 2: Write `check-dark.py`.** Run the test. Expected: passes.
- [ ] **Step 3: Update the two shell scripts, the workflow, and `review-page.py`;** push. Expected: green, and the
  log shows the simulator's name and every shot passing the dark check.
- [ ] **Step 4: Download the shots** into the main checkout's `test-runs/iphone-shots/<run id>/` (`gh run download
  <id> --name screenshots`), run `review-page.py` on them, and look at every shot: could it belong to any app, is
  there one obvious first look, could any detail pass for a bug, is anything bright? Fix and push until none could.
- [ ] **Step 5: Show the person** the review page (SendUserFile, render) and ask two things: which heading face, and
  what's wrong or missing on any screen. Keep their verdict, in their words, with the other design verdicts (outside
  this repository).
- [ ] **Step 6: Apply the verdict.** Make the chosen face the only heading (drop `-heading`, the other files and
  licences, and their `UIAppFonts` lines; keep `fonts` out of the routes), fix what they named, push, and show the
  changed screens once more.
