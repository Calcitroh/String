# String for iPhone: design

Date: 2026-12-03. Status: approved by the person, 2026-12-03.

## Why

String on Windows has a look the person loves: the base theme, "String". On the phone they listen through Navidrome
(on their PC) and Tailscale with a Subsonic app. That plays fine, but it looks like someone else's app and keeps its own
likes and playlists. The goal is **String in two places**: String's look on the phone, with the same likes, the same
playlists and the same Stats as on the PC.

## Who it's for

One person, on their own iPhone, installed through TestFlight. Not on the App Store. The code is public like the rest
of String (that is what makes GitHub's macOS build machines free), so others could build it, but no one else is
supported.

## Goals

1. An iPhone app named String that looks like String's base theme: the palette `STRING` in
   `native/string-app/src/theme/themes.rs`, and the tint the person picked on the PC (`set.tint`: Mono, Arc, Ember).
2. It plays the whole library **with the PC off**. When the person travels, the PC is switched off. So the phone keeps
   its own copy of every song, fetched from Navidrome over Tailscale while the PC is on, and plays from that copy.
   It plays the way a phone player should: in the background, on the lock screen and in Control Center, with
   headphone and AirPods buttons, pausing for calls and when headphones come out, and without gaps between songs.
3. It shows the library the way String does: String's names after Edit info (`edits`), its album grouping
   (`join_albums` in `native/string-app/src/model.rs`), its artists, and no hidden songs (`hidden`).
4. The same likes and playlists: a change on either side shows on the other.
5. Shared Stats: time heard on the phone counts in String's Stats, to the second, as phone listening; the phone shows
   String's Stats.
6. The lyrics String has for a song, with the person's timing shift (`lyricsShift`).
7. No regular chores: new builds reach the phone through TestFlight on their own.

## Non-goals for the first version

- The App Store, other people's phones, Android.
- Reading songs another app already keeps on the phone. iOS keeps each app's files private, so String makes its own
  copy.
- A remote for the PC's String, or one queue shared by both. Each device has its own queue and its own playback.
- Forest and the person's look.css on the phone, Your week, Shelves, Genres, Duplicates, Edit info, profiles and
  People, Discord, translation, crossfade, seek-bar loops. All later candidates.
- Deleting or renaming playlists from the phone. The phone can make a playlist, add songs and remove them.

## Anti-goals (a failure even if it works)

- A bright screen, or a white flash while it opens. The launch screen is black and the app is always dark.
- Harm to the person's String data: a phone change overwriting newer PC data, a phone showing an old list removing
  the wrong playlist item, listening counted twice.
- Anything personal in public: names, file paths, the Apple Team ID, the PC's Tailscale name, keys in the repository
  or in the public build logs (including the signing identity, which carries a legal name).
- The PC's hub reachable by anything but the person's own devices, or turned on for other people who install String.
- Reinstalling by hand every week, or every month.

## Constraints

- **No Mac.** Builds run on GitHub-hosted macOS runners, which are free for public repositories. Simulator builds and
  screenshots need no Apple account. Uploading to TestFlight needs the Apple Developer Program (the person's enrolment
  is pending), an App Store Connect API key and a distribution certificate, stored as GitHub Actions secrets that the
  person pastes in themselves.
- **TestFlight builds expire after 90 days.** GitHub turns off scheduled workflows in a public repository after 60
  days without activity.
- **Fonts.** String draws with Windows' Segoe UI Variable, Bahnschrift and Cascadia Mono (`theme.rs`). Segoe UI and
  Bahnschrift can't ship in an iPhone app. Cascadia Mono is open (SIL OFL) and can.
- **Plain http.** iOS refuses plain http by default (App Transport Security). Navidrome and the hub are plain http
  inside Tailscale, which encrypts the link itself.
- **The phone:** an iPhone 17, so the app can require iOS 26.
- **The library:** about 2,600 songs, 9.3 GB. About 55% are Ogg Opus (`.opus`), 45% AAC (`.m4a`), and a handful are
  FLAC or WAV. iOS's own players (AVPlayer, AVAudioFile) can't open Ogg Opus. Songs must not be re-encoded, which
  would lose quality, so the app decodes Opus itself (see Playback).
- **The PC is often off.** It is switched off when the person goes far away. Whether String is open when they're
  nearby varies.
- **Navidrome must have every song.** String's song ids are lowercased full paths (`track_id` in
  `string-core/src/library.rs`). Today every library folder and added file sits inside Navidrome's music folder. A
  song Navidrome hasn't scanned yet shows as unavailable on the phone.
