# String for iPhone, milestone 4: the write side (design)

Date: 2026-12-04. Status: approved by the person, 2026-12-04. Builds on the design
`2026-12-03-string-iphone-design.md` (The hub: write side; The phone app: away from the PC; While it's being built).

## Why

Milestone 3 made the phone a player with its own copy of the library. It still only reads: a like, a new playlist or
an hour of listening on the phone never reaches String on the PC. Milestone 4 sends them back, so the phone and the
PC share the same likes, playlists and Stats.

## Goals

1. On the phone: like and unlike, make a playlist, add a song to the end of a playlist, and take a song out of one.
   Each shows at once and is kept in a saved list on the phone until String on the PC has it.
2. Listening on the phone counts in String's Stats as phone listening (the existing `p` part), to the second, and
   counts plays by String's own rule (past 30 seconds, or half of a shorter song).
3. String applies each change once and never counts listening twice, however often the phone sends it.
4. A change from a phone that was away for days never undoes a newer change made on the PC.

## Non-goals

- Deleting or renaming playlists, or reordering them, from the phone (as the design says).
- Stats and lyrics on the phone (milestone 5).
- Turning the PC's side on for the real profile before the second agent has reviewed it.

## Anti-goals

- Harm to the person's data: an old phone change undoing a newer PC one, the wrong playlist entry removed, listening
  counted twice.
- A change made on the phone silently lost while the PC is off or String is closed.

## What was found in the code

- String 2.x keeps keys it doesn't know at every level of state.json and listening.json (`merge_fields`,
  `Listening::set_top_field`), so new bookkeeping round-trips through String 2.6.0 too.
- A playlist never holds the same song twice (`Session::add_to_playlist` skips songs already in it). So a song id
  names one playlist entry exactly, and an entry's `at` says when it was added. No new identity per entry is needed,
  contrary to the first design's guess.
- String records when a song was liked (`liked[id]` = ms) but not when it was unliked, and not when an entry left a
  playlist. Both are needed to compare times.
- `Listening::add_phone` already records phone seconds (the `p` field), as the Navidrome import uses it. Plays live in
  state.json (`plays[id] = [count, ms]`).
- String's logic runs every frame even while it is minimised (only drawing stops), so a change that arrives while
  String is minimised is still applied.

## Approaches considered

- **A numbered list of changes from each phone, applied in order (picked).** The phone numbers its changes; String
  remembers, per phone install, the last number it applied, kept in the same file as what that change wrote
  (state.json for likes, playlists and plays; listening.json for listening seconds). A resend after a lost answer
  is skipped; a crash between the two files' saves can't count anything twice.
- Remembering every applied change's id: the same safety, but the record grows without end (a listening change per
  song played).
- Sending whole lists (all likes, each playlist) and merging: simple to send, but merging two whole lists can't tell
  an old phone list from a deliberate removal. Rejected.

## Design

### The changes

Each has the phone's sequence number `seq` and the phone's time `at` (ms since 1970):

- `like {song}`, `unlike {song}`
- `newPlaylist {playlist, name}`: the phone makes the playlist's id (16 hex digits, as String does), so later changes
  can name it before String has seen it.
- `add {playlist, song}`, `remove {playlist, song}`
- `heard {song, title, artist, seconds, counted}`: one per play of a song; `at` is when the play started. Title and
  artist are the phone's names, used only when String no longer knows the song.

### Newest wins

- String now records `unliked[song] = ms` when a song is unliked (on the PC or from the phone) and clears it on a like;
  a playlist records `removed[song] = ms` when a song leaves it and clears it when the song comes back.
- `like` is skipped when `unliked[song]` is newer; `unlike` is skipped when `liked[song]` is newer.
- `add` is skipped when the song is already in, or `removed[song]` is newer. `remove` is skipped when the entry's `at`
  is newer (added again after the phone decided).
- A change naming a playlist that doesn't exist is skipped, written to `errors.log`, and reported to the phone.

### The hub

- `POST /v1/changes` with the token, body `{"device": "<install id>", "changes": [...]}`, at most 1 MiB. The listening
  thread hands the batch to String's main loop and waits up to 5 seconds for the answer.
- The answer: `{"applied": <last seq dealt with>, "waiting": false, "skipped": [{"seq", "why"}]}`. While the switch is
  off: `{"applied": <unchanged>, "waiting": true, "skipped": []}`, and nothing is applied.
- **The switch:** Settings → Phone, "Take likes, playlists and listening from the phone" (`set.phoneChanges`), off by
  default. It stays off on the person's real profile until the second agent has reviewed the write side; it is tried on
  a copy of the profile (`--data <copy>`).
- Applied changes go through the same code String's screens use (likes, playlists, plays), so saving, backups and
  screen refreshes work as usual. Listening seconds are split at hour boundaries from the play's start.

### The phone

- `changes.json` in Application Support holds the install id, the next number and the changes not yet applied. A play
  in progress is kept there too, updated every 10 seconds and sent only once it has ended (a play cut short by iOS
  closing the app ends at its last update, at the next start).
- What the phone shows is String's last library with the waiting changes applied on top.
- Each sync sends the waiting changes first, then fetches the library. The phone drops the changes up to `applied`.
- Quiet lines on Home: "N changes will reach String when it's open on your PC." (away), "String on your PC isn't taking
  changes from this phone yet." (waiting), "String skipped N changes: …" (skipped).
- Controls: every heart toggles the like; Now Playing's Add to playlist opens a list of playlists with New playlist;
  Home's New playlist tile asks for a name; a song in a playlist is taken out by swiping it left (or a long press).

### Builds and tests

- The PC's tests run on a GitHub Windows machine (`.github/workflows/native.yml`), so the person's PC stays free; they
  run locally only when the person says the PC is free.
- The phone builds and its screenshots run on GitHub's Macs as before; the fake hub accepts changes and CI checks it got
  them.
- The person sees the new controls as screenshots; the logic goes on meanwhile.
- Before the switch goes on for the real profile: a review by the second agent, then a try on a copy of the profile
  with the real phone.

## Left to the builder

The Rust module layout, the Swift types' names, the exact words of lines (plain, short), how the add-to-playlist list
looks (inside String's look), and the test design within the plan.
