# String for iPhone on its own: design

Date: 2026-12-06. Status: approved by the person, 2026-12-06.

Follows `2026-12-03-string-iphone-design.md`, which this changes in one place: where the phone gets its songs and how
it reaches the PC.

## Why

Today the phone needs three things besides String: **Navidrome** on the PC (it sends the song files and covers),
**Tailscale** on both devices (the phone link answers nothing else), and a **Navidrome login** typed on the phone. Each
is one more program to keep running, one more thing to break, and a setup a friend can't do alone.

The goal is String on its own: String on the PC sends everything (the library, songs, covers, lyrics, Stats), and a
new person pairs by scanning a code on the same Wi-Fi. Tailscale stays an option for reaching the PC away from home.

## Goals

1. Setup for a new person: turn on the phone link in String, open String for iPhone, scan the code on the PC's screen
   while both are on the same Wi-Fi. Nothing else to install, no account, no typed address, no login.
2. Everything the phone does today keeps working: the library, likes and playlists both ways, listening into Stats,
   lyrics and translations, Stats, genres, songs and covers.
3. A phone already paired over Tailscale moves over **without pairing again and without downloading its songs again**.
   (An earlier build moved where songs are kept without moving the songs, and the phone fetched about 9 GB again.)
4. Away from home, the phone still syncs over Tailscale when the person has it.
5. The phone keeps playing its own copy of the library with the PC off (unchanged).

## Non-goals

- Syncing while String is closed. The person decided: **String must be open on the PC** to sync. No tray icon, no
  background service. When the phone can't reach it, Home says "Open String on your PC to get new songs."
- Reaching the PC from outside the home without Tailscale: no port forwarding, no relay, no cloud service.
- Playing songs without keeping a copy (streaming). The phone keeps its own copy, as now.
- More than one PC, or several profiles on one phone (still deferred).
- String's reading of Navidrome's play history on the PC (`string-extras/src/phone.rs`, Stats' phone listening from
  other phone apps). That stays as it is; it stops on its own where there is no Navidrome.

## Anti-goals (a failure even if it works)

- Anyone else on the same Wi-Fi (a shared flat, a café, a guest) can read the library, the listening, the pairing
  token or any file on the PC, or can pair without seeing the code on the PC's screen.
- The phone downloads songs it already has.
- String sends a file that isn't a song in its library: the phone never names a path, a folder or a file.
- The person has to know what a certificate, an IP address or a port is. Every problem is said in plain words with
  what to do.
- Anything that costs money or needs an account.

## Constraints

- **Windows Firewall.** The first time a String.exe listens on the network, Windows asks whether to allow it, and the
  person allows private networks, once. The rule is for that program file and those network types: a String.exe in
  another folder asks again, and a network Windows calls *public* stays closed. Windows marks new networks, wired ones
  included, as public unless the person changes it, so String must say when that is what's in the way (Settings →
  Phone, below). A VPN app on the PC or the phone can also block the home network unless it allows local
  connections; the help lines say so.
- **The router.** A guest network, or a router that keeps devices apart ("client isolation"), blocks the phone from
  the PC. The help line on both sides says so.
- **iOS.** The first time the app looks on the home network, iOS asks for Local Network access
  (`NSLocalNetworkUsageDescription` is already in `ios/project.yml`; its wording changes). Looking for String by name
  needs its service type in `NSBonjourServices`. App Transport Security already allows local networking
  (`NSAllowsLocalNetworking`); HTTPS with String's own certificate is checked by the app itself (below).
- **Addresses change.** A home router hands the PC a new address now and then; the address in the code can't be the
  only way to find it.
- **TLS library.** String already ships rustls 0.23 with ring (through ureq). tiny_http's own TLS feature would bring
  rustls 0.20, two major versions older: not used.
- **The phone and the PC update separately.** The person updates String on the PC first, then the phone (see Moving
  over). A new phone app facing an old PC says "Update String on your PC" and keeps playing what it has.
- **Public code.** The repository is public: no personal names, paths, song titles or addresses in code, tests or
  docs.

## Approaches

Three choices, each with the alternatives weighed. The person handed these to the builder ("let's go with your pick");
the one rule they set is above: String must be open to sync.

