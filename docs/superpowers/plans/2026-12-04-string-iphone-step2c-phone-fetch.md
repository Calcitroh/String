# String for iPhone, step 2c: the phone fetches the library from String Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The phone pairs with String on the PC (scanning its QR code with the iPhone's Camera, or typing the address
and code), keeps the pairing in the Keychain, fetches the library snapshot only when it changed, keeps the last copy
so it opens instantly and works with the PC off, and shows the person's own library in the step 2a screens. This
finishes milestone 2.

**Architecture:** A contract fixture written by the hub's Rust tests and decoded by the phone's tests keeps both ends
on one wire format. `HubClient` speaks the hub's three calls (`POST /v1/pair`, `GET /v1/snapshot` with `ETag` and
`If-None-Match`) over `URLSession`. `PairingStore` keeps host, port, token and phone id in the Keychain;
`SnapshotCache` keeps the last body and its ETag in Application Support, excluded from backup. A `LibraryStore`
(`@Observable`, main actor) loads the cache at start, syncs at launch, on returning to the foreground and every five
minutes while open, and says in plain words why it can't. The QR code is a `string-phone://pair?h=&p=&c=` link
(the hub's `PhoneLink::pairing`), so the Camera app opens String with it: no camera code in the app.

**Tech Stack:** Swift 6, SwiftUI, iOS 26, XCTest with a `URLProtocol` stub, Security (Keychain); Rust tests in
`string-app`; Python 3 standard library for the CI fake hub.

**Spec:** `docs/superpowers/specs/2026-12-03-string-iphone-design.md` (The hub: read side; The phone app: away from the
PC, secrets on the phone; Testing). Builds on plans 2a (screens, `Library`) and 2b (the hub).

## Global Constraints

- iOS 26, Swift 6, SwiftUI only; no third-party Swift packages. Always dark (2a's rules hold for every new screen).
- The hub listens on port 47533 on the PC's Tailscale address; the QR link is
  `string-phone://pair?h=<ip>&p=<port>&c=<8 letters>`; codes use `ABCDEFGHJKMNPQRSTUVWXYZ23456789`, shown `XXXX-XXXX`.
- Calls: `POST /v1/pair` `{"code","name"}` → `{"token","phone"}`; `GET /v1/snapshot` with `Authorization: Bearer
  <token>` → 200 with `ETag: "<16 hex>"`, 304 on `If-None-Match`, 401 unpaired, 403 refused (with `{"error"}`), 503
  not ready. Snapshot `api` is 1; a higher one means String is newer than the app.
- Secrets (token) only in the Keychain, `kSecAttrAccessibleAfterFirstUnlock`. The snapshot cache is excluded from
  iCloud backup.
- Plain words, no jargon, in every message the person sees. Names in samples and fixtures are made up.
- Push only the `iphone` branch.

## Review Focus

- PC off, String closed, Tailscale off: the phone keeps showing its copy and says which in plain words; the
  difference is the connection refused (String closed) versus timed out or no route (PC or Tailscale off). Task 4.
- The phone removed on the PC: the next sync gets 401; the phone forgets the pairing, keeps the library, and asks to
  pair again. Task 4.
- A big real library: 3,000 songs with long and Japanese names decode and build the `Library` in well under a second
  on the simulator (`test_bigSnapshotDecodesQuickly`, Task 1), and the real profile's snapshot size is measured on
  the PC (Task 7).
- A newer String (api 2): the phone says "String on your PC is newer than this app" instead of misreading it. Task 1.
- Typing the code as people do (lowercase, spaces, with or without the dash, an address with or without the port):
  accepted; a wrong code or an expired one: the hub's own words. Task 2.

---

### Task 1: The contract fixture and decoding it

**Files:**
- Modify: `native/string-app/src/integration/phone_link/snapshot.rs` (tests only)
- Create: `ios/StringTests/Fixtures/snapshot-v1.json` (written by the Rust test), `ios/String/Model/Snapshot.swift`
- Test: `ios/StringTests/SnapshotTests.swift`

**Interfaces:**
- Produces: `struct Snapshot: Decodable, Sendable { api: Int; complete: Bool; tint: String; art: String; songs:
  [SongDoc]; albums; artists; liked: [LikeDoc]; playlists; lyricsShift: [String: Double] }` with `SongDoc` adding
  `navidrome: String?`; `static func decode(_ data: Data) throws -> Snapshot` throwing `SnapshotError.newerString`
  when `api > 1`; `extension Library { init(snapshot: Snapshot) }` (likes' `at` is milliseconds since 1970).

- [ ] Rust test `phone_fixture_is_current`: a made-up session (three albums, eight songs, one hidden, likes, a
  playlist and an empty one, a lyrics shift, tint `arc`, one song with a Navidrome id) built with `build`; compares
  the parsed body with the fixture file; with `STRING_WRITE_PHONE_FIXTURE=1` it writes the file (pretty JSON) instead.
  Run it once to write the file, once to pass.
- [ ] Swift tests first: `test_decodesTheHubFixture` (counts, a song's fields, `navidrome` nil and set, tint arc →
  `.arc`), `test_libraryFromSnapshot` (album order and songs as sent, liked as sent with dates, playlists including
  the empty one, the hidden song absent), `test_newerStringIsRefused` (api 2 → `.newerString`),
  `test_bigSnapshotDecodesQuickly` (3,000 generated songs decode and build in under 1 s).
- [ ] Push, watch it fail (`Snapshot` not found). Implement. Push, watch it pass.

### Task 2: Pair links and the hub client

**Files:**
- Create: `ios/String/Hub/PairLink.swift`, `ios/String/Hub/HubClient.swift`
- Modify: `ios/project.yml` (`CFBundleURLTypes` scheme `string-phone`; `NSAppTransportSecurity`
  `NSAllowsLocalNetworking`; `NSLocalNetworkUsageDescription`)
- Test: `ios/StringTests/PairLinkTests.swift`, `ios/StringTests/HubClientTests.swift`, `ios/StringTests/StubProtocol.swift`

**Interfaces:**
- Produces: `struct PairLink: Equatable, Sendable { host: String; port: Int; code: String }`,
  `static func parse(_ url: URL) -> PairLink?`, `static func typed(address: String, code: String) -> PairLink?`
  (default port 47533; code upper-cased, spaces and dash dropped, eight letters from the alphabet).
  `struct HubClient: Sendable { init(host:port:session:) ; func pair(code:name:) async throws(HubError) -> Paired ;
  func snapshot(token:etag:) async throws(HubError) -> SnapshotFetch }`, `enum SnapshotFetch { case unchanged,
  new(Data, etag: String) }`, `enum HubError: Error, Equatable { case unpaired, refused(String), notReady,
  stringClosed, unreachable, unexpected(Int) }` (refused connection → `stringClosed`; time-out, no route, offline →
  `unreachable`).
- [ ] Tests first: link parsing (good link, missing parts, bad code, IPv6 host in brackets), typed input
  (`"abcd 2345"`, `"ABCD-2345"`, `"100.101.102.103:47533"`, a wrong letter `"ABCD-1234"` → nil), and the client
  against `StubProtocol` (request method, path, headers, JSON body; each status mapped; `URLError
  .cannotConnectToHost` → `.stringClosed`, `.timedOut` → `.unreachable`).
- [ ] Push, fail, implement, push, pass.

### Task 3: Keeping the pairing and the last copy

**Files:**
- Create: `ios/String/Hub/PairingStore.swift`, `ios/String/Hub/SnapshotCache.swift`
- Test: `ios/StringTests/PairingStoreTests.swift`, `ios/StringTests/SnapshotCacheTests.swift`

**Interfaces:**
- Produces: `struct Pairing: Codable, Equatable, Sendable { host, port, token, phone, pcName? }`; `protocol
  PairingStore: Sendable { load() -> Pairing?; save(Pairing) throws; clear() }` with `KeychainPairingStore(service:)`
  and `MemoryPairingStore` (tests); `struct SnapshotCache { init(folder: URL); save(body:etag:at:) throws;
  load() -> (body: Data, etag: String, at: Date)? }`, folder marked `isExcludedFromBackup`, writes atomic.
- [ ] Tests first: Keychain round trip and clear on the simulator (own service name, cleaned up), cache round trip,
  a damaged cache file loads as nil, the backup exclusion is set. Push, fail, implement, push, pass.

### Task 4: LibraryStore, the sync and its states

**Files:**
- Create: `ios/String/Hub/LibraryStore.swift`
- Test: `ios/StringTests/LibraryStoreTests.swift`

**Interfaces:**
- Produces: `@MainActor @Observable final class LibraryStore { library: Library?; status: SyncStatus; pairing:
  Pairing?; init(pairings:cache:session:now:); func sync() async; func pair(_ link: PairLink, name: String) async ->
  HubError?; func unpair() }`, `enum SyncStatus: Equatable { case notPaired, syncing, synced(Date), away(Date?,
  HubError), forgotten }`, and `var awayLine: String?` (the plain sentence for `away`/`forgotten`).
- [ ] Tests first (StubProtocol hub, memory store, temp cache): first start unpaired → `.notPaired`, library nil;
  pairing then syncing shows the fixture library and caches it; a 304 keeps the library and moves the synced time;
  a 401 clears the pairing, keeps the library, status `.forgotten`; a refused connection → `.away(_, .stringClosed)`
  with the cached library; a new store with only the cache shows the library before any network call; a newer
  String → away with that sentence.
- [ ] Push, fail, implement, push, pass.

### Task 5: Screens on the real library

**Files:**
- Create: `ios/String/Screens/PairScreen.swift`, `ios/String/UI/AwayLine.swift`
- Modify: `ios/String/Main/StringPhoneApp.swift` (store, `onOpenURL`, scene phase, five-minute loop, `-library
  sample` keeps the mockups), `ios/String/Main/ScreenRoute.swift` (`.pair`), `Shell.swift`, `HomeScreen.swift`,
  `LibraryScreen.swift`, `SearchScreen.swift`, `SettingsScreen.swift`, `ios/ci/screenshots.sh` (mockup shots pass
  `-library sample`)
- Test: `ios/StringTests/ScreenRouteTests.swift` (the route list gains `pair`)

- [ ] Empty start (no library yet): Home says "Pair with String on your PC to see your library here." with a Pair
  button; Library and Search say the same in one quiet line.
- [ ] Pair screen: what to do on the PC (Settings → Phone → Pair a phone), "Scan its code with the Camera, or type
  it here", Address and Code fields, Pair; errors in the hub's or plain words; success returns to Home.
- [ ] Away line on Home, faint and small: "String isn't open on your PC. This is your copy from 9:40." /
  "Can't reach your PC. Is Tailscale on? This is your copy from 9:40." / "String on your PC forgot this phone. Pair
  again in Settings."
- [ ] Settings → String on your PC: paired with the address, last synced, Sync now, Unpair; not paired: Pair.
- [ ] Push; the route test fails first (`pair` missing), then passes with the screens.

### Task 6: A fake hub on the build machine and shots of the whole flow

**Files:**
- Create: `ios/ci/fake-hub.py`, `ios/ci/test_fake_hub.py`
- Modify: `.github/workflows/ios.yml` (start the fake hub before the shots), `ios/ci/screenshots.sh`,
  `ios/ci/review-page.py` (a "Pairing" row)

- [ ] `fake-hub.py <fixture> <port>`: loopback only; `POST /v1/pair` with code `ABCD2345` → a token, anything else
  403 with the hub's words; `GET /v1/snapshot` with that token → the fixture with an ETag, 304 on a match, 401
  otherwise. `test_fake_hub.py` checks each on this PC first (RED → GREEN locally).
- [ ] Shots: `hub-empty-home.png` (fresh install), `hub-pair.png`, then `simctl openurl
  string-phone://pair?h=127.0.0.1&p=47533&c=ABCD2345`, `hub-paired-home.png`, `hub-paired-library.png`,
  `hub-settings.png`; stop the fake hub, relaunch, `hub-away-home.png`. All pass `check-dark.py`.

### Task 7: The real library's size, measured on the PC

**Files:**
- Modify: `native/string-app/src/screens/settings.rs` (`phone_check` writes `phone-snapshot.json` into the smoke
  output: songs, bytes, gzip bytes, milliseconds for the fetch)
- [ ] Run String's self-test (`--smoke-test --data <copy>`) on a copy of the person's profile in `test-runs\` with the
  person's approval (given 2026-12-04); read the numbers; delete the copy. Report the size and time in the morning.
  The workspace tests and the self-test stay green.
