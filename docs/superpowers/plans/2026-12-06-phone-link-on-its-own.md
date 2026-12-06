# String for iPhone on its own: implementation plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or
> superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** String on the PC sends the phone everything (library, songs, covers, lyrics, Stats) over HTTPS with its own
pinned certificate, found on the home network by DNS-SD or a remembered address, with Tailscale kept as an option and
Navidrome gone from the phone.

**Architecture:** On the PC, the phone link stops using tiny_http: it accepts connections itself, tells TLS from plain
HTTP by the first byte, wraps TLS in rustls 0.23 with String's own certificate, reads requests with httparse and hands
them to the existing `serve::route`. Two new routes stream song files and make cover JPEGs. On the phone, every call
goes through one URLSession delegate that accepts only the remembered fingerprint; a finder picks the address each
sync; the song list is re-keyed from Navidrome ids to String's song ids without touching a file.

**Tech Stack:** Rust (string-app, string-platform; rustls 0.23 + ring, rcgen, httparse, windows 0.62 / windows-sys
0.61), Swift 6 / SwiftUI / iOS 26 (Network framework, CryptoKit, XCTest), Python 3 for the CI stand-in.

**Spec:** `docs/superpowers/specs/2026-12-06-phone-link-on-its-own-design.md` (approved 2026-12-06). Background:
`docs/superpowers/specs/2026-12-03-string-iphone-design.md`.

## Global Constraints

- Public repository: no personal names, user paths, real addresses, hostnames or song titles in code, tests, fixtures,
  docs or commit messages. Example addresses: `192.168.1.20`, `100.101.102.103`. Run the privacy scan (Task 16, step 2)
  on the changed files before every push.
- Branch `iphone` in the worktree `.worktrees/iphone`; push only `iphone`. Never `main`, never a release.
- Commits use the repo's own identity and end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Port 47533. Service type `_string-phone._tcp`, text record `id=<link id>` and `v=1`.
- Link id = the existing random `profile` in `phone-link.json` (`phones.rs`); it outlives a lost certificate.
- Fingerprint = SHA-256 of the certificate's DER, base64url without padding (43 characters), the same on both sides.
- Certificate: ECDSA P-256, self-signed, valid 20 years; file in the data folder, never in state.json; private key
  protected with DPAPI (per user).
- Allowed peers: loopback; Tailscale 100.64.0.0/10 and fd7a:115c:a1e0::/48; home 10.0.0.0/8, 172.16.0.0/12,
  192.168.0.0/16, 169.254.0.0/16, fc00::/7, fe80::/10 (IPv4-mapped forms count). Anything else: closed, no reply.
  Plain HTTP only from loopback and Tailscale; home addresses must use TLS.
- One thread per connection; a stalled phone never holds up another; String closing stops the link within about 1 s;
  request size limits as today (`BODY_MAX`, `LYRICS_MAX`, `CHANGES_MAX` in `serve.rs`).
- Covers: at most `px` (capped at 1024), at most two made at a time, limits of `ui/covers.rs` (32 MiB, 10,000 px).
- Words shown to the person, exactly:
  - Home, PC not reachable: "Open String on your PC to get new songs."
  - New key: "String on your PC has a new security key. Scan its code again."
  - Found but blocked: "Found String on your PC, but it didn't answer. Windows Firewall may be blocking it: see Settings → Phone in String."
  - Move-over without Tailscale: "Open String for iPhone once with Tailscale on, or scan the code in String's Phone settings again."
  - Old PC: "Update String on your PC to get new songs."
  - Pairing failed: "Can't reach your PC. Is String open there, and is this phone on the same Wi-Fi?"
  - Local Network access off: "String can't look on this Wi-Fi. Turn on Settings → Privacy & Security → Local Network → String."
  - PC Settings → Phone, under the code: "Your phone and this PC need to be on the same Wi-Fi. If Windows asks, allow String on private networks."
  - PC Settings → Phone, public network: "Windows treats this network as public, so your phone can't reach String on it. If this is your home network, make it private: Settings → Network & internet → (this network) → Network profile type → Private."