**1. Keeping the home-network connection private.**
- **Picked: HTTPS with String's own certificate**, its fingerprint carried in the pairing code, which the phone
  remembers and checks on every connection. Standard, well-tested encryption; no certificate authority, no domain
  name.
- Plain HTTP with the pairing token: anyone on the Wi-Fi could read the library and take the token. Rejected
  (anti-goal).
- An encryption scheme of our own built on the pairing code: a stronger pairing story on paper, but custom plumbing on
  both sides that is easy to get subtly wrong. Rejected.

**2. Finding the PC.**
- **Picked: String announces itself on the home network** (DNS-SD, the way AirPlay speakers and printers do), and the
  phone also remembers the addresses that worked, the Tailscale one included.
- Only the address in the code: breaks the first time the router hands out a new one. Rejected.
- Windows' computer name: iPhones don't look up Windows names on the network. Rejected.

**3. The song files.**
- **Picked: String sends each song straight from its library**, by String's own song id, and a cut-off download picks
  up where it stopped.
- Keeping Navidrome as a second source: two ways to do one thing, a login, twice the bugs. Rejected.
- String starting Navidrome for the person: still a second program and a login. Rejected.

## The design

### On the PC (`native/string-app/src/integration/phone_link/`)

**Listening.** While `set.phoneLink` is on, the link listens on every network of the PC (not only Tailscale's
address), port 47533 as now. `addr::allowed` accepts loopback, Tailscale's ranges (as now) and private home-network
ranges: 10.0.0.0/8, 172.16.0.0/12, 192.168.0.0/16, 169.254.0.0/16, fc00::/7, fe80::/10, with IPv4-mapped forms. Any
other address gets its connection closed with no reply; a public-internet address is never accepted. `LinkStatus`
loses `NoTailscale` (a PC with no network at all says "Not connected to a network").

