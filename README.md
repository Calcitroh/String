# String

A dark, monochrome local music player for Windows 10 and 11, written in Rust. Plays your music files right where they sit, without changing them. No ads, no subscriptions, no account required.

Started as a personal passion project for myself and a friend — open-sourced under MIT in case anyone else wants a sleek, lightweight player for their own library.

![Now Playing](docs/screenshots/mono-01-now-playing.png)

> Icon and Forest theme by awepollyon on Discord. Thanks bro <3

## What it does

- **Library & Shelves:** Home, Songs, Albums (with Shelves like *Gathering dust*, *Most played*, *Soundtracks*, and *Singles*), Artists, Liked, playlists, genres, and instant search/filtering. Drop folders onto the window to add them.
- **Playback:** Gapless or crossfade, queue + Recent tab, shuffle, repeat, media keys, taskbar controls, and optional autoplay when a list ends. Now Playing has a spinning record and a live spectrum ring.
- **Isolator** — Open a local song and choose **Split Song**. Adjust vocals, drums, bass, guitar, piano and the remaining instruments. Solo parts, compare two mixes or switch back to the original, save your settings, and export a stereo WAV. Separation runs locally on the CPU. The original plays until the first split finishes.
- **Playlist suggestions** — Try a song from your library, or turn on Discover New to find related recordings. Save a suggestion for later, copy its artist and title, or use Links to search a store in your browser. Previews play local files only.
- **Synced lyrics & local translation:** Pulls from `.lrc` files, embedded tags, or optional online sources (LRCLIB, NetEase, and lyrics.ovh). Click any line to jump there, nudge timing by `0.1s` per song if a release is off, or hit `T` to translate lines locally through [Ollama](https://ollama.com).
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

*(Upgrading from String 1.x? It updates directly and keeps your library, likes, playlists, loops, and stats.)*

### Using Isolator

Keep the `isolator` folder with the player. The download includes the [six-part Demucs model](https://huggingface.co/StemSplitio/htdemucs-6s-onnx) and ONNX Runtime. Separation can take several minutes and some sounds can bleed between parts. Songs up to 12 minutes are supported. String keeps up to 2 GiB of reusable splits. Once full, new splits work for the current session. Saved mixer settings and WAV exports are separate.

If String reports a missing runtime during a split, check Microsoft's [Visual C++ v14 x64 Redistributable](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist). Ordinary playback works independently.

## What goes online

String works completely offline and never uploads your music files or full listening history. Optional features that make network requests:

- **Updates** *(on by default; disable in `Library → Updates`)*: checks GitHub once a day for signed releases.
- **Lyrics** *(opt-in)*: [LRCLIB](https://lrclib.net) receives the title, artist, album and length. If enabled separately, NetEase and lyrics.ovh receive title and artist for fallback searches.
- **Discord covers** *(opt-in)*: looks up song + artist on iTunes, or uploads the current cover to your own cover server if configured.
- **Genres** *(opt-in)* — MusicBrainz, Discogs (with your token), and Last.fm (with your key) can look up track and artist information.
- **Discover New** *(opt-in)* — sends titles and artists to MusicBrainz, recording IDs to ListenBrainz, and titles and artists to Last.fm if Last.fm genres are enabled. Selecting a search in Links opens the artist and title on the chosen site.
- **Sound analysis** *(optional)* — downloads the Essentia Discogs-EffNet model and Microsoft ONNX Runtime on request, each checked against a pinned size and SHA-256 before it's kept or loaded. Analysis runs on your PC.
- **Online profiles** *(opt-in)*: if you create an account, syncs only your profile, approved avatar, and rounded summary stats (never your library or individual plays).

Everything else stays on your PC in `%LOCALAPPDATA%\String`, with daily backups in `Documents\String Backup`.

## Add-ons & Building

Built natively in Rust (`native/` — `egui`, `wgpu`, `Symphonia`, `cpal`). Windows-only for now, though most OS glue is isolated in `string-platform` if anyone ever wants to port it.

For building from source or writing helper add-ons (`%LOCALAPPDATA%\String\addons\<name>\`), see [DEVELOPING.md](DEVELOPING.md) and [native/HELPERS.md](native/HELPERS.md). MIT-licensed ([LICENSE](LICENSE)).