- Tests run in the cloud: pushing `native/**` to `iphone` runs "PC tests" (Windows), pushing `ios/**` runs "iPhone"
  (macOS). Rust red/green may be checked locally with a filtered `cargo test --release -p string-app <filter>` from
  `native\`; never `cargo fmt` crate-wide. Swift can only run in the cloud: where a new test can't compile without the
  new API, the red run is skipped and the green run must list the new test names. Never start an installed String
  without `--smoke-test`; tests never touch the person's data folder.
- The phone keeps every file it has through this change: no step deletes or re-downloads a song unasked.

## Review Focus

1. A real iPhone's App Transport Security on HTTPS to a numeric home address with the pinned certificate (the
   simulator may be laxer): the CI screenshot run goes over TLS (Task 15) and the person's try (Task 17) checks a real
   phone.
2. A download cut off mid-song resumes from the byte it reached, and a song changed on the PC meanwhile comes whole
   (Task 5 on the PC, Task 13 on the phone).
3. String closing while a phone downloads a large file: the window closes within about a second (Task 3).
4. The phone switching between home Wi-Fi and Tailscale between syncs: the last address fails, the announcement or the
   Tailscale address takes over (Task 11).
5. Two Strings on one network (a friend's PC and the person's): the phone accepts only its own link id and fingerprint,
   and never shows "new security key" for someone else's PC (Task 11).

---

## PC side (`native/`)

### Task 1: Who may connect, and the PC's home addresses

**Files:**
- Modify: `native/string-app/src/integration/phone_link/addr.rs`
- Create: `native/string-platform/src/netinfo.rs` (+ `pub mod netinfo;` in its `lib.rs`; windows features
  `Win32_NetworkManagement_IpHelper`, `Win32_NetworkManagement_Ndis`, `Win32_Networking_WinSock`,
  `Win32_Networking_NetworkListManager`, `Win32_System_Com` in `string-platform/Cargo.toml`)

**Interfaces:**
- Produces: `pub enum Peer { Local, Tailscale, Home, Outside }`; `pub fn classify(peer: IpAddr) -> Peer`;
  `pub fn plain_allowed(peer: IpAddr) -> bool` (Local or Tailscale); `allowed(peer)` stays, meaning `classify != Outside`.
- Produces (string-platform): `pub struct Adapter { pub guid: String, pub kind: AdapterKind, pub up: bool,
  pub has_gateway: bool, pub ipv4: Vec<Ipv4Addr> }`, `pub enum AdapterKind { Ethernet, WiFi, Other }`,
  `pub fn adapters() -> Vec<Adapter>` (GetAdaptersAddresses), `pub fn public_adapters() -> std::io::Result<HashSet<String>>`
  (INetworkListManager: GUIDs of adapters on networks whose category is Public).
- Produces (addr.rs): `pub fn pick_home(adapters: &[Adapter]) -> Vec<Ipv4Addr>` (up, Ethernet or WiFi, with a gateway,
  private IPv4 outside Tailscale's range, in adapter order); `pub fn home_addresses() -> Vec<Ipv4Addr>`;
  `pub fn home_is_public(adapters: &[Adapter], public: &HashSet<String>) -> bool` (true when there is at least one home
  adapter and every one is public).

- [ ] **Step 1: Write the failing tests** in `addr.rs`:
  `classify_sorts_every_range` (one address per range in Global Constraints, IPv4-mapped forms, plus `8.8.8.8` and
  `2001:db8::1` as `Outside`), `plain_only_from_loopback_and_tailscale` (`192.168.1.20` false, `100.101.102.103` true,
  `127.0.0.1` true), `pick_home_skips_vpn_tailscale_and_down_adapters` (fixtures: an Ethernet with gateway
  `192.168.1.20` kept; a WiFi down; an `Other` adapter with `10.2.0.2` (a VPN); an Ethernet holding `100.101.102.103`;
  an Ethernet without gateway → result `[192.168.1.20]`), `home_is_public_only_when_every_home_adapter_is`.
- [ ] **Step 2:** Run `cargo test --release -p string-app phone_link::addr` → FAIL (missing items).
- [ ] **Step 3:** Implement the items above. The Windows calls stay in `netinfo.rs`; `addr.rs` only picks.
- [ ] **Step 4:** Run the same command → PASS; `cargo test --release -p string-platform netinfo` → PASS (a smoke test
  that `adapters()` returns without panicking).
- [ ] **Step 5: Commit** "Phone link: sort peers into local, Tailscale and home, and find the home addresses".

### Task 2: String's certificate and the DPAPI wrapper

**Files:**
- Create: `native/string-app/src/integration/phone_link/cert.rs`
- Create: `native/string-platform/src/dpapi.rs` (windows-sys feature `Win32_Security_Cryptography`)
- Modify: `native/string-app/Cargo.toml` (add `rcgen` with the ring backend, no aws-lc; check `cargo tree -d` shows no
  second `ring` or `rustls`)

**Interfaces:**
- Produces: `pub fn protect(data: &[u8]) -> io::Result<Vec<u8>>`, `pub fn unprotect(data: &[u8]) -> io::Result<Vec<u8>>`
  (string-platform `dpapi`).
- Produces: `pub struct LinkCert { pub der: Vec<u8>, pub key_der: Vec<u8> /* PKCS#8 */, pub fingerprint: String }`;
  `pub fn fingerprint(der: &[u8]) -> String`; `pub const FILE: &str = "phone-link-cert.json"`;
  `impl LinkCert { pub fn load_or_make(root: &Path) -> io::Result<(LinkCert, Made)> }`,
  `pub enum Made { Loaded, New, Replaced(String /* why the old one couldn't be used */) }`.
  File: `{"v":1,"cert":"<base64 DER>","key":"<base64 DPAPI blob>"}`, written with the existing atomic write.

- [ ] **Step 1: Write the failing tests:** `fingerprint_is_base64url_sha256` (fixed bytes `b"string"` →
  the base64url of their SHA-256, 43 chars, no `=`), `made_once_then_loaded` (two calls in one temp folder: `New`
  then `Loaded`, same fingerprint), `a_broken_file_is_replaced_and_says_why` (garbage file → `Replaced(_)`, new
  fingerprint), `the_key_is_not_stored_plain` (file text doesn't contain base64 of `key_der`),
  `nothing_goes_into_state_json` (no `state.json` created in the folder), `dpapi_round_trips` (string-platform).
- [ ] **Step 2:** `cargo test --release -p string-app phone_link::cert` → FAIL.
- [ ] **Step 3:** Implement with rcgen (`KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256)`, validity now → +20 years,
  subject "String phone link"); `fingerprint` with sha2 + base64 `URL_SAFE_NO_PAD`.
- [ ] **Step 4:** Same command → PASS; `cargo test --release -p string-platform dpapi` → PASS.
- [ ] **Step 5: Commit** "Phone link: String's own certificate, its key kept with Windows' data protection".

### Task 3: Accepting connections without tiny_http (TLS and plain)

**Files:**
- Create: `native/string-app/src/integration/phone_link/conn.rs`
- Modify: `serve.rs` (remove `run`/`answer`; `Reply` gains `pub file: Option<FileSlice>`; every `Reply { .. }`
  literal in `phone_link/` gets `file: None`), `mod.rs` (`Running` holds a `conn::Listener`),
  `native/string-app/Cargo.toml` (add `rustls = { version = "0.23", default-features = false, features = ["ring",
  "std", "tls12"] }` and `httparse`; move `tiny_http` to `[dev-dependencies]` if only `lyrics.rs` tests still use it)

**Interfaces:**
- Consumes: `LinkCert` (Task 2), `addr::classify`, `plain_allowed` (Task 1), `serve::route`, `serve::Req`.
- Produces: `pub struct FileSlice { pub file: std::fs::File, pub start: u64, pub len: u64 }` (in `serve.rs`);
  `pub struct Listener` with `pub fn start(addr: SocketAddr, cert: Option<Arc<LinkCert>>, shared: Arc<Shared>) ->
  io::Result<Listener>`, `pub fn local_addr(&self) -> SocketAddr`, `pub fn stop(self)` (returns within about a second;
  given `0.0.0.0` it also binds `[::]` on the same port when it can);
  `fn is_tls_start(first: u8) -> bool` (`0x16`). Without a certificate (tests, or a failed load) only plain from
  loopback/Tailscale is served.
- Behaviour: bind `0.0.0.0:47533` and, when possible, `[::]:47533` (IPv6-only socket); in a self-test
  `127.0.0.1:0` as now. Per connection: `classify` the peer (Outside → close); peek one byte; TLS → rustls
  `ServerConnection`; plain → only if `plain_allowed`. Requests are read with httparse (at most 64 headers, 16 KiB of
  head; body by `Content-Length` up to the route's limit, larger → 413), keep-alive honoured, idle timeout 30 s, write
  timeout 30 s, and the stop flag checked between requests and between 64 KiB pieces of a file body.
  `Reply.file` bodies are streamed from `start` for `len` bytes.

- [ ] **Step 1: Write the failing tests** (in `conn.rs`, real sockets on loopback, a rustls client whose verifier
  compares the fingerprint): `a_client_pinning_the_fingerprint_gets_hello_401` (TLS, no token → 401),
  `a_client_pinning_another_fingerprint_fails_the_handshake`, `plain_http_from_loopback_still_answers`,
  `plain_is_refused_for_home_and_outside_peers` (unit test of the per-connection gate with peers `192.168.1.20` and
  `8.8.8.8` → closed, no bytes written; the gate takes the peer as a parameter so the test can pass any address),
  `two_requests_on_one_connection`, `an_oversized_body_gets_413`, `a_file_body_streams_the_slice`
  (`FileSlice{start:3,len:4}` of a 10-byte temp file → exactly those 4 bytes),
  `stop_returns_within_a_second_while_a_client_reads_slowly` (client reads 1 byte of a large file body and stalls;
  `stop()` returns in < 1.5 s).
- [ ] **Step 2:** `cargo test --release -p string-app phone_link::conn` → FAIL.
- [ ] **Step 3:** Implement `conn.rs`; switch `mod.rs` to it. `PhoneLink::tick` no longer restarts the listener when
  addresses change (it binds every network), only when the setting turns on or off.
- [ ] **Step 4:** `cargo test --release -p string-app phone_link` → PASS (the existing serve, mod, lyrics, stats,
  genres tests included).
- [ ] **Step 5: Commit** "Phone link: accept connections itself, HTTPS for the home network, plain HTTP only over
  Tailscale".

### Task 4: The pairing code, pair and hello replies, the link's status

**Files:**
- Modify: `mod.rs` (`LinkStatus`, `pairing()`, `tick`), `serve.rs` (`pair`, hello branch of `route`),
  `phones.rs` (`pub fn link_id(&self) -> &str` returning `profile`)

**Interfaces:**
- Consumes: Tasks 1–3.
- Produces: `pub struct Reach { pub port: u16, pub home: Vec<Ipv4Addr>, pub tailscale: Option<Ipv4Addr>, pub public: bool }`;
  `LinkStatus::{Off, Listening(Reach), NoNetwork, Failed(String)}` (`NoTailscale` goes);
  `Shared` gains `pub reach: Mutex<Reach>` and `pub cert: Option<Arc<LinkCert>>` (read by `route`).
  `pairing()` returns the link
  `string-phone://pair?h=<home…>&h=<tailscale>&p=47533&c=<code>&f=<fingerprint>&i=<link id>` (home addresses first;
  `f` only with a certificate). Pair reply adds `"cert"`, `"link"`, `"addresses"`; hello adds the same plus
  `"api": 2`. Addresses are re-read every `RECHECK` (30 s); `public` = `home_is_public(...)`.