**HTTPS.** Every connection from a home-network address must be TLS. Plain HTTP is still answered, but only from
Tailscale and loopback (Tailscale encrypts on its own): that keeps phones paired before this change working, and the
self-test. The first byte tells them apart (0x16 begins a TLS handshake). TLS is rustls 0.23 with ring, already in
String. tiny_http can't wrap its connections in a current rustls, so the link reads requests itself with httparse
(already in String's dependency tree) and drops tiny_http; `serve::route` stays the single place that decides every
reply. Unchanged: one thread per connection, the request size limits, a stalled phone never holds up another, and
String closing stops the link within about a second. *(My call. The alternative, a TLS front that relays to tiny_http
on loopback, hides the phone's address from `route`.)*

**String's certificate.** Made the first time the link starts, with rcgen (new dependency, from the rustls project):
ECDSA P-256, self-signed, valid for 20 years (the phone checks the fingerprint, not dates or names). Kept in the data
folder in a file of its own, never in state.json (state.json goes into the daily backups), the private key protected
with Windows' per-user data protection (DPAPI). With it, a random **link id** for this String, so a phone tells its
own PC from another String on the same network. The link id is kept apart from the certificate (in
`phone-link.json`), so it outlives a lost key. If the certificate file is lost or unreadable, String makes a new one
and every phone must scan again: the phone says so in plain words, never quietly trusts a new key. The **fingerprint** is the
SHA-256 of the certificate, written as base64url.

**The pairing code.** The QR link gains the fingerprint and the link id, and may carry more than one address (the home
network's, then Tailscale's):
`string-phone://pair?h=192.168.1.20&h=100.101.102.103&p=47533&c=ABCD2345&f=<fingerprint>&i=<link id>`.
Pairing on the home network is by scanning only, because a typed code can't carry the fingerprint. Typing a code
stays for a Tailscale address, as today: over Tailscale the pair reply itself carries the fingerprint. The code rules
are unchanged (10 minutes, 5 tries).

**Pair and hello replies** add `cert` (the fingerprint), `link` and `addresses` (the PC's current home and Tailscale
addresses), and hello says `"api": 2` when songs and covers come from String.

**Announcing.** While listening, String registers `_string-phone._tcp` on port 47533 with the text record `id=<link
id>` and `v=1`, through Windows' own DNS-SD (`DnsServiceRegister`, Windows 10 1809 and later, through the `windows`
crate String already uses), so it doesn't compete with Windows' own responder for the network port and needs no
firewall rule of its own. It unregisters when the link stops. If Windows' service proves unreliable in testing, the
mdns-sd crate is the fallback; the announcement is a convenience, since remembered addresses still work without it.

**Songs: `GET /v1/song?id=<song id>`.** The id must be a song in String's latest copy of the library (`Source`); the
file opened is the path String itself plays for it, read-only. Nothing the phone sends is ever used as a path. The
reply streams from disk in pieces (a song can be a 100 MB FLAC, so never whole in memory), with `Content-Length`,
`Accept-Ranges: bytes` and `ETag` set to the song's `revision`. `Range: bytes=N-` gives 206 from byte N; `If-Range`
with an old revision gives the whole file with 200. Other range forms give the whole file. An unknown id, a song not
in the library, or a file that's gone gives 404. `Reply` gains a body that is a file, streamed.

**Covers: `GET /v1/cover?album=<album key>&px=<size>`.** A JPEG of the picture String shows for that album (the first
of its songs with one: the picture inside the song, then the folder's picture), scaled to at most `px` (capped at
1024), or 404 when there is none. The limits in `ui/covers.rs` apply (32 MiB, 10,000 px a side). At most two covers
are made at a time; the phone keeps every cover it gets, so String keeps none.

**Navidrome ids in the library copy** stay for now (an older phone app still fetches through them) and go in a later
release. String still reads Navidrome's list only where Navidrome is installed.

**Settings → Phone on the PC.** No longer says Tailscale is needed. Under the code: "Your phone and this PC need to be
on the same Wi-Fi. If Windows asks, allow String on private networks." The status names how phones can reach it now
("On your home network and Tailscale"). When the network the PC's home address is on is one Windows calls public
(Windows' network list), it says: "Windows treats this network as public, so your phone can't reach String on it. If
this is your home network, make it private: Settings → Network & internet → (this network) → Network profile type →
Private." *(My call, added after the review: it is the most likely first stumble, and a friend can't see it.)*

### On the phone (`ios/String/`)

**One checked connection.** `HubClient` speaks `https://` with a URLSession delegate that accepts the server only if
its certificate's SHA-256 equals the remembered fingerprint (no system trust, no name check). Every request goes
through it: the library, changes, lyrics, Stats, genres, songs and covers. `Pairing` gains `fingerprint`, `link` and
`addresses` (newest-working first, at most six), kept in the Keychain as now.

**Finding the PC, each sync.** The last address that worked, with a short wait (about 2 s). If that fails, a look for
`_string-phone._tcp` with this link's id (about 3 s, `NWBrowser`), then the other remembered addresses, Tailscale's
included. The first that answers hello with the right certificate moves to the front. A remembered address that
answers with another certificate is simply not this PC (home addresses repeat from one network to the next), and the
search goes on. If none answers: Home says "Open String on your PC to get new songs." Two cases get their own words:
the announcement names this link id but its certificate differs ("String on your PC has a new security key. Scan its
code again."; a new key is never accepted quietly), and the announcement is found but the connection fails ("Found
String on your PC, but it didn't answer. Windows Firewall may be blocking it: see Settings → Phone in String.").
*(My calls after the review.)*

**Pairing.** Scanning reads the new link fields. A typed code is offered only for a Tailscale address, and the
fingerprint comes from the pair reply. If iOS's Local Network access is off, the phone says where to turn it on
(Settings → Privacy & Security → Local Network → String); Tailscale still works without it.

**Moving over (no pairing again).** A pairing without a fingerprint (made before this change) keeps talking plain
HTTP over Tailscale, as now. The first hello from an updated PC String brings `cert`, `link` and `addresses`; the
phone keeps them and uses HTTPS from then on, with the same token. This needs one sync over Tailscale after the
update, which is how the phone reaches the PC today, so the person opens the updated app with Tailscale on once. If
the first sync can't reach Tailscale, the phone says: "Open String for iPhone once with Tailscale on, or scan the code
in String's Phone settings again." Scanning again reaches the same profile, so the songs stay in the same folder and
nothing is downloaded again. *(My call: the move-over doesn't need a home-network path of its own.)* An old PC String
(hello without `api: 2`) gets "Update String on your PC to get new songs", and the phone keeps playing what it has.

**The songs already on the phone.** `SongStore` is keyed by Navidrome id today; it moves to String's song id. On the
first open after the update, each kept song's entry is re-keyed by the String id it already records (`song`, and
`otherSongs` where one file served several), in the same folder: **no file is moved, renamed or fetched again**. A test
proves it, like build 9's `adopt` test. Every String id a file served before (`owners`) still finds it afterwards.
`fallbackFor` (which let a file keep playing when Navidrome gave a song a new id) has no use with String's ids and
goes. An entry with no String id recorded first gets its owners back from the last library copy the phone kept
(`SnapshotCache` still has each song's Navidrome id). Only what is still without an owner goes to the "files String no
longer has" step, and for this move that step always asks, however few (it normally deletes 20 or fewer without
asking). A file shared by several String ids counts as current for each one whose `revision` matches the file's; one
whose revision differs fetches its own copy, and keeping a new copy never deletes a file another song still uses.
*(My calls after the review.)* Fetching then asks `/v1/song` and compares `revision` as now.

**Covers** come from `/v1/cover` by album key at `Covers.coverPixels`. The cover files keep their names, so covers
already on the phone stay.

**Navidrome leaves the phone:** `NavidromeClient`, `NavidromeLogin` (its Keychain item deleted on first open),
`NavidromePanel` in Settings, the "Add your Navidrome login" line, and `notInNavidrome` in the download plan (every
song String lists can be fetched). `NavidromeError` becomes an error for the PC link.

**Words.** Every line that says Tailscale is needed changes: "Can't reach your PC. Is String open there, and is this
phone on the same Wi-Fi?" and the like (`LibraryStore`, `StatsStore`, `HubClient`, `PairScreen`, `LyricsScreen`).
Settings on the phone shows how it's connected: "Over Wi-Fi" or "Over Tailscale".

## Testing

- **Rust:** the address ranges; a TLS client that checks the fingerprint connects, one expecting another fingerprint
  fails; plain HTTP from a home-network address is refused while Tailscale and loopback still work; `/v1/song` whole,
  resumed from a byte, `If-Range` with an old revision, unknown id, an id that is a real path but not in the library,
  odd ids; `/v1/cover` with a picture (a JPEG no bigger than asked), without (404); the certificate made once and kept,
  never written into state.json; the pairing link's `f`, `i` and repeated `h`; hello's new fields; String closing with
  a download in flight.
- **Self-test** (`--smoke-test`): the phone link still answers on loopback.
- **Phone (XCTest):** the fingerprint check accepts the right certificate and refuses another (a fixed certificate in
  the tests); the new link fields; moving a pairing without a fingerprint; re-keying the song list with every file left
  in place; downloads and covers through String; finding the PC (Bonjour behind a protocol with a fake); the new
  words.
- **On the real phone, by the person:** update String on the PC first, then the phone, and open it once with
  Tailscale on (the move-over). Then, with Tailscale off on the phone, at home: songs and covers come in. Away with
  Tailscale on: still syncs. String closed: Home's line.

## Order of work

1. PC: listening on the home network, HTTPS, the certificate, the pairing code, the new hello and pair fields; plain
   HTTP kept for Tailscale.
2. PC: songs and covers.
3. PC: the announcement.
4. Phone: the checked HTTPS connection, the new pairing code, moving the existing pairing over.
5. Phone: songs and covers from String, the song list re-keyed, Navidrome removed.
6. Phone: finding the PC, the new words, Settings.
7. The person updates the PC String, then installs the phone build from TestFlight.

## Left to the builder

- How the request reader is split across files, and its tests.
- The exact certificate file's name and format, and how DPAPI is called.
- IPv6: whether the link also listens on IPv6 (recommended, so addresses found by the announcement connect), within
  the allowed ranges.
- The exact waits and the order of the address tries, within the limits above.
- Whether covers are scaled with the image code String already has or another existing dependency (no new heavy one).