- **String's public rules** (`CLAUDE.md`, `DEVELOPING.md`): nothing personal in code, comments, tests or docs.
- **The hub reaches other people.** It ships in a public String release (2.7.0) that installed copies update to, so
  it is off by default and gets a second review before release.

## Approaches considered

How the phone and the PC share likes, playlists and Stats:

1. **String on the PC is the hub (picked by the person).** The phone fetches song files from Navidrome, and asks the
   PC's String for everything else: the library as String sees it, likes, playlists, Stats and lyrics. It sends back
   changes and listening. There is one copy of the data and one program writing it, everything stays inside Tailscale,
   and phone listening can be counted to the second. The cost: String must be open on the PC to sync. Otherwise the
   phone uses the last copy it got and keeps its changes until String answers.
2. **Everything through Navidrome.** String would copy likes and playlists into Navidrome and read changes back. This
   works with String closed, but Navidrome knows nothing of String's Stats, Edit info or album grouping, and two-way
   playlist matching between two programs invites duplicates and removed songs coming back.
3. **Through String's online profile server.** This would sync with the PC off, but it would put the person's private
   likes, playlists and full listening online, on a free plan shared with every profile user. Rejected for privacy.

Where the phone's songs come from:

- **Its own copy, kept up to date while the PC is on (picked).** It plays anywhere, with the PC off. The cost is 9.3
  GB on the phone and a first download that takes a while.
- Streaming only: nothing would play with the PC off, which is when the person travels. Rejected.
- The songs String's own hub would serve: that needs String open, while Navidrome answers whenever the PC is on.
  Navidrome stays the source of song files.

How the phone app is made:

- **SwiftUI with AVFoundation (picked).** Native scrolling, touch and text, background audio, lock screen. The look is
  redrawn from String's palette, fonts and shapes.
- String's own egui screens on iOS: drawing would match pixel for pixel, but eframe has no iOS support. Touch,
  scrolling, text input, safe areas and the lock screen would all be hand-built, the screens are laid out for a wide
  window anyway, and debugging it without a Mac is the worst case.
- A web page in a wrapper: background audio in a web view is unreliable on iOS.

## Design

### The pieces

- **The hub**, in String 2.x on the PC (Rust). Off by default. Settings has a new Phone section that turns it on, shows
  a pairing code as a QR code with a typed fallback, and lists paired phones with Remove.
- **String for iPhone**, in `ios/` (SwiftUI).
- **The build pipeline**, `.github/workflows/ios.yml`.

### The hub

- **Reachable only by the person's devices.** It listens on a port of its own (not Navidrome's 4533) and answers only
  Tailscale addresses (100.64.0.0/10 and fd7a:115c:a1e0::/48) and loopback. Every request carries the token handed over
  at pairing. Tokens live in a file of their own in the data folder, like `cover-server.json`, never in state.json
  (which goes into the backups). Removing a phone voids its token.
- **Runs while String is open.** There is no background helper for a closed String: the phone works fully without the
  PC, so a closed String only delays syncing.
- **Read side: a snapshot with a version number.** It holds the songs (String id, Navidrome id, title, artist, album,
  duration and track number as String shows them), the albums as String groups them, the artists, likes (id and the
  time it was liked), playlists (id, name, items), the tint and `lyricsShift`, and leaves hidden songs out. Navidrome
  ids come from Navidrome's database, read-only and matched by path, as `string-extras/src/phone.rs` already reads it.
  The phone asks "anything newer than version N?" and fetches only when there is.
