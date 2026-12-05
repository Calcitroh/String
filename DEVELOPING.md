# Developing String

String 2.x, the version people install, is the native Rust program in `native\`: see
[String 2.0 (native)](#string-20-native) below. Everything before that section describes String 1.x, the web player in
`src\`, which is still built for the 1.x → 2.x upgrade test (`tests\test-update-20.ps1`).

String 1.x is a WPF + WebView2 app (.NET 10, Windows): a small host window (`src\App.cs`) around a web page
(`src\wwwroot\`) that is the whole player. The page talks to the host through `window.belt` (`src\wwwroot\host.js`).
Dark and monochrome on purpose: contrast and weight do the work colour would do.

## Layout

- `src\App.cs`: the host. Single instance (`StringApp.*` mutex and events; `--quit` asks a running copy to save and
  close), window placement, dark title bar, no white flash. Serves the page at `https://string.example/` and
  `/_media/<path>`: a sound or picture from any folder, read-only, Range answered with 206. Range bodies always go out
  through `SliceStream`: WebView2 rewinds a seekable stream before reading it. The Range header is read before the
  file is opened (a number too big is a 416). `load` reads state.json and listening.json together; a read that fails
  (a lock, broken JSON) is an error, never empty defaults: the page shows "Your library could not open" with Try again,
  and the host refuses `save` / `store` until the page has sent `profileReady` after a good load (so nothing overwrites
  good data).
  - **Saving:** `state.json` and other `<name>.json` (listening stats) are written one after another off the window's
    thread, with a daily copy in `Documents\String Backup\` (60 kept), and every write is answered
    (`{ kind: 'saved', name, seq, ok, error }`). `host.js` keeps a write that failed (a full or locked disk), toasts
    once, retries every 10 s and says when it's saved again. Closing waits for the writes; if one failed, String stays
    open and the page asks (`closeBlocked`: "Keep String open" or "Close anyway" → `closeAnyway`). A page that never
    answers the flush is closed regardless. `WriteAtomic`: one write per file at a time, each with its own temporary
    name. Unexpected errors and failed saves go to `<data>\errors.log`.
  - **Calls for the page** (`belt.native.*`): paths, list, stats, readText, writeText and copy (only into the data
    folder), mkdir, pickers, reveal, dropped files, run (only `.exe`s in String's own folder or the data folder, with
    Python told to speak UTF-8), recycle (song files to the Recycle Bin via SHFileOperation with FOF_ALLOWUNDO, only
    from the Duplicates page after the person's yes; in a self-test into the test's data folder instead), replaceSong
    (an existing song file swapped for new bytes with File.Replace, the first original kept in
    `<data>\tag-backup\<path hash> <name>`).
  - **Taskbar thumbnail buttons** (previous, play/pause, next under String's taskbar preview): WPF `TaskbarItemInfo`;
    a press goes to the page as `{ kind: 'media' }` (`belt.onMedia`), and the page's `belt.setPlaying` swaps
    play/pause; glyphs turn dark if Windows' taskbar is light.
  - The `*.old` files a developer update left (in use while it ran) are deleted at start: only those
    `install-update.ps1` listed in `app\update-old.txt`.
  - `--smoke-test` runs the page's self-test off-screen (below).
  - **Hidden or minimised:** the host hides the WebView2 control (so Chromium stops drawing), sets its
    `MemoryUsageTargetLevel` to Low until it's shown again, and tells the page (`hide` / `show`): the visualizers, the
    seek bar, the lyrics and every CSS animation (`:root.string-hidden`) stop. The browser runs with
    `--disable-background-timer-throttling` (a hidden page's timers are otherwise slowed to once a minute after five
    minutes unless it's audibly playing, and muted playback still needs the 30 ms loop check and its hand-overs) and
    `--js-flags=--optimize-for-size` (the page's JavaScript takes about a third of the memory).
- **Your own look:** the host serves `<data>\look\` at `/_look/[v<n>/]<file>` (css, pictures, fonts only; never
  outside the folder or through a link inside it; each file read whole and closed, so an editor's save never finds it
  held; a missing look.css is an empty sheet), watches it (and the data folder for the look folder itself appearing or
  being replaced) and posts `{ kind: 'look' }`. `host.js` appends the link to the head, after String's own styles, in
  the background (so a slow `@import` never holds up the player; not in index.html, so a person's edited index.html
  survives updates) unless `localStorage['string.lookOff']`; each reload uses a new `v<n>` so same-named pictures load
  fresh, and swaps the sheet only once the new one has loaded. Settings → Look: Open folder (`lookFolder`: makes it
  with `wwwroot\look-starter.css`, examples all commented out) and "Use my look.css" (`set.look`).
- **Updates** (`src\Updater.cs`): an installed copy (`setup\installed.txt` names its own folder) asks GitHub for the
  newest release of `UpdateRepo` (`/releases/latest`; drafts and pre-releases don't count) once a day, unless Settings
  → Updates turns that off (`set.updates`). Installing downloads `String.zip` (progress as `{ kind: 'update' }`),
  checks `String.zip.sig` (ECDSA P-256 over SHA-256 of the whole zip) against `UpdateKey`, unpacks it into
  `<data>\updates\`, checks `app\setup\version.txt` inside says the version the release is named for (so an older
  signed release can't be passed off as new), and runs that release's own `app\setup\install.ps1 -To <this folder>` in
  a console window of its own (a generated `update.cmd`). The installer closes String (which saves first), keeps the
  person's changes, and opens the new String. A copy built from source never updates itself. `--update-feed` and
  `--update-key` (self-tests only) point it at `tests\fake-github.js`.
- `src\wwwroot\host.js`: `window.belt`, the page's calls to the host. Also the toast and the glyph set.
- `src\wwwroot\`:
  - `tags.js`: the pure tag reader (ID3v2/v1, FLAC, MP4, Ogg Vorbis/Opus, WAV; reads only the bytes it needs;
    `readLyrics` for lyrics inside a song: USLT, TXXX:LYRICS and TXXX:USLT (how FFmpeg writes them), Vorbis LYRICS, MP4
    ©lyr).
  - `library.js`: scanning and the tag cache (`library.json`). A folder that can't be listed keeps the songs already
    known under it; a song whose tags couldn't be read (`readError`) is read again at the next scan.
  - `player.js`: two decks (gapless hand-over, crossfade, fades), the queue, presence.json, listening ticks, and the
    loop (`N.S.loops[track id] = { a, b }`: set by right-clicking the seek bar or `[` `]`, remembered per song,
    checked every 30 ms while playing, a 40 ms sound dip at the jump, the heard time counted up to the loop's end; at
    least a second long, and a shorter saved one counts as none; a looped song never preloads or crossfades). At the
    end of a list play goes on (not with Repeat on, a loop, or `set.autoplay === false`): the next album or artist in
    their page order, Songs from the top, and after Liked, a playlist or a search the library's other songs (same
    artist first). That list is picked near the end of the last song (`continuation`, held in memory and never
    saved) so preload, gapless and crossfade work across it, and joins the queue when it starts. `q.listStart` is where
    the list now playing begins and `q.past` the earlier lists' starts and contexts: Repeat All repeats only the list
    now playing, Previous can still go back. `P.context(i)` is the list a queue place belongs to. Hidden songs never
    play. `P.history` is this run's last 80 songs that really started (the queue's Recent tab).
  - `lyrics.js`: lyrics for the song playing: a .lrc next to it, then the song's own, then LRCLIB (only after the
    person's yes, `set.lyricsOnline`), kept in `lyrics\` in the data folder for good. Be gentle with LRCLIB (it runs
    on donations): a song is asked about once (`asked` in its cache file), "nothing found" again only after 30 days,
    only once a song has stayed 1.2 s in the lyrics view (skipping asks nothing), and an ask that failed (offline,
    busy) is never remembered. LRC parsing, the current line and LRCLIB match picking are pure (Node-tested).
  - `translate.js`: lyric translation by a model on this PC through Ollama (Translate in the lyrics header, or T;
    `set.translate`, `trLang`, `trModel`, default the best downloaded: Qwen 3 14B first): the whole song in one request,
    repeated lines once, `think: false` for thinking models, the reply streamed as "N| text" lines into the view, kept
    in `translations\`. The prompt (the same words in String 2.0's `string-lyrics`, checked by a test) asks for slang's
    meaning, the song's tone and its swearing; changing it means raising `CACHE_VERSION` in both, so translations
    made with the old one are redone.
  - `dupes.js`: `duplicates()` for the Duplicates page (route `dupes`, Library → Find duplicates): copies are *sure*
    (same title once "(Official Video)"-like brackets are gone, same artist, length within 2 s, and the same album, no
    album on one side, or a single named after the song: an "Intro" on each of two albums is only a maybe) or *maybe* (same title
    before any brackets / " - " / "feat.", same length, another or no credit); best copy first (lossless, bitrate, then
    the page's `prefer`: the folder holding most songs, then liked / in a playlist / played). The page lets you play
    each copy, pick the one to keep (sure copies of it are ticked, maybe ones not), then Hide in String (`S.hidden`, the
    file stays) or Move to the Recycle Bin (asks first). Either way `mergeCopy` gives the kept copy the dropped one's
    like, plays, loop, listening time (`N.stats.merge`), playlist places and queue spot; a copy playing when recycled
    hands over to the kept one at the same moment. "Not the same" (maybe groups) stores the pairs in `S.notDupes`.
  - `stats.js`: listening time (`listening.json`: per day, hour, artist and song, and `p`: the part heard on a
    phone; the model is pure and Node-tested). `phone.js`: phone listening through Navidrome on this PC, whose
    `scrobbles` table is its play history; each new play (`S.phone.after` = the last play number counted) becomes the
    whole song in Stats at the time it was played, under String's names when String has the file. A moment after
    start, every 5 min, and when the window comes back; `set.phoneStats === false` stops it.
  - `viz.js` the visualizers: drawn only while String is in view and music plays, or while the bars fall and the
    record coasts to a stop after a pause; the audio mixer (Web Audio) sleeps after a pause's fade and wakes on play.
    `art.js` covers: thumbnails per size (176, 420, 960 px), identical embedded pictures share one (SHA-256 of the
    bytes), at most two full-size pictures decoded at a time, album and artist cards past the first 24 draw their
    stand-in pattern only when scrolled near. `string.js` the screens, `hud.css` the HUD look (tints Mono / Arc /
    Ember), `string.css`, `selftest.js`. The filter on Songs, Liked and playlists keeps its text while the same list
    redraws and clears when you leave it; a filtered list keeps `positions` (each shown row's place in the whole
    list), so Delete, menus and playing act on the rows shown, and a playlist can't be reordered while filtered.
- `presence\`: the Discord helper `string-presence.exe` (published into `app-new\presence\`). It follows
  `presence.json` and talks to Discord's `discord-ipc-N` pipe (only one whose server runs as the same Windows user in
  the same session: pipe names are shared by everyone signed in) with the person's own application ID: activity type 2,
  `status_display_type` from the setting, at most one update per 4.2 s, cleared on pause and when a stale song's time
  bar has run out; optional covers (song + artist only, off by default) from Apple's iTunes search, then Deezer's,
  remembered in `discord-covers.json` ("v2" keys). String closes its stdin at once, so it watches its parent process
  to stop with String.
- The host's `lrclib` call (`belt.native.lrclib(path)`) is the one door to LRCLIB: only `/api/` paths, with String's
  User-Agent; `--lrclib <url>` (self-tests only) points it at `tests\fake-lrclib.js`.
- Ollama (`ollamaModels`, `ollamaChat`: a streamed chat delivered like a program's output lines): the host starts
  `%LOCALAPPDATA%\Programs\Ollama\ollama.exe serve` if Ollama isn't running, and stops that one when String closes (an
  Ollama the person runs is left alone); requests ask `keep_alive: 3m`, so the model leaves the graphics card soon.
  `--ollama <url>` (self-tests only) points it at `tests\fake-ollama.js`; a self-test never starts the real one.
- The host's `navidromePlays(after)` reads Navidrome's database read-only with Microsoft.Data.Sqlite (its path from
  `DataFolder` in `C:\Program Files\Navidrome\navidrome.ini`, else `C:\ProgramData\Navidrome\navidrome.db`): scrobbles
  joined to media_file and library, as full paths. `--navidrome-db <file>` (only with --smoke-test) points it at the
  database `tests\fake-navidrome.js` makes; a self-test never reads a real one.
- The icon is String's logo, by awepollyon: `native\icon\logo.png`. `python native\icon\logo-to-icon.py` makes
  `src\Assets\String.ico` / `.png`, String 2.0's copies and `src\wwwroot\string-icon-credit.png` from it (Pillow).
  The first time String starts with it, a card above the player bar credits its maker until closed (`iconCredit` in
  string.js, `#stringIconCredit`, its layout on the element because an update keeps a person's edited string.css;
  `set.iconCreditSeen`, shared with String 2.0). The installer then tells Windows icons changed, without waiting.