- [ ] **Step 1: Write the failing tests:** `pairing_link_lists_home_then_tailscale_with_fingerprint_and_link`
  (a fixed `Reach` → the exact link string), `pair_reply_carries_cert_link_and_addresses`,
  `hello_says_api_2_with_cert_link_and_addresses`, `no_network_when_nothing_to_listen_for` (no home, no Tailscale,
  not a self-test → `NoNetwork`), `the_link_id_is_the_profile_and_survives_a_new_certificate` (delete the cert file,
  reload: fingerprint differs, link id same).
- [ ] **Step 2:** `cargo test --release -p string-app phone_link` → FAIL.
- [ ] **Step 3:** Implement. `screens/settings.rs` compiles against the new `LinkStatus` (its words change in Task 8).
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** "Phone link: the pairing code carries the key's fingerprint, the link id and every address".

### Task 5: Songs: `GET /v1/song?id=`

**Files:**
- Create: `native/string-app/src/integration/phone_link/songs.rs`
- Modify: `snapshot.rs` (`impl Source { pub fn song_file(&self, id: &str) -> Option<(&str, Option<&str>)> }`: path and
  revision of a song in this copy, by exact id), `serve.rs` (route `/v1/song`, GET only, token required)

**Interfaces:**
- Consumes: `Reply.file` / `FileSlice` (Task 3), `Source`.
- Produces: `pub fn answer(req: &Req, shared: &Shared) -> Reply`; `fn range_start(header: Option<&str>) -> Option<u64>`
  (only `bytes=N-`); `Req` gains `pub range: Option<String>` and `pub if_range: Option<String>` (read in `conn.rs`).
  Replies: 200 whole file with `Content-Length`, `Accept-Ranges: bytes`, `ETag: "<revision>"`; 206 with
  `Content-Range: bytes N-(len-1)/len` when `Range: bytes=N-` and (`If-Range` absent or equal to the ETag) and
  `N < len`; 416 when `N >= len`; other range forms → 200 whole; unknown id, not in the copy, or file gone → 404.
  The query's `id` is percent-decoded (`form_urlencoded`); it is only ever looked up, never opened as a path.