- **Stats**: the numbers String's Stats page shows, made by `string-core`'s stats code (with the Spotify history layer
  as String shows it), sent as a ready-to-draw document.
- **Lyrics** per song: what String would show (the .lrc file, the song's own lyrics, the cached LRCLIB answer). It asks
  LRCLIB online only when `set.lyricsOnline` is on, under String's existing rules. The phone keeps the lyrics of
  every song that has them, so lyrics work with the PC off.
- **Write side: operations**, each with a unique id made by the phone and the phone's time. The operations are: like,
  unlike, create a playlist (name), add a song to the end of a playlist, remove a playlist item, and a listening
  segment (song id, start time, seconds heard, whether it reached the end).
  - String applies each operation once (it remembers applied ids), through the same code its own screens use, so
    saving, backups and screen refreshes work as usual.
  - A remove names the item it removes, never a position, so a stale phone list can't remove the wrong one. Playlist
    items today hold only the song and the time it was added, with no identity of their own. The builder gives them
    one, and old items stay readable by 1.x and older 2.x copies.
  - A change from a phone that was away for days must not undo a newer change made on the PC. String keeps no record
    yet of when a song was unliked or an item removed, so the builder adds what it needs to compare times.
  - An operation naming a song or playlist that no longer exists is dropped and written to `errors.log`, and the phone
    is told so.
- **Listening.** Segments go into listening.json as phone time (the existing `p` field) and count for top songs,
  artists and plays like String's own listening. The phone app never reports plays to Navidrome, so String's Navidrome
  reader, which still counts other phone apps, doesn't count them twice.

### The phone app

- **Screens in the first version:** Home (recently played, Liked, playlists), Songs, Albums, Artists, Liked,
  Playlists, Search, Now Playing (the cover, String's turning record from `viz.rs` redrawn, seek, like, add to
  playlist), Lyrics (synced, a line lit at time + 0.15 − shift, as in String), Queue, Stats, and Settings (pairing,
  Navidrome login, build date and expiry). On a phone: a tab bar and a small player above it. The layouts are mocked up
  first and shown to the person as simulator screenshots before they are built out.
- **The look:** String's palette and the PC's tint. SF Pro (the iPhone's own font) in place of Segoe UI. An open
  DIN-style typeface in place of Bahnschrift for headings, proposed with screenshots for the person's yes. Cascadia
  Mono bundled. A black launch screen. The app icon from `native/icon/logo.png`, with its maker credited in Settings,
  as String does.
- **The phone's copy of the library:** the original files, unchanged, from Navidrome's `download` endpoint (Subsonic
  API, token login), with their covers (`getCoverArt`). The app keeps them in its own storage, excluded from iCloud
  backup.
  - The first fill runs while the app is open, on Wi-Fi, and shows its progress. After that, new songs come down at
    each sync.
  - A song String no longer has is removed from the phone, but only when a snapshot String marks as complete (a
    library that loaded whole) says so. If more than 20 would go at once, the app asks first.
  - Until a song is on the phone, it streams from Navidrome when the PC can be reached, and otherwise shows as not
    yet downloaded.
- **Playback** from the phone's copy, with AVAudioEngine fed decoded sound. Ogg Opus is decoded by the app itself,
  never converted. Either String's own decoder (`string-audio`'s Symphonia setup, built for iOS) or libopus; the
  builder picks. Gapless between songs, using exact sample counts. It uses the background audio mode, Now Playing
  info and remote commands (lock screen, Control Center, headphones), and handles interruptions and route changes.
- **The queue**, and what plays when a list ends: like String's (`string-core/src/queue/continuation.rs`) where that is
  cheap to match.
- **Away from the PC** (PC off, String closed, or no connection): everything keeps working from the phone's copy, the
  last snapshot, Stats and lyrics. Likes, playlist changes and listening go into a saved list of operations, sent when
  String answers again, however many days later. A quiet line says changes will sync when String is open. Stats show
  the last numbers from the PC, with the phone's listening since then added.
- **Secrets on the phone** (the Navidrome login and the hub token) go in the iOS Keychain.

### Builds and installs

- **Where the work goes:** iPhone and hub work lives on a work branch of its own, pushed to GitHub whenever a build is
  needed (the person's standing yes, 2026-12-03). `main` and releases change only when the person says so.
- **Every push touching `ios/`:** a macOS runner builds for the simulator, runs the unit tests, boots a simulator with
  sample data (a fake hub and a fake Navidrome started in the workflow), and saves screenshots of the main screens as
  workflow artifacts.
- **Once enrolment is through:** archive, sign and upload to TestFlight with the API key and certificate from the
  repository secrets. It runs by hand (from the work branch, to try a milestone on the phone) and once a month on a
  schedule (from `main` only, so nothing half-built arrives by itself). The build number is the run number. The
  Team ID, bundle id and key ids come from secrets or variables, never the repository. Signing output stays out of
  the public log. A signed build carries the membership holder's legal name, so it goes straight to TestFlight and
  is never kept as a workflow artifact (anyone can download a public repository's artifacts). Only unsigned simulator
  builds and screenshots are kept.
- **Expiry:** the app knows its build date and warns about 14 days before the 90 days are up. TestFlight's automatic
  updates are on, so a new build replaces the old one without the person doing anything.

### Milestones

1. **Pipeline and skeleton:** an empty, dark String app building on GitHub with simulator screenshots. No Apple
   account needed.
2. **Hub read side and pairing:** the phone browses the library in String's look.
3. **The phone's copy and playback:** downloading the library, playing it with the PC off (Opus included), in the
   background and on the lock screen.
4. **Write side:** likes, playlists, listening into Stats, and the saved operation list.
5. **Now Playing's record, Lyrics, Stats.**
6. **TestFlight pipeline**, as soon as enrolment arrives. It can move earlier.
7. **String 2.7.0 with the hub**, after a second review.

### While it's being built

- The hub runs in development builds of String on the person's PC only. Nothing reaches other people before 2.7.0.
- **Reading uses the real profile from the start**, since reading can't harm it. The development build runs on the
  real data folder with the hub's write side switched off.
- **Changes go to a copy.** Likes, playlist edits and listening from the phone are tried against a copy of the
  profile (`--data <copy>`) until the write side has been reviewed. Only then does it write the real one. Phone
  listening during that stretch isn't counted.

### What only the person can do

Finish Apple's enrolment. Create the app in App Store Connect and an API key, and paste the key and the certificate
into GitHub's secrets. Install TestFlight. Enter their Navidrome login in the phone app and scan the pairing code. Allow
String's port through Windows Firewall for Tailscale addresses only, as they did for Navidrome. Keep about 10 GB free
on the phone for String's copy of the library. Another app's copy can be cleared once String's is in.

### Left to the builder

The crate layout, the HTTP server, the port, the wire format and how the snapshot is versioned. The Opus decoder
(String's own Symphonia setup or libopus). The exact screen layouts and the heading typeface (both subject to the person's yes on screenshots).
How the bundle id and Team ID are injected at build time. The test design within the plan below.

### Testing

- **Hub:** Rust tests with a fake Navidrome database (as `string-extras/tests/phone.rs` does): each operation applied
  once, unknown ids, removes of items already gone, listening never counted twice, requests without a token or from
  outside Tailscale refused. Plus a self-test step for Settings → Phone.
- **Phone:** XCTest for the operation list (including a phone away for days), snapshot updates, the download list
  (nothing removed from an incomplete snapshot, asking before a big removal), gapless hand-over between Opus and AAC
  songs, and lyrics timing. A simulator screenshot run against the fake hub and fake Navidrome.
- **On the real phone:** the person tries each milestone and sends screenshots of anything off.