Data: `%LOCALAPPDATA%\String\` (state.json, listening.json, library.json, presence.json, discord-covers.json,
window.json, errors.log, lyrics\, translations\, tag-backup\, look\ (the person's own look), addons\, updates\,
webview\).

## Add-ons

Extra features a person installs: a folder `<data>\addons\<id>\` (`id`: lowercase letters, digits, dashes) with an
`addon.json`:

```json
{ "id": "example", "name": "Example", "version": "1.0.0", "scripts": ["example.js"], "styles": ["example.css"] }
```

The host lists them (`belt.native.addons`, skipping a broken `addon.json` and any file named outside the add-on's own
folder) and serves their files at `/_addon/<id>/<file>` (scripts, styles, pictures, fonts; nothing outside the folder,
never through a link inside it). `host.js` adds their styles (before the person's own look, which stays on top) and
then their scripts in order, once the page's own scripts have run; String's start waits for them
(`belt.addonsReady`). A script uses `N.addons` (in `string.js`):

- `page(name, fn)`: a page at route `name`; `fn(viewElement, argument)` draws it.
- `sidebarButton({ id, title, icon, route })`: a small button by "Playlists" that opens a route.
- `librarySection(fn)`: `fn()` returns HTML for the Library page.
- `editInfoNote(fn)`: `fn(track)` returns a sentence for Edit info, or `''`.
- `tests`: async functions `fn(ctx)` the self-test runs (`ctx` has `check`, `sleep`, `waitFor`, `step`, `paths`,
  `media`, `lower`, `L`, `P`, `U`, `N`).

and hears what String does through `N.on`: `'cacheLoaded'`, `'booted'`, `'edited'` (a song's id), `'merged'`
(`{ from, to }`: a duplicate dropped for the copy kept), `'removed'` (the ids of song files moved to the Recycle Bin).
`N.ui.h` has small helpers for drawing (`$`, `$$`, `esc`, `attr`, `plural`, `enc`, `pageTitle`). Add-ons run as part
of String: only install ones from someone you trust.

## Build, test, install

FFmpeg makes the test songs: have `ffmpeg` on the PATH, or set `FFMPEG` to its path.

```
dotnet publish src\String.csproj -c Release -o app-new
dotnet publish presence\Presence.csproj -c Release -o app-new\presence
node tests\test-tags.js
node tests\test-stats.js
node tests\test-lyrics.js
node tests\test-translate.js
node tests\test-dupes.js
node tests\test-player-regressions.js
node tests\test-presence.js
node tests\test-profile-recovery.js
powershell -File tests\run-selftest.ps1
powershell -File tests\measure.ps1 [-LongHidden] [-Trace]
powershell -File install-update.ps1
```

- `tests\`: `test-tags.js` (makes test songs with FFmpeg in `test-runs\string-media`, some with lyrics and a .lrc),
  `test-stats.js`, `test-lyrics.js`, `test-translate.js` (including odd model output that must not freeze the page),
  `test-dupes.js`, `test-player-regressions.js` (page modules in a Node vm with a fake host and clock: queue inserts,
  legacy queue restore, a folder added mid-scan, hour-long saving, saves the disk refused, unreadable folders, loops,
  lyrics retries), `test-profile-recovery.js` (a copy of app-new in test-runs with locked state/listening files:
  nothing overwritten, Try again recovers; needs app-new), `test-presence.js` (a fake Discord on a pipe of its own,
  never a real Discord, and fake Apple and Deezer searches), `fake-lrclib.js`, `fake-ollama.js`, `fake-navidrome.js`
  (a WAL SQLite file with Navidrome's three tables, made with node:sqlite), `fake-github.js` (releases signed with a
  key of its own: a good one, a tampered one, one that lies about its version, an older one, none).
- `measure.ps1` (needs app-new; `-Build <folder>` measures another build, e.g. a release to compare against): a
  library of 1,200 short songs with full-size covers (`measure-library.js`, FFmpeg) and a copy of the build whose
  self-test is `measure-page.js`, run with `--smoke-test`: playing on Songs, on Albums, in Now Playing and in
  synced Lyrics, then paused, minimised and playing, and after opening every album.
  `test-runs\measure-<time>\processes.csv` has each process's private working set (MiB, median of three samples)
  and CPU (100% = one logical processor); `data\<phase>.json` and `<phase>-end.json` hold the visualizer's frame
  count and time, so frames per second is their difference. `-LongHidden` adds five minutes minimised with a muted
  loop: rerun it after changing WebView2's settings. `-Trace` (Node 22+) also records a Chromium performance trace of
  Albums, Now Playing and Lyrics (`measure-trace.js`): per redraw, the time in script, style, layout, paint, raster
  and the GPU process.
- `run-selftest.ps1`: the in-window self-test against the fakes, each run in its own `test-runs\selftest-<time>\`,
  muted and off-screen, with `results.txt` and a screenshot per step; it closes itself and exits 0 only on a finished
  run ending "N passed, 0 failed". It plants a small probe add-on (and a broken one, and one naming files outside its
  folder); `-Addon <folder>` tests a real add-on too, and `-Exe <String.exe>` another build. Tests never ask real
  online services.
- `install-update.ps1` (for a copy built from source): asks the String running from `app\` to save and close, refuses
  an app-new missing its parts, copies `app-new\` over `app\`, removes files its own last install put there that the
  new build no longer has (`app\update-files.txt`; nothing else in `app\` is touched), adds a Start menu entry on the
  first install, and reopens it.

## Releases

`pwsh -File tools\release.ps1 [-Version 1.2.0] [-Notes "..."] [-Publish]` makes `release\String.zip`: a self-contained
build (no .NET to install; the Discord helper self-contained and trimmed) with, from `tools\share\`: `Install
String.cmd` → `app\setup\install.ps1`, and the notes `Read me first.txt` and `Phone setup.txt`. Licences go in
`app\licenses\` (runtime and WebView2 from the NuGet packages, the rest from `tools\share\licenses\`).
`app\setup\version.txt` is the version; `app\setup\files.txt` lists every program file (SHA-256, size, path, then
`#end<TAB>count`). It refuses to zip data files, debug files, or anything holding the build PC's user or profile name.
With the release key at `%USERPROFILE%\.string-release\release-key.pem` (its public half must be `UpdateKey`), it
signs the zip (`release\String.zip.sig`); `-Publish` puts both on GitHub with the GitHub CLI.