- [ ] **Step 1: Write the failing tests** (temp files listed in a fixture `Source`): `whole_song_with_etag`,
  `resumes_from_a_byte`, `if_range_with_an_old_revision_sends_it_whole`, `start_past_the_end_is_416`,
  `other_range_forms_send_it_whole`, `unknown_id_is_404`, `a_real_path_not_in_the_library_is_404` (id = the path of an
  existing temp file not in the copy), `odd_ids_are_404` (`..\\x`, empty, `%00`), `a_deleted_file_is_404`,
  `no_token_is_401`.
- [ ] **Step 2:** `cargo test --release -p string-app phone_link::songs` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command → PASS.
- [ ] **Step 5: Commit** "Phone link: send songs straight from the library, resumable".

### Task 6: Covers: `GET /v1/cover?album=&px=`

**Files:**
- Create: `native/string-app/src/integration/phone_link/covers.rs`
- Modify: `snapshot.rs` (`SongOut` keeps `#[serde(skip)] cover: Arc<CoverSource>`;
  `pub fn album_covers(&self, key: &str) -> Vec<Arc<CoverSource>>` in album song order), `ui/covers.rs`
  (`pub(crate) fn picture_image(s: &CoverSource, px: u32) -> Option<DynamicImage>`: the file, then the embedded picture,
  then the folder picture, no pattern; `source_image` uses it), `serve.rs` (route, GET, token)

**Interfaces:**
- Produces: `pub fn answer(req: &Req, shared: &Shared) -> Reply`: the first album song whose `picture_image` is Some,
  scaled to fit `min(px, 1024)` (default 600 when `px` is missing or not a number), JPEG quality 85,
  `Content-Type: image/jpeg`; none → 404; unknown album → 404. A gate in `Shared` lets at most two run at once (others
  wait).

- [ ] **Step 1: Write the failing tests:** `a_cover_comes_as_a_jpeg_no_bigger_than_asked` (fixture folder picture
  1200×1200 PNG made in the test, `px=300` → JPEG decoding to 300×300), `px_is_capped_at_1024`,
  `an_album_without_a_picture_is_404`, `an_unknown_album_is_404`, `the_second_song_s_picture_counts`
  (first song without, second with).
