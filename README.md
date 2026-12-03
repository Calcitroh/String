# String

A dark, monochrome local music player for Windows 10 and 11, written in Rust. Plays your music files right where they sit, without changing them. No ads, no subscriptions, no account required.

Started as a personal passion project for myself and a friend — open-sourced under MIT in case anyone else just wants a quiet, lightweight player for their own library.

![Now Playing](docs/screenshots/mono-01-now-playing.png)

> Icon and Forest theme by awepollyon on Discord. Thanks bro <3

## What it does

- **Library & Shelves:** Home, Songs, Albums (with Shelves like *Gathering dust*, *Most played*, *Soundtracks*, and *Singles*), Artists, Liked, playlists, genres, and instant search/filtering. Drop folders onto the window to add them.
- **Playback:** Gapless or crossfade, queue + Recent tab, shuffle, repeat, media keys, taskbar controls, and optional autoplay when a list ends. Now Playing has a spinning record and a live spectrum ring.
- **Synced lyrics & local translation:** Pulls from `.lrc` files, embedded tags, or [LRCLIB](https://lrclib.net) (opt-in, cached locally). Click any line to jump there, nudge timing by `0.1s` per song if a release is off, or hit `T` to translate lines locally through [Ollama](https://ollama.com).
- **Per-song loops:** Right-click the seek bar (or use `[` and `]`) to loop a section; String remembers each song's loop until you clear it with `\`.
- **Stats & Your Week:** Listening time by day/week/month/year, top artists and songs, optional Spotify Extended History import, phone plays via [Navidrome](https://www.navidrome.org), and a weekly vinyl-groove recap card you can save as an image.
- **Duplicates:** `Library → Find duplicates` spots tracks you have more than once and carries over your likes, plays, loops, and playlist spots to the copy you keep.
- **Themes & custom look:** Switch between String's monochrome look and Forest in Settings, or customize with your own `look.css` (updates never overwrite it).
- **Optional Discord & Profiles:** Discord Rich Presence (`Library → Discord`), plus optional online profiles to share rounded listening stats and browse People. Completely off unless you sign in.

![Home](docs/screenshots/mono-02-home.png)
![Your Week Recap](docs/screenshots/mono-05-weekly-recap.png)

**Shortcuts:** `Space` play/pause · `Ctrl+←/→` prev/next · `←/→` seek · `Ctrl+↑/↓` volume · `M` mute · `S` shuffle · `R` repeat · `L` like · `Q` queue · `F` Now Playing · `Y` lyrics · `T` translate · `,` / `.` lyrics timing · `[` `]` loop · `\` clear loop · `/` search

## Install

1. Download `String.zip` from the [latest release](https://github.com/Calcitroh/String/releases/latest).
2. Right-click → **Extract All...**
3. Run `Install String` in the extracted folder.

Windows will likely show a SmartScreen warning since it isn't signed with a paid certificate — click **More info**, then **Run anyway**. Installs per-user (no admin needed), checks daily for signed updates (can be turned off in `Library → Updates`), and uninstalls cleanly from **Settings → Apps**. `Phone setup.txt` in the zip covers listening on your phone via Navidrome + Tailscale.

*(Upgrading from String 1.x? It updates straight to 2.x and keeps your library, likes, playlists, loops, and stats.)*

## What goes online

String works completely offline and never uploads your music files or full listening history. Optional features that make network requests:

- **Updates** *(on by default; disable in `Library → Updates`)*: checks GitHub once a day for signed releases.
- **Lyrics** *(opt-in)*: sends title, artist, album, and length to [LRCLIB](https://lrclib.net).
- **Discord covers** *(opt-in)*: looks up song + artist on iTunes/Deezer, or uploads the current cover to your own cover server if configured.
- **Genres** *(opt-in, requires your own API key)*: sends title and artist to [Last.fm](https://www.last.fm).
- **Online profiles** *(opt-in)*: if you create an account, syncs only your profile, approved avatar, and rounded summary stats (never your library or individual plays).

Everything else stays on your PC in `%LOCALAPPDATA%\String`, with daily backups in `Documents\String Backup`.

## Add-ons & Building

Built natively in Rust (`native/` — `egui`, `wgpu`, `Symphonia`, `cpal`). Windows-only for now, though most OS glue is isolated in `string-platform` if anyone ever wants to port it.

For building from source or writing helper add-ons (`%LOCALAPPDATA%\String\addons\<name>\`), see [DEVELOPING.md](DEVELOPING.md) and [native/HELPERS.md](native/HELPERS.md). MIT-licensed ([LICENSE](LICENSE)).