For 2.0, run `pwsh -File tools\release-native.ps1 -Full -Version 2.0.0`. It checks the version against
`string-app` and the finished executable. It writes the same `release\String.zip` and detached signature used by
installed 1.x and 2.x copies. The zip contains `Install String.cmd`, `Read me first.txt`, `app\String.exe`, the
native licences and the same `app\setup` scripts and manifest. Both updaters must recognize the signing key.
Without a key, the builder produces an unsigned zip for manual testing. Full native publishing is disabled.

The installer (per user, no admin): `%LOCALAPPDATA%\Programs\String`, Start menu and desktop shortcuts, an HKCU Apps
entry that runs `setup\uninstall.ps1` (Windows PowerShell by its full path, as in `Install String.cmd`); the installed
copy loses Windows' downloaded-file mark. It copies each file listed in `files.txt` into a sibling `String.new-*`,
reading it once with writers kept out and checking its size and SHA-256 on the way (`Copy-Checked`; hashes through
.NET: Get-FileHash vanishes when Windows PowerShell 5.1 inherits pwsh's PSModulePath, so the .cmd clears it), so what
is installed is what was checked; files.txt, version.txt and imports.txt are read from checked bytes or the new copy,
never the unzipped folder again. A running String is closed by setting its `StringApp.Quit` event (no program is
started); before that, an in-app update lets go of the lock String 2.2.0 and older 2.x updaters hand it on the data
folder (`Release-FolderLock`: only a folder handle with their exact access), which kept String from saving as it
closed. The 2.x updater now pins its folders sharing writes, so saves go on while an update is prepared. Then it swaps and writes `setup\installed.txt`;
the next update and the uninstaller remove only listed files inside the folder, never through a link, and the
uninstaller runs only where that mark names its folder. An update keeps the person's own changes: every file in the
installed copy that isn't listed-and-unchanged is copied to `<install> edits\<date time>\` first, then carried into
the new copy; where the update changed the same file, CSS/pictures/fonts stay theirs (the update's saved in
`<date time> (the update's versions)\`) and code takes the update's. The old copy goes file by file, only what is
String's unchanged or identical to its saved copy. The uninstaller copies every edited listed file out before removing
anything, and deletes data only after a typed `yes`. Those files stay plain ASCII and Windows PowerShell 5.1
compatible.

On the move from 1.x to 2.0, the installer retires the bundled .NET runtime, WebView2 files, web pages and
presence helper. Edits to retired files and additions inside the old web, runtime or helper folders are saved in the dated
edits folder. Other personal files carry forward. Only 1.x checks for the WebView2 runtime.

Testing the installer: never run it (or the uninstaller) with default parameters on a PC whose String you use (they
would take over its Start menu entry and its data), and never start an installed test copy without `--smoke-test`:
`--quit` and the single-instance signals are shared with a running String. Set `-To -Menu -Desktop -AppsKey`,
use `-NoStart` for installation and `-Data -DataChoice keep` for removal.

`pwsh -File tests\test-update-20.ps1` builds 1.3.1, saves its zip, then builds 2.0.0. To replay archives,
pass `-LegacyZip <1.3.1 zip> -NativeZip <2.0.0 zip>` with their adjacent `.sig` files. The test checks any
supplied signatures, performs a clean install and a migration with Windows PowerShell 5.1, compares the profile
and program files, checks the shortcuts and exercises uninstall. It runs the upgraded player's muted, off-screen
self-test with generated songs. Each run prints its folder under `test-runs\`, including `smoke\results.json`.

## String 2.0 (native)

`native\` is String rebuilt as a native program in Rust: a Cargo workspace on the MSVC toolchain
(`native\rust-toolchain.toml`; it needs Visual Studio Build Tools' C++ tools). It reads and writes the same data
folder and files as the web version, with the same single-instance names (`StringApp.*`), so only one of the two runs
at a time.

- `string-core`: the library scan and tag reading (lofty), the saved documents (state.json, listening.json,
  library.json: guarded reads, atomic writes, the daily backup and, the first time a profile opens each day, a copy as
  it was found in `<backup>\opened\<date>\`), the queue and the listening model. Backups go through `data\guard.rs`:
  the backup folder is resolved once (configured inside the data folder, as with `--data`, it must resolve there), and
  a file copied into a backup is read through one handle whose final path lies directly in its folder with no other
  name, so links in a shared profile can't copy another file in or send the cleanup elsewhere. A scan (and, in
  string-extras, the Spotify history search and the drop sorter) follows each real folder a link leads to once, so
  many links to one folder can't multiply the work. `stringctl` inspects, round-trips or
  scans a data folder. Unlike 1.x, Next pressed on a list's last song goes on to the next list even with Repeat One or
  a seek-bar loop on (those repeat a song that ends by itself); only Repeat All wraps, and with "keep playing" off it
  stops at 0:00.
- `string-audio`: decoding (Symphonia), the two decks, gapless and crossfade, loops, the output device. Songs play
  at 8–768 kHz (`resample::RATES`); a file claiming another rate is refused like an unplayable song, before the
  playing one is let go.
- `string-lyrics`: lyrics (.lrc, the song's own, LRCLIB) and translation through Ollama.
- `string-extras`: duplicates, Edit info (writing tags), phone listening from Navidrome, and updates (the same feed and
  key as the web version). Without a Navidrome database, once a check has told Stats so (`phone.found` false, no
  error), the next checks stop there: no staging copy of the library, no state.json write every five minutes.
- Installed copies check for a release one minute after startup and every six hours thereafter when the daily switch
  is on and the last successful check was at least 24 hours ago. Manual and automatic checks share the worker.
  Both save `update.at` in epoch milliseconds. A quiet check announces each new version once using `update.told`.
  Smoke runs skip automatic checks.
- Updates, LRCLIB and Discord cover lookups share one HTTP client. It verifies TLS with Windows and reads the
  user's manual Internet Settings proxy on first use, including protocol-specific proxies, wildcards and `<local>`.
  With the manual proxy off, it retains environment proxy support. Loopback stays direct. The 1.x Windows HTTP
  client also supports automatic proxy discovery and configuration scripts (WPAD/PAC). On a PAC-only network,
  the native client connects directly unless an environment proxy is configured.
- `string-platform`: Windows: one instance, media keys and taskbar buttons, Discord, files and the Recycle Bin,
  backups, the error log. The Discord thread looks at the pipe ten times a second but builds the activity again only
  when what plays changed, a cover came in, a song's time is up, or a second has passed (a failed cover lookup is
  tried again after 30 s).
- **Your own cover server** (Settings → Discord): Discord only shows pictures on the web, so a person can run
  `tools\cover-server` (a Cloudflare Worker with a KV namespace; `node tests\test-cover-server.js` checks it) and give
  String its address and upload key. They live in `<data>\cover-server.json` (`string-extras/src/cover_server.rs`),
  never in state.json, which goes into the backups; the address must be https (plain http only to loopback, for
  tests). The JPEG String already makes of the playing song's picture for Windows' media controls is named by its
  SHA-256 and PUT once (`integration/own_covers.rs`, one upload at a time on its own thread; names already sent are
  in `<data>\own-covers.json` per address); its address goes to Discord as `NowPlaying.cover`, which wins over the
  Apple/Deezer lookup. With a server set, a song with a picture never asks Apple; one without falls back to the
  Apple switch. A refusal (wrong key) or a server out of reach pauses uploads for 30 s. Self-tests never upload: the
  transport doesn't run with `--smoke-test`.
- **Phone link** (`integration/phone_link/`, Settings → Phone): lets String on a phone read the library from this
  PC. Off unless `set.phoneLink` is true. It listens on port 47533 on this PC's Tailscale address only (the local end
  of the route to Tailscale's 100.100.100.100; no Tailscale, no listening) and answers only Tailscale addresses
  (100.64.0.0/10, fd7a:115c:a1e0::/48) and loopback: anyone else gets a bare 403. A phone pairs with the code Settings
  shows, also as a QR code: eight letters and digits, good for 10 minutes, used once, void after five wrong tries.
  Pairing gives the phone a token of 32 random bytes; `<data>\phone-link.json` keeps only its SHA-256, with the
  phone's name and when it was paired and last seen, and Remove forgets it. `GET /v1/snapshot` (wire format 1, in
  `snapshot.rs`) is the library as the phone shows it: songs, albums, artists, likes, playlists, the tint, the cover
  setting, lyrics timing shifts and each song's Navidrome id (read-only, matched by path, read again after a minute).
  Its version is a hash of the body: the same version answers 304, gzip when asked. `complete` is false while a scan
  runs or after one that hit problems. Each request gets a thread of its own. The self-test's `42e-settings-phone`
  and `42f-phone-link-snapshot` listen on 127.0.0.1 only, pair a made-up phone over loopback and fetch the snapshot
  twice: 200, then 304.
  - **Changes from the phone** (`changes.rs`): `POST /v1/changes` takes `{"device", "changes": [...]}` (at most 1 MiB;
    likes, unlikes, new playlists, songs added to or taken out of a playlist, and plays heard), numbered by the phone
    install that made them. Off unless `set.phoneChanges` (Settings → Phone, "Take likes, playlists and listening from
    the phone"): until then the answer is `{"applied": 0, "waiting": true, "skipped": []}` and the phone keeps its
    changes. When on, the request thread hands the batch to String's main loop (`serve::drain`, from
    `PhoneLink::tick`) and waits up to 5 s for `{"applied", "waiting": false, "skipped": [{"seq", "why"}]}` (503 after
    that; the batch is still applied). The answer goes out only once the phone's copy of the library has been made
    again with the changes, since the phone asks for it next. String saves right after. Each change applies once:
    state.json's `phoneApplied` (`{device: last number}`) guards likes, playlists and plays, listening.json's
    `phoneHeard` guards listening time, each saved with what it guards, so a batch sent again or a crash between the
    two saves counts nothing twice. The newest change wins wherever it was made: an unlike is kept in `unliked`
    (`{song: ms}`), a song taken out of a playlist in the playlist's `removed`, a click on this PC always counts as
    newest. A change naming a playlist String no longer has is skipped, written to errors.log and told to the phone. A
    play counts when the phone passed min(30 s, half the song); its seconds go to Stats as phone listening, split
    where the hour turns, under String's names when it knows the song.
  - **Trying it on a copy**: close the String you use (the two share the single-instance names), copy its data
    folder, and open String on the copy with `--data <copy>`. The copy has the same pairings, so the phone syncs
    with it. Turn the switch on in the copy only and make changes on the phone: the copy takes them and the phone
    lets them go, so they stay in the copy. When the String you use opens again, the phone shows its library again;
    with its switch still off, the phone keeps later changes until it's turned on.
- **String for iPhone** (`ios/`): SwiftUI, made into a project by XcodeGen (`ios/project.yml`) on GitHub's Mac; no
  Mac is needed anywhere. `ios.yml` (every push touching `ios/`) builds String's decoder for the phone, runs the unit
  tests in a simulator, checks the privacy manifest (`ci/check-privacy.py`: every API Apple wants a reason for, found
  in the app's imported symbols, must be declared in `String/Resources/PrivacyInfo.xcprivacy`), and takes
  screenshots against a fake hub and a fake Navidrome, each one checked to be dark. `testflight.yml` puts it on
  TestFlight: a push that changes it or its scripts makes a dry run (an unsigned archive for real iPhones, no
  secrets); started by hand (`gh workflow run testflight.yml --ref <branch>`, or Run workflow once it's on `main`)
  or monthly from `main`, it archives unsigned and `xcodebuild -exportArchive` has Apple sign it with the team's
  cloud-managed certificate through an App Store Connect team API key (Admin), then uploads it for internal testers.
  Secrets: `ASC_KEY` (the .p8 file's text), `ASC_KEY_ID`, `ASC_ISSUER_ID`, `APPLE_TEAM_ID`, `STRING_BUNDLE_ID`,
  `SIGNER_NAME`. The signing certificate carries the membership holder's legal name and the repository's logs are
  public, so every Apple tool runs under `ci/quiet.py` (its output kept on the build machine; only a done line or
  error lines with certificate names, the team, e-mail addresses and the secrets blanked), and the workflow keeps no
  artifacts. The build number is the workflow's run number: renaming the workflow starts it again at 1, so raise
  `MARKETING_VERSION` in `ios/Config/Base.xcconfig` then. The app reads the build's date (`StringBuildDate`) to show
  in Settings when it stops opening (90 days on) and warns on Home from 14 days before.
  - **Tailscale addresses:** since iOS 17, App Transport Security stops plain HTTP to a numeric address, and
    `NSAllowsLocalNetworking` lets 127.0.0.1 through but not Tailscale's 100.64.0.0/10, so a real iPhone couldn't pair
    while the tests passed. `project.yml` lists Tailscale's IPv4 and IPv6 ranges as exceptions (CIDR keys), and the
    screenshot run's stand-ins for String and Navidrome listen on 100.101.102.103, added to the Mac's loopback.
  - **Pairing a phone without building on a PC:** `pc-build.yml` (by hand: `gh workflow run pc-build.yml --ref
    <branch>`) builds `String.exe` with the phone link on GitHub's Windows machines and offers it as a 7-day download.
    Windows Firewall must let it take connections on private networks (Tailscale's), as it does for Navidrome.
  - **Lyrics:** paired phones post a song ID and `localOnly` to `/v1/lyrics` for parsed lines and their timing shift.
    The phone keeps lyrics offline and rechecks misses after 30 days. Foreground Wi-Fi fills only ask for local results.
- **Genres** (Home's Genres row, Settings → Genres, Edit info's Genre box): a song's genres are, in order, Edit info's
  (`edits[id].genre`, saved in String), its own genre tag when that is a real genre (`string-extras/src/genres/clean.rs`
  leaves out catch-all words like "Music" or "People & Blogs", piles of more than four keywords, and merges spellings),
  then what Last.fm's listeners tagged the song, then its lead artist; at most three. State backups clear `set.lfmKey`.
  If an old, damaged state could contain the key, its recovery copy stays in the local profile as `state-private-recovery-<hash>.json`.
  With `lfmKey` and `lfmGenres`
  set, `integration/genre_lookup.rs` asks Last.fm (`track.getTopTags`, a title's brackets dropped on a second try,
  then `artist.getTopTags` once per artist) on a thread of its own, at least 1.1 s after the previous answer, only
  artist and title sent; answers go into `<data>\genres.json` (nothing found: asked again after 30 days; a failed ask
  is never stored, and a pass with failures runs again 10 minutes on), saved every 30 s, when a pass ends and on
  close. A genre with at least five shown songs gets a button on Home (the 30 biggest, then "More genres"); a click
  plays it shuffled with context `{kind: "genre"}`, which ends like a search (`queue/continuation.rs`). In a
  self-test, Last.fm is `STRING_SMOKE_LASTFM_PORT` on this PC.
- **Your week** (`screens/recap.rs`, numbers in `string-core/src/stats/recap.rs`): the last full Monday–Sunday week
  (`last_full_week`) from the listening Stats reads (with the Spotify layer where it covers the week); under ten
  minutes of listening, no recap. A full-window overlay of steps: the hours (the week pressed into one record by
  `ui/record.rs::paint_week`, each day a band of grooves as wide as its listening, smooth lands between the days,
  the needle on the busiest; the vinyl is a picture made once per disc size at about a texel per screen pixel, so
  its fine grooves neither shimmer nor beat into rings, under a soft shadow and a sheen that stays put), the
  artist of the week, the top five as records sized by their minutes (a click plays the week's top songs from it),
  when you listened (day meter and a 24-hour strip), the new find (the week's most-listened song with no earlier
  listening, when there is one) and a summary card. Steps move on after 6 s; click or → next, ← back, Esc closes; the
  Steps slide and cross-fade into each other (0.45 s, the way the person is going); within a step things arrive one
  after another, records spin up like a turntable starting to 90° a second, the tonearm swings over to the busiest
  day, and records roll in. Nothing draws while String is minimised, and that time doesn't count. Each step plays its
  song from a third of the way in (`song_for`, `preview_from`): `Session::preview` plays it on its own, leaving the
  queue alone and counting none of it as listening or a play, and closing the recap (`end_preview`) puts back the
  song that was in the queue, at its place, playing or paused as it was. A song clicked in the recap plays on
  (`forget_preview`). Save picture crops the card from egui's screenshot into
  `Pictures\String\String week <monday>.png` (a self-test: `<data>\pictures`). Home shows "Your week is ready" until
  it is opened or put off with Not now (`set.recapSeen` = that Monday); Stats has a Your week button.
- `string-app`: the window and every screen (egui and wgpu), and `String.exe`. `native\string-app\SCREENS.md` says how
  the screens are put together. Its icon: `assets\String.ico` (and `.png` for the window and the icon's credit card,
  `ui\credit.rs`), made by `native\icon\logo-to-icon.py`. `build.rs` embeds the icon and the crate's Windows file and
  product versions. Settings > Apps reads the product version.
  - **Albums** (`join_albums` in `model.rs`): each song's own album key is 1.x's (the album with its album artist,
    else its folder, else its artist after an edit). Songs of one album name then join when they share an album
    artist or a lead artist (the part before `, `, ` & `, ` feat. `, ` ft. `, ` x `; a song with an album artist
    joins songs without one by that artist or by its own), so one album's copies in several folders, tagged or not,
    are one album. In a folder holding several albums, a song named like its album ("Lantern" on "Lantern", "Ember -
    Slowed" on "Ember") is a single and joins only songs by its own lead artist; a folder of one album
    keeps every song in it. A joined album keeps the key of an album artist first, then a folder's, and
    `Catalog::album_aliases` maps its songs' other keys to it, so saved shortcuts and queues still open it. The
    artist links in `spotify.json` (`{ "artist", "as": { "artist" } }`, read by `artist_links`) count here too: a
    name written in another script joins the library artist's albums (`ArtistLinks`, `Models::build_linked`). The
    history comes in a moment after String opens, so the session builds its models again then
    (`Session::rebuild_models`: the pages refresh, the card grids don't replay their rise). Song and artist names
    stay as written.
  - **Albums: Shelves** (`screens\shelves.rs`): Albums opens on rows unless `albumView` is `"all"` (the SHELVES /
    EVERYTHING switch by the title; Everything is the grid with its sort bar). Rows, an empty one left out: Gathering
    dust (albums heard 30 minutes or more in all and not for 120 days, from `listening.json` and the matched Spotify
    history; Dig again shuffles it), Most played albums (2+ songs), Soundtracks (by name: soundtrack, OST, original
    sound, music collection, サウンドトラック, サントラ), Just added, Singles (one-song albums, smaller cards). Each row
    shows the cards that fit, paged with ‹ ›; See all opens `Route::Shelf` (`shelf/<row>`), the row as a grid with the
    sort bar. Listening totals are made once per library rebuild, Spotify history change and day, never per tick.
  - **Lyrics timing** (`screens\lyrics\timing.rs`): synced lyrics timed for another release of a song (a longer or
    shorter lead-in) come early or late all the way through. The Lyrics header's `‹ TIMING ›` box (only for synced
    lyrics) moves them 0.1 s earlier or later, as do `,` and `.` while Lyrics is open; a click on the words puts
    them back. Each song's shift is kept in state.json `lyricsShift` (`{ "<song id>": seconds }`, later is
    positive, on the 0.1 s grid, at most 30 s either way, gone at zero); the lyrics and their cache stay as they
    came. A line lights at `time + 0.15 - shift` (`lines::lit`: the 0.15 s lead is so it's lit as the singer
    starts), and a click on a line seeks to its time plus the shift.
  - **Themes** (`theme\themes.rs`, Settings → Themes): String's own look and Forest (by awepollyon), saved as
    `set.theme` (`"string"`, the default for anything else, or `"forest"`). A theme is a `Palette` every screen
    draws with through `pal()` (surfaces, hairlines and the four text greys; String's holds the colours the screens
    used before themes, exactly), frame styles the shell draws differently (`Fill::Own` / `Stops` for the sidebar and
    the player bar, `Nav::Glow` / `Boxed` for the page buttons, the search box, `edge` for the 1 px edge of panels,
    cards, fields and popups through `edge_or`), its own tint (`Tint::Theme`, so the Tint row hides), `tone` for
    near-black surfaces drawn with colours of their own (menus, popups, the queue drawer, Stats panels), and a built-in
    look (`BuiltIn`: a look.css and the pictures it names, embedded from `assets\themes\`). The theme is picked once a
    frame where the tint is read (`set_current`, which also restyles egui's own widgets); `look::set_theme` reads its
    built-in look when it changes and drops the last one's pictures. The person's look.css stays on top part by part
    (`pick_brand`, `pick_main`); a plain `--hi` loses to a theme's tint, an important one wins. A card per theme
    (`ui\theme_card.rs`) draws the theme from its own colours and a 300×192 copy of its picture (`look::thumb`).
    The self-test's `60-themes` … `67-theme-again` show Forest across the app and come back to the profile's theme.
    `assets\themes\CREDITS.txt` goes into a release's `licenses\Artwork.txt`.
  - **Graphics** (`graphics.rs`): the window asks wgpu for DirectX 12 on a real graphics card first. On Windows it
    opens sooner than Vulkan, which wgpu picks on its own, and the Vulkan and OpenGL drivers aren't loaded at all, so
    String reserves far less memory. The device favours memory over allocation speed (`MemoryHints::MemoryUsage`); the
    card is still the fastest one (the integrated one with `WGPU_POWER_PREF=low`), and DirectX 12's software renderer
    (WARP) never counts as one. A failure to start graphics comes back from eframe before String's app is made, so the
    window opens again with Vulkan and OpenGL, then with DirectX 12's software renderer picked by name (a virtual
    machine without a card), and `errors.log` says why. DirectX 12 can also start and then fail (a broken driver): 120
    failed frames within 10 s (not counting resizing or a hidden window), or its device lost for any reason but String
    letting go of it, leave `<data>\graphics-fallback.txt`, and for 30 days from it String starts on Vulkan and OpenGL.
    `WGPU_BACKEND` decides alone when it's set. In a self-test, `STRING_SMOKE_GRAPHICS=no-dx12` makes the first try
    fail, to check the way back.
  - The allocator is mimalloc: scanning, loading and drawing make many small, short-lived allocations.
  - **Covers** (`ui\covers.rs`): two workers take the newest request first (a stack of at most 64; the oldest is
    dropped and asked for again if it's still in view), so a fast scroll fills what's on screen first. A picture's
    bytes are hashed before decoding: the same picture in another file (an album's songs carrying the same cover) is
    decoded and uploaded once, and its rows share one texture; the cache's limits count textures. At most four small
    covers' worth (a big one counts four) are uploaded per frame, so a burst never stalls one. A picture over 32 MiB
    (`tags::MAX_PICTURE`) isn't read, and none over 10,000 px a side or 400 MiB decoded is decoded: Windows' thumbnail,
    the folder's picture or the pattern takes over. A folder picture that is a link isn't used.
  - Now Playing's record (`viz.rs`) works out its fixed geometry once: the circle's directions, the wobble's sines,
    the meshes' triangle lists, and the sleeve's shadow until the record moves or changes size. The ticks and sparks
    stay egui's own lines and circles: their soft edges keep the slowly turning ticks from shimmering.

The `dist` profile is what people run: `tools\release-native.ps1` builds with it, and so should the String used day
to day (`target\dist\String.exe`). It optimises the whole program at once (fat LTO, one codegen unit): a smaller
String.exe that starts sooner and uses less processor, for a build several times slower (about four minutes after
a small edit), so `--release` for coding and tests stays as it was. Panics still unwind, so a worker thread that
fails doesn't close String.

```
cd native
cargo build --release -p string-app
cargo build --profile dist -p string-app
cargo test --workspace --release
target\release\String.exe --smoke-test --data <a folder> --out <a folder>
```

The self-test runs muted and off-screen with instance names of its own, and writes `results.json` and a screenshot
per step; `--data` takes a copy of a real profile too. Without `--smoke-test`, `--data <folder>` opens String on that
folder (its backups stay inside it), and it shares the single-instance names, so close any other String first.
Its `stats-spotify` step imports the export `STRING_SMOKE_SPOTIFY_EXPORT` names (else a small made-up one, unless the
profile already has a Spotify history) the way a drop on Stats does, and writes its numbers to `stats-spotify.json`;
an import that fails, or a made-up history that doesn't come in whole, fails the self-test. Its `stats-top-expanded`
step expands Top artists and Top songs and checks they draw past ten rows.

Stats can include a Spotify history (Spotify's "Extended streaming history" export) from `<data>\spotify.json`, a
document of its own in `listening.json`'s shape: written only by an import, read on a worker at startup, never touched
by 1.x. Stats' "Spotify history" panel takes the export dropped on the page or chosen there (a drop is sorted on a
worker: a history to the import, music to the library); a newer export adds only later plays, and Remove sets the
file aside in the backup folder. Plays are matched when Stats reads them, not stored, and again when song names or
albums change (`string-extras\src\spotify\matching.rs`). A false join silently moves hours to the wrong song or
artist, and nothing in an export tells a name written in another script from a label's or a compilation's credit
on the same soundtrack, so names that differ join only by links the person sets by hand:
- The same normalized title by the same whole credit is that library song, else by the same main artist (the part
  before a spaced `, `, ` & `, ` feat. `, ` x `, so "Glass/House" stays whole). A play credited to two or more names
  takes its own credit or its lead artist alone, never another credit ("North & West" never lands on "North &
  South", "North+" never on "North"); when the songs left are by more than one credit, the album must choose or
  nothing matches. A song naming another guest ("(feat. Ena)" for a "(feat. Yui)" play) never matches. Among copies
  the same whole credit wins, then the same album, then the same title as written, then library order. Titles keep
  sharps and flats ("C#" is not "C"). Plays without an artist name never join an artist.
- `spotify.json` may hold links set by hand, kept by imports like any top-level key. Both ends name whole titles and
  credits as written (case, accents and spacing aside, so "River & Stone" is not "River Stone" and a link for
  "Home (feat. Ena)" leaves "Home (feat. Yui)" alone), and the library must have the named credit exactly; a link
  with other keys is passed over:
  - `"sameAs": [{ "title", "artist", "as": { "title", "artist" } }]` counts a song as a library song (a re-upload,
    or a cover the person counts as the original), checked first;
  - `{ "artist", "as": { "artist" } }` in the same list counts every play credited so as the library artist's (a name
    written in another script): its titles match theirs, and its other plays show under their spelling.
- Other plays keep Spotify's names, with an artist of the same normalized name shown under the library's spelling.

An import records plays in the order they were played, so a song Spotify renamed keeps its newest names and album.

Top artists and Top songs show ten rows; Expand (`statsMoreArtists`, `statsMoreSongs`) shows up to fifty.

`pwsh -File tools\release-native.ps1 -Version 2.0.0-preview.1 [-Notes "..."] [-Publish]` makes
`release\String-<version>.zip`: `String.exe`, `Read me first.txt` (from `tools\share\Preview read me.txt`) and
`licenses\` (every library it's built from with its licence texts, Rust's, and String's). It builds in
`release\native-build` with the source paths renamed (the libraries' to `/cargo`, String's to `/string`), runs the same
privacy check as `tools\release.ps1`, and `-Publish` makes a GitHub pre-release on the pushed commit it was built from.
Installed copies never update to a pre-release; the script checks that the newest full release is still the same
afterwards. For an installable build, use `-Full` as described in Releases. Both formats link the Visual C++ runtime
statically and check the executable's PE imports before packaging.

Your own look in 2.0 (`string-app\src\theme\look.rs`) uses the same `<data>\look\look.css`, Open folder and
`set.look` as 1.x. egui can't run CSS, so it reads what it can draw, with 1.x's meaning: `--hi` (a custom `Tint`;
without `!important` it wins over Mono only, as Arc and Ember's own rules are more specific), `.brand`'s picture,
height and padding and its hidden parts (`.brand > *`, `svg`, `b`), and `#main`'s picture (size, position, repeat,
`content-box`), on top of the theme in use (a theme's own logo and picture show where the look.css sets none). The
surfaces, text colours and fonts are left out: the colours come from the theme's palette, and egui panics on a font
it can't parse. Files are read whole, only inside the folder and never through a
link. A worker looks at the files the look uses (four times a second, once a second without a look.css) and reads
them again once a change has held still for one look, so nothing is held open.

## Things learned the hard way

- WebView2 rewinds seekable response streams (see `SliceStream`).
- Web Audio is routed only once its context runs; a suspended context would play silence.
- The HUD kit gives every `svg` a stroke: charts set `.bars, .bars * { stroke: none }`.
- View transitions name `#scroll` (not `#view`), so a page sliding in stays clipped above the player bar.
- The saved queue is the whole queue with each path stored once (`snapshot()` in string.js: sorted, each path kept as
  what differs from the one before it; the queue and its original order as numbers into that list), or a 12,000-song
  shuffle would save megabytes. `N.save()` hands `belt.save` the function, so the snapshot is made once per burst.
- `-replace '\\?$', '\'` in PowerShell (and .NET Replace with `x?$`) adds the character twice when it's already there:
  the empty match at the very end counts too. Use `TrimEnd('\') + '\'`.
- Translation reply parsing streams: a pattern with two `\s*` around an optional part, or a lazy `(.*?)\s*$`, takes
  time in the square of a line's length (235 ms for one 40,000-character line, every streamed word). translate.js
  uses bounded quantifiers and plain trimming.
- Repeat-one must rewrite presence.json each time the song starts over, or Discord's time bar runs out and clears.
- Class names are global: `.now` and `.tr` (song rows) were each reused by mistake once, and the new element took the
  row's absolute layout. Prefix new classes (`ll-tr`, `ly-…`, `np-…`).
- In `String.prototype.replace`, `$$` in the replacement is one `$`: scripted edits of this code (full of `$$(…)`)
  must use split/join, or an editor.
- Chromium reuses a picture it already has for the same address, even with `no-store`: reloading a stylesheet doesn't
  refetch `url(logo.png)`. A new folder in the address per reload (`/_look/v<n>/`) does.
- A response stream WebView2 still holds keeps the file open: an atomic save (File.Replace) of that file then fails.
  Files a person edits are served from memory.
- Nothing next to the seek bar may change its width (the loop chip floats above it): a right-click would otherwise land
  on a different time than the one under the pointer.
- Scripts an add-on adds after the page loads run only once the page's own scripts have (String waits for
  DOMContentLoaded before adding them), so they always find `N.addons` and `N.ui`.
- A visualizer drawn with requestAnimationFrame runs at the screen's refresh rate: on a 240 Hz screen that is 240
  frames a second, most of String's processor use while it's visible and playing. Making each frame cheaper is the
  lever, never a frame-rate cap. What a frame mostly costs is raster and compositing work in the GPU process, not
  script: the sidebar's animated wire, the player bar's progress line and the spinning disc each get their own layer
  (`will-change: transform`, only while playing and visible), so their redraws don't repaint what's behind them. On
  Albums that halved the processor use; in Now Playing and Lyrics the screen reaches more of the display's frames
  for about 20 MiB more GPU memory. Caching the whole spinning record as one layer looked softer and was dropped.
- A WebView2 inside a minimised WPF window keeps drawing unless the control is hidden, and a hidden, muted page has
  its timers throttled (see "Hidden or minimised" above).