- [ ] **Step 2:** `cargo test --release -p string-app phone_link::covers` → FAIL.
- [ ] **Step 3:** Implement.
- [ ] **Step 4:** Same command → PASS, and `cargo test --release -p string-app covers` (existing cover tests) → PASS.
- [ ] **Step 5: Commit** "Phone link: covers from String's own pictures".

### Task 7: Announcing on the home network

**Files:**
- Create: `native/string-platform/src/dnssd.rs` (windows feature `Win32_NetworkManagement_Dns`)
- Modify: `mod.rs` (`Running` holds `Option<Announcement>`; not in a self-test)

**Interfaces:**
- Produces: `pub struct Announcement`; `pub fn announce(instance: &str, port: u16, txt: &[(&str, &str)]) ->
  io::Result<Announcement>` (DnsServiceRegister; waits up to 5 s for the completion callback); `Drop` deregisters.
  Instance name: `String on <COMPUTERNAME>` (the PC's name, as the library copy's `pcName` already carries it).
  In `phone_link`: `fn txt(link: &str) -> [(&'static str, String); 2]` = `[("id", link), ("v", "1")]`.
- A failure is written once to errors.log and the link keeps listening (remembered addresses still work).

- [ ] **Step 1: Write the failing tests:** `txt_record_has_the_link_id_and_version` (pure);
  `announce_and_withdraw` in string-platform, `#[ignore]` with a comment that it needs Windows' DNS-SD (run it
  locally once: `cargo test --release -p string-platform dnssd -- --ignored`).
- [ ] **Step 2:** Run → FAIL.
- [ ] **Step 3:** Implement. If the local ignored test shows DnsServiceRegister failing on this Windows, rule (ledger)
  and switch to the `mdns-sd` crate with the same `announce` signature.
- [ ] **Step 4:** Both → PASS (the ignored one locally).
- [ ] **Step 5: Commit** "Phone link: String announces itself on the home network".

### Task 8: Settings → Phone on the PC, and the docs

**Files:**
- Modify: `native/string-app/src/screens/settings.rs` (the phone panel), `DEVELOPING.md` ("Phone link" section)

**Interfaces:**
- Consumes: `LinkStatus::Listening(Reach)` (Task 4).
- Produces: words from Global Constraints. The status line: "On your home network and Tailscale", "On your home
  network", "On Tailscale" by what `Reach` holds; `NoNetwork` → "Not connected to a network." The public-network line
  shows when `reach.public`. No line says Tailscale is needed.

- [ ] **Step 1: Write the failing test:** `phone_panel_words_follow_the_reach` (a pure `fn reach_words(&Reach) ->
  (String, Option<&'static str>)` returning the status and the optional public-network line; four cases).
- [ ] **Step 2:** `cargo test --release -p string-app settings::` → FAIL.
- [ ] **Step 3:** Implement; update DEVELOPING.md: listening on every network, HTTPS with the pinned certificate
  (file name, DPAPI), plain only over Tailscale/loopback, the announcement, `/v1/song`, `/v1/cover`, hello's fields.
- [ ] **Step 4:** Same command → PASS. Push `native/**`; the "PC tests" run must be green (the self-test's phone link
  steps included).
- [ ] **Step 5: Commit** "Phone link: Settings say how phones reach String, and when Windows calls the network public".

## Phone side (`ios/`)

Each task ends with a push of `ios/**` and a green "iPhone" run (tests, screenshots, check-dark).

### Task 9: One checked HTTPS connection

**Files:**
- Create: `ios/String/Hub/PinnedTrust.swift`
- Modify: `ios/String/Hub/HubClient.swift` (`init(host:port:fingerprint:session:)`, `url(_:)` picks `https` when
  `fingerprint != nil`, `static func session(wifiOnly: Bool = false) -> URLSession` with `PinnedTrust.shared` as
  delegate), `PairingStore.swift` (`Pairing` gains `fingerprint: String?`, decoded with a default so a Keychain item
  from before still loads), `StatsStore.swift` and `GenreStore.swift` (their own URL building goes through
  `HubClient`), every `HubClient(host:port:session:)` call (5 places) passes `pairing.fingerprint`
- Test: `ios/StringTests/PinnedTrustTests.swift`, `ios/StringTests/Fixtures/pc-cert.der` (a throwaway self-signed
  certificate made once with openssl; its fingerprint written in the test)

**Interfaces:**
- Produces: `enum Fingerprint { static func of(_ der: Data) -> String }` (base64url SHA-256, no padding);
  `final class PinnedTrust: NSObject, URLSessionDelegate, Sendable` with `static let shared`,
  `func use(_ fingerprint: String?)`, `static func decide(certificate der: Data?, pinned: String?) -> Bool` (true only
  when both exist and match), `func refused(host: String) -> Bool` (whether the last connection to `host` failed on the
  certificate, so callers can tell a wrong key from no answer). `HubError` gains `.wrongKey`.

- [ ] **Step 1: Write the tests:** `test_fingerprintMatchesThePC` (fixture DER → the known 43-character value, same as
  Rust's for the same bytes), `test_theRightCertificatePasses`, `test_anotherCertificateIsRefused`,
  `test_noPinRefusesEverything`, `test_urlsUseHttpsWithAFingerprintAndHttpWithout`.
- [ ] **Step 2:** Implement. `LibraryStore` calls `PinnedTrust.shared.use(pairing?.fingerprint)` whenever the pairing
  loads or changes.
- [ ] **Step 3:** Push; "iPhone" green, the new test names in the log.
- [ ] **Step 4: Commit** "Phone: every call to the PC goes over HTTPS checked against String's own key".

### Task 10: The new pairing code, the pairing's new fields, pairing by scan

**Files:**
- Modify: `ios/String/Hub/PairLink.swift`, `PairingStore.swift` (`Pairing`), `HubClient.swift` (`Paired`),
  `LibraryStore.swift` (`pair(_:name:)`), `ios/String/Screens/PairScreen.swift`, `ios/project.yml`
  (`NSBonjourServices: [_string-phone._tcp]`; `NSLocalNetworkUsageDescription`: "String finds String on your PC on
  this Wi-Fi to bring over your library and songs.")
- Test: `PairLinkTests.swift`, `LibraryStoreTests.swift`

**Interfaces:**
- Produces: `PairLink { hosts: [String], port, code, fingerprint: String?, link: String? }` with `host` =
  `hosts.first`; parsing accepts repeated `h`. `Pairing` gains `link: String?` and `addresses: [String]` (decoded
  with defaults; `fingerprint` came in Task 9). `Paired` gains
  `cert`, `link`, `addresses` (optional). `pair` tries each host in order with a 2 s wait and keeps the first that
  answers; a pair reply's `cert` must equal the link's `f` when the link has one (otherwise `.wrongKey`). A typed code
  is offered only for an address in Tailscale's range; the screen's words lose "both need Tailscale on".

- [ ] **Step 1: Write the tests:** `test_linkWithFingerprintAndSeveralHosts`, `test_oldLinkStillParses`,
  `test_pairingFromBeforeLoads` (JSON without the new keys), `test_pairTriesTheNextHost`,
  `test_pairRefusesAReplyWithAnotherCert`, `test_typedCodeOnlyForTailscaleAddresses`.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Push; green with the new names.
- [ ] **Step 4: Commit** "Phone: pair by scanning, with String's key and every address".

### Task 11: Finding the PC each sync, and moving the old pairing over

**Files:**
- Create: `ios/String/Hub/PCFinder.swift`, `ios/String/Hub/BonjourBrowser.swift`
- Modify: `HubClient.swift` (`func hello(token:) async throws(HubError) -> Hello`), `LibraryStore.swift`
  (`syncOnce` asks the finder first; status words), `PairingStore.swift`
- Test: `PCFinderTests.swift`, `LibraryStoreTests.swift`

**Interfaces:**
- Produces: `struct Hello: Decodable { api: Int; cert: String?; link: String?; addresses: [String]? }`;
  `protocol ServiceBrowser: Sendable { func hosts(link: String, within: Duration) async -> [String] }` with
  `BonjourBrowser` (NWBrowser on `_string-phone._tcp`, matching TXT `id`, resolving to IPv4 first);
  `enum Probe { case answered(Hello), wrongKey, noAnswer }`;
  `struct PCFinder { func reach(_ pairing: Pairing, probe: (String) async -> Probe, browser: ServiceBrowser) async ->
  `Found`, `enum Found { case reached(Pairing, Hello), newKey, blocked, localNetworkOff, nowhere }`
  (`localNetworkOff` when the browser reports iOS's Local Network access refused (`NWBrowser` waiting with a
  policy-denied error) and no remembered address answered).
- Order: the last working address (`pairing.host`); then the browser's hosts for `pairing.link`; then the other
  `addresses`. The first `.answered` wins: that host goes to the front of `addresses` (at most six, the hello's
  `addresses` merged in after it). A `.wrongKey` at a remembered address is skipped; `.newKey` only when a host found
  by the browser for this link id answers `.wrongKey`; `.blocked` when the browser found hosts and every one gave
  `.noAnswer`; else `.nowhere`.
- Moving over: a pairing without `fingerprint` probes over plain HTTP (only its Tailscale address); a hello with
  `cert` saves `fingerprint`, `link`, `addresses` and the next calls use HTTPS with the same token. Failing that:
  the move-over words. A hello with `api < 2`: the old-PC words; library sync still runs, songs wait.
- Status words (Global Constraints): `.nowhere` → Home's "Open String on your PC…"; `.newKey`, `.blocked`,
  `.localNetworkOff` their own.

- [ ] **Step 1: Write the tests** (fake probe and browser): `test_lastAddressFirst`,
  `test_announcementTakesOverWhenTheAddressChanged`, `test_tailscaleWhenAwayFromHome`,
  `test_anotherPCsKeyAtAnOldAddressIsSkipped`, `test_newKeyOnlyForThisLinkId`,
  `test_blockedWhenFoundButSilent`, `test_localNetworkOffSaysWhereToTurnItOn`, `test_addressesKeepSixNewestFirst`,
  `test_oldPairingMovesOverOnTheFirstHello` (LibraryStore with a stub session: plain hello with `cert` → saved
  pairing has the fingerprint; next snapshot request is `https`), `test_oldPairingWithoutTailscaleSaysHowToMove`,
  `test_oldPCSaysUpdate`.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Push; green with the new names.
- [ ] **Step 4: Commit** "Phone: find String by its announcement or a remembered address; move old pairings to HTTPS".

### Task 12: The song list keyed by String's song ids

**Files:**
- Modify: `ios/String/Library/SongStore.swift`, `ios/String/Library/SongSync.swift` (always ask about unclaimed files
  from the move; `select(_:)` hands the new store the cached `mappings` of that scope, saved by the previous app
  version, for the re-key), `ios/String/Hub/SnapshotCache.swift` (read access to the last `mappings`)
- Test: `SongStoreTests.swift`, `SongSyncTests.swift`

**Interfaces:**
- Produces (SongStore): the index file `songs-by-id.json` (`[String: SongFile]`, key = String song id; `SongFile`
  without `fallbackFor`); `func rekey(navidromeToSongs: [String: Set<String>]) -> Rekeyed` run by `init` when
  `songs-by-id.json` is missing and `songs.json` exists: each old entry's owners = its recorded `owners` ∪ the cached
  mappings for its Navidrome id; one entry per owner pointing at the same `file`; old index deleted only after the new
  one is written. `struct Rekeyed { moved: Int; unclaimed: [String] /* file names */ }`.
  API after: `file(song:) -> URL?`, `hasCopy(song:revision:) -> Bool` (a shared file counts only for an owner whose
  revision matches), `incoming(song:) -> URL`, `keep(song:from:revision:) throws` (never deletes a file another entry
  still points at), `remove(_ songs: [String]) -> Bool`, `adopt(from:)` (build 9) unchanged in effect.
- `SongSync` puts `unclaimed` into `askingToRemove` regardless of `DownloadPlan.askAbove`.

- [ ] **Step 1: Write the tests:** `test_rekeyKeepsEveryFileWhereItIs` (no file moved, renamed or deleted; byte sizes
  equal; every owner finds its file), `test_ownersComeBackFromTheCachedLibrary`,
  `test_unclaimedFilesWaitForAYesHoweverFew` (1 unclaimed → asked, still on disk), `test_rekeyRunsOnce`,
  `test_aSharedFileCountsOnlyForMatchingRevisions`, `test_keepingANewCopyLeavesAFileAnotherSongUses`,
  `test_adoptThenRekey` (a pre-profiles folder moved by `adopt`, then re-keyed: zero downloads).
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Push; green with the new names.
- [ ] **Step 4: Commit** "Phone: keep songs by String's own ids, moving the list over without touching a file".

### Task 13: Songs and covers from String

**Files:**
- Modify: `HubClient.swift` (`func song(id:revision:token:to:) async throws(HubError) -> Bool` /* true when resumed */,
  `func cover(album:px:token:to:) async throws(HubError) -> Bool` /* false on 404 */), `Downloader.swift`,
  `DownloadPlan.swift`, `SongSync.swift`, `CoverStore.swift`, `ios/String/Playback/PlaybackFetchResult.swift`,
  `ios/String/Playback/PlayerEngine.swift` (line ~902: no `navidrome` condition), `ios/String/Main/StringPhoneApp.swift`
  (cover session and client from the pairing)
- Test: `DownloaderTests.swift`, `DownloadPlanTests.swift`, `SongSyncTests.swift`, `CoverStoreTests.swift`,
  `PlayerEngineTests.swift`

**Interfaces:**
- Consumes: `SongStore` (Task 12), `HubClient` with fingerprint (Task 9).
- Produces: `DownloadPlan.Fetch(song: String, revision: String?)`; `notInNavidrome` gone. `song(...to:)` writes to
  `to` (= `incoming(song:)`); a partial download stays there, and a retry sends `Range: bytes=<size>-` and `If-Range: "<revision>"`, appends on 206, starts over on
  200. `Downloader.run(_:client:token:)`, `fetch(_:with:token:asked:)` (build 9's "asked first" kept). The error type is
  `HubError` with the download cases moved over (`couldNotSave`, `needsWiFi`, `notFound`); `NavidromeError` is no longer
  used here. `CoverStore.follow(_:active:wifi:client:token:)`; `Pending` keeps `key` and `file` only; covers asked at
  `Covers.coverPixels`; cover file names unchanged.

- [ ] **Step 1: Write the tests:** `test_aCutOffSongResumesFromItsByte`, `test_aChangedSongComesWhole` (200 to an
  If-Range), `test_aSongAskedForStillGoesFirst` (build 9's test, rewritten for String), `test_everySongCanBeFetched`
  (no `notInNavidrome`), `test_coverComesByAlbumKey`, `test_aCover404WaitsBeforeAskingAgain`,
  `test_coversAlreadyOnThePhoneStay` (existing file names reused, no request).
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Push; green with the new names.
- [ ] **Step 4: Commit** "Phone: songs and covers come from String on the PC".

### Task 14: Navidrome leaves the phone; words and Settings

**Files:**
- Delete: `ios/String/Navidrome/NavidromeClient.swift`, `NavidromeLogin.swift`, `ios/String/Screens/NavidromePanel.swift`,
  `ios/StringTests/NavidromeClientTests.swift`
- Modify: `SettingsScreen.swift`, `Shell.swift`, `StringPhoneApp.swift` (no `-navidrome` launch argument; the
  Navidrome login's Keychain item deleted once at launch, by its existing service name), `Model/Library.swift`
  (`navidrome` field gone; decoding ignores the key), `Model/Snapshot.swift`, `LibraryStore.swift` (no new
  `mappings` are made; `SnapshotCache` still decodes saved ones for Task 12's re-key), `StatsStore.swift`,
  `LyricsScreen.swift`, `HubClient.swift` (`error(_:_:)` 403 words), `StatsScreen.swift` (comment)
- Test: `LibraryStoreTests.swift`, `SnapshotTests.swift`, `NowPlayingSourceTests.swift`

**Interfaces:**
- Produces: `enum PCRoute { case home, tailscale; static func of(host: String) -> PCRoute }`; Settings shows "Over
  Wi-Fi" or "Over Tailscale" and the PC's name. No string in `ios/String` mentions Navidrome; none says Tailscale is
  required.

- [ ] **Step 1: Write the tests:** `test_snapshotWithNavidromeIdsStillDecodes`, `test_routeOfHost`,
  `test_homeLineWhenThePCIsClosed`; and `ios/ci/check-words.py` with `ios/ci/test_check_words.py`: it fails on
  "Navidrome" anywhere in `ios/String/**/*.swift` and on "Tailscale on" inside a string literal there; the "iPhone"
  workflow runs it next to check-dark.
- [ ] **Step 2:** Implement.
- [ ] **Step 3:** Push; green.
- [ ] **Step 4: Commit** "Phone: Navidrome is gone; the words say how to reach String".

### Task 15: The CI stand-in for String speaks HTTPS and sends songs and covers

**Files:**
- Modify: `ios/ci/fake-hub.py` (`--cert`, `--key`: TLS when given; `/v1/hello`; `/v1/song` from a folder of tones by
  song id with `Range`; `/v1/cover` from a fixture picture by album key; `/v1/pair` reply with `cert`, `link`,
  `addresses`), `ios/ci/test_fake_hub.py`, `ios/ci/screenshots.sh` (openssl makes a P-256 certificate; its fingerprint
  goes into the `-open` link as `f=`; the Navidrome stand-in and its steps go; the songs shot waits for two
  `GET /v1/song` lines and a `GET /v1/cover`), `.github/workflows/ios.yml` if it names the removed files
- Delete: `ios/ci/fake-navidrome.py`, `ios/ci/test_fake_navidrome.py`

**Interfaces:**
- Consumes: the wire format from Tasks 4–6 (the snapshot fixture's song ids are the ids `/v1/song` answers).

- [ ] **Step 1: Write the tests** in `test_fake_hub.py`: `test_tls_serves_hello`, `test_song_range`,
  `test_cover_404_and_200`.
- [ ] **Step 2:** `python3 -m unittest ios/ci/test_fake_hub.py` (locally with any Python 3; `ssl` from the standard
  library) → FAIL, then implement → PASS.
- [ ] **Step 3:** Push; "iPhone" green; `hub-songs-home.png` shows the songs on the phone; the log shows the TLS
  pairing, `/v1/song` and `/v1/cover`.
- [ ] **Step 4: Commit** "Phone CI: the stand-in for String speaks HTTPS and sends songs and covers".

## Finish

### Task 16: Whole-branch check

- [ ] **Step 1:** "PC tests" and "iPhone" both green on the branch tip.
- [ ] **Step 2:** Privacy scan of every changed file: the private-words count is 0 and there are no user paths
  (`scratchpad/scan-file.py <file>`, counts only).
- [ ] **Step 3:** Final review by a fresh reviewer (most capable model) on the branch range, using the Review Focus
  above; one fix pass.
- [ ] **Step 4:** Vault note `projects/String/2026-12-xx-phone-link-on-its-own.md`.

### Task 17: The person's try (needs the person)

- [ ] **Step 1:** With the person's yes at that moment: build `--profile dist` of the branch tip (locally, or with the
  "PC test build" workflow) and put it where their daily String runs, the way the earlier phone builds were installed.
- [ ] **Step 2:** `gh workflow run testflight.yml --ref iphone`; scan the public log (counts only) as for every build.
- [ ] **Step 3:** The person, in order: set the PC's home network to Private in Windows (Settings → Network &
  internet → Ethernet → Network profile type → Private), and if their VPN app stays on, allow local network
  connections in it; open the new String; install the TestFlight build; open it once with Tailscale on (the move-over);
  check Settings → Phone on the phone says "Over Tailscale"; turn Tailscale off on the phone at home: it says "Over
  Wi-Fi", new songs and covers come in, and no song is downloaded again (Navidrome's log no longer matters; the
  phone's storage count stays the same).
