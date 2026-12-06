@testable import StringPhone
import XCTest

@MainActor
final class LibraryStoreTests: XCTestCase {
    /// XCTest makes a new instance for each test, so each has a folder of its own.
    private let folder = FileManager.default.temporaryDirectory.appending(path: "store-\(UUID().uuidString)")
    private let paired = Pairing(host: "100.101.102.103", port: 47533, token: "tok", phone: "ph1")
    private let first = Date(timeIntervalSince1970: 1_764_900_000)
    private let later = Date(timeIntervalSince1970: 1_764_900_600)

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private var changesFile: URL { folder.appending(path: "changes.json") }
    /// In the fixture: one song nobody liked, one liked, and the playlist they're in.
    private let lamps = #"d:\music\morrow lane\glass harbour\02 lamps along the quay.flac"#
    private let tidewater = #"d:\music\morrow lane\glass harbour\01 tidewater.flac"#
    private let glassHarbour = #"d:\music\morrow lane\glass harbour\03 glass harbour.flac"#

    private func store(_ pairing: Pairing?, now: @escaping () -> Date) -> LibraryStore {
        LibraryStore(
            pairings: MemoryPairingStore(pairing), cache: SnapshotCache(folder: folder),
            session: StubProtocol.session(), changes: ChangeLog(file: changesFile, now: now), now: now)
    }

    private func answerWithTheFixture() throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { _ in (200, ["ETag": #""v1""#], body) }
    }

    /// String answers the phone's changes with `reply`, and the library with the fixture.
    private func answer(changes reply: String) throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { request in
            request.url?.path == "/v1/changes" ? (200, [:], Data(reply.utf8)) : (200, ["ETag": #""v1""#], body)
        }
    }

    private var calls: [String] {
        StubProtocol.requests.map { "\($0.httpMethod ?? "") \($0.url?.path ?? "")" }
    }

    func test_firstStartIsNotPaired() async {
        let s = store(nil) { self.first }
        await s.sync()
        XCTAssertEqual(s.status, .notPaired)
        XCTAssertNil(s.library)
        XCTAssertTrue(StubProtocol.requests.isEmpty, "nothing is asked before pairing")
    }

    func test_pairingFetchesTheLibraryAndKeepsIt() async throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { request in
            request.url?.path == "/v1/pair"
                ? (200, [:], Data(#"{"token":"tok","phone":"ph1"}"#.utf8))
                : (200, ["ETag": #""v1""#], body)
        }
        let s = store(nil) { self.first }
        let error = await s.pair(PairLink(host: "100.101.102.103", port: 47533, code: "ABCD2345"), name: "iPhone")
        XCTAssertNil(error)
        XCTAssertEqual(s.pairing?.token, paired.token)
        XCTAssertEqual(s.pairing?.host, paired.host)
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertEqual(s.status, .synced(first))
        XCTAssertEqual(SnapshotCache(folder: folder).scoped(s.pairing?.scope).load()?.etag, #""v1""#)
    }

    func test_switchingProfilesAtTheSameAddressParksAndRestoresTheOutbox() async throws {
        let body = try SnapshotTests.fixture()
        let s = store(nil) { self.first }
        let link = PairLink(host: "pc", port: 47533, code: "ABCD2345")
        func profile(_ id: String) {
            StubProtocol.answer { req in
                switch req.url?.path {
                case "/v1/pair": (200, [:], Data(#"{"token":"token-\#(id)","phone":"phone","profile":"\#(id)"}"#.utf8))
                case "/v1/changes": (200, [:], Data(#"{"applied":0,"waiting":true,"skipped":[]}"#.utf8))
                default: (200, [:], body)
                }
            }
        }
        profile("a")
        _ = await s.pair(link, name: "Phone")
        s.like(lamps)
        await s.changeSync?.value
        let device = s.changes.device
        profile("b")
        _ = await s.pair(link, name: "Phone")
        XCTAssertFalse(calls.contains("POST /v1/changes"))
        XCTAssertTrue(s.changes.pending.isEmpty)
        XCTAssertNotEqual(s.changes.device, device)
        profile("a")
        _ = await s.pair(link, name: "Phone")
        XCTAssertTrue(calls.contains("POST /v1/changes"))
        XCTAssertEqual(s.changes.device, device)
        XCTAssertEqual(s.changes.pending.first?.kind, .like(song: lamps))
    }

    func test_missingMediaAssociationSurvivesRestartAndThePCNameComesFromTheSnapshot() async throws {
        let original = try SnapshotTests.fixture()
        var doc = try XCTUnwrap(JSONSerialization.jsonObject(with: original) as? [String: Any])
        var songs = try XCTUnwrap(doc["songs"] as? [[String: Any]])
        let index = try XCTUnwrap(songs.firstIndex { $0["navidrome"] as? String != nil })
        let media = try XCTUnwrap(songs[index]["navidrome"] as? String)
        let id = try XCTUnwrap(songs[index]["id"] as? String)
        let s = store(paired) { self.first }
        StubProtocol.answer { _ in (200, [:], original) }
        await s.sync()
        songs[index]["navidrome"] = NSNull()
        doc["pcName"] = "Studio"
        doc["songs"] = songs
        let missing = try JSONSerialization.data(withJSONObject: doc)
        StubProtocol.answer { _ in (200, [:], missing) }
        await s.sync()
        let reopened = store(paired) { self.later }
        XCTAssertEqual(reopened.library?.song(id)?.navidrome, media)
        XCTAssertEqual(reopened.library?.song(id)?.mappingMissing, true)
        XCTAssertEqual(reopened.pcName, "Studio")
    }

    func test_lateUnauthorizedReplyCannotForgetANewerUnpairDecision() async throws {
        let s = store(paired) { self.first }
        let release = DispatchSemaphore(value: 0)
        StubProtocol.answer { _ in
            guard release.wait(timeout: .now() + 4) == .success else { throw URLError(.timedOut) }
            return (401, [:], Data())
        }
        let request = Task { await s.sync() }
        for _ in 0..<100 where StubProtocol.requests.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        s.unpair()
        release.signal()
        await request.value
        XCTAssertEqual(s.status, .notPaired)
        XCTAssertNil(s.pairing)
    }

    func test_manualSyncDrivesTheConnectedSongStore() async throws {
        let s = store(paired) { self.first }
        let files = SongStore(folder: folder.appending(path: "songs"))
        let suite = "manual-sync-\(UUID().uuidString)"
        defer { UserDefaults().removePersistentDomain(forName: suite) }
        let songs = SongSync(store: files, downloader: Downloader(store: files), login: { nil },
                             session: { _ in StubProtocol.session() }, defaults: UserDefaults(suiteName: suite)!)
        songs.follow(s)
        try answerWithTheFixture()
        await s.sync()
        for _ in 0..<100 where !songs.waitingForLogin { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertTrue(songs.waitingForLogin)
    }

    func test_aSnapshotThatCouldNotBeSavedCannotDriveRemovals() async throws {
        let s = store(paired) { self.first }
        try answerWithTheFixture()
        await s.sync()
        let count = s.library?.songs.count
        let archive = folder.appending(path: "snapshot.plist")
        let fm = FileManager.default
        try fm.removeItem(at: archive)
        try fm.createDirectory(at: archive, withIntermediateDirectories: false)
        try Data([1]).write(to: archive.appending(path: "block-replacement"))
        StubProtocol.answer(200, #"{"api":1,"complete":true,"songs":[],"liked":[],"albums":[],"artists":[],"playlists":[],"lyricsShift":{},"tint":"mono","art":"tinted"}"#)
        await s.sync()
        XCTAssertEqual(s.library?.songs.count, count)
        guard case .away = s.status else { return XCTFail("A failed snapshot save reported success") }
    }

    func test_aWrongCodeSaysWhyAndPairsNothing() async {
        StubProtocol.answer(403, #"{"error":"That code isn't right."}"#)
        let s = store(nil) { self.first }
        let error = await s.pair(PairLink(host: "100.101.102.103", port: 47533, code: "ABCD2345"), name: "iPhone")
        XCTAssertEqual(error, .refused("That code isn't right."))
        XCTAssertNil(s.pairing)
        XCTAssertEqual(s.status, .notPaired)
    }

    func test_unchangedKeepsTheLibraryAndMovesTheTime() async throws {
        try answerWithTheFixture()
        var clock = first
        let s = store(paired) { clock }
        await s.sync()
        StubProtocol.answer(304)
        clock = later
        await s.sync()
        XCTAssertEqual(StubProtocol.requests.last?.value(forHTTPHeaderField: "If-None-Match"), #""v1""#)
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertEqual(s.status, .synced(later))
    }

    func test_aPhoneRemovedOnThePCForgetsThePairingButKeepsTheLibrary() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.answer(401)
        await s.sync()
        XCTAssertEqual(s.status, .forgotten)
        XCTAssertNil(s.pairing)
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertEqual(s.awayLine, "String on your PC forgot this phone. Pair again in Settings.")
    }

    func test_stringClosedShowsTheLastCopy() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.fail(.cannotConnectToHost)
        await s.sync()
        XCTAssertEqual(s.status, .away(first, .stringClosed))
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertTrue(s.awayLine?.hasPrefix("String isn't open on your PC. This is your copy from ") == true, s.awayLine ?? "")
        StubProtocol.fail(.timedOut)
        await s.sync()
        XCTAssertTrue(s.awayLine?.hasPrefix("Can't reach your PC. Is Tailscale on? This is your copy from ") == true)
    }

    func test_opensFromTheLastCopyBeforeAnySync() async throws {
        try SnapshotCache(folder: folder).save(body: try SnapshotTests.fixture(), etag: #""v1""#, at: first)
        let s = store(paired) { self.later }
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
    }

    func test_aNewerStringSaysSo() async {
        StubProtocol.answer(200, #"{"api":2,"complete":true}"#, headers: ["ETag": #""v2""#])
        let s = store(paired) { self.first }
        await s.sync()
        XCTAssertEqual(s.status, .away(nil, .newerString))
        XCTAssertEqual(s.awayLine, "String on your PC is newer than this app. Update String for iPhone to sync again.")
        XCTAssertNil(s.library)
    }

    /// Library and Search have nothing to show until the first copy arrives; this line says why, in plain words.
    func test_emptyLineSaysWhatToDo() async throws {
        XCTAssertEqual(store(nil) { self.first }.emptyLine, "Pair with String on your PC to see your library here.")
        let waiting = store(paired) { self.first }
        XCTAssertEqual(waiting.emptyLine, "Getting your library from String on your PC…")
        StubProtocol.fail(.cannotConnectToHost)
        await waiting.sync()
        XCTAssertEqual(waiting.emptyLine, "String isn't open on your PC.")
        let none = #"{"api":1,"complete":true,"tint":"mono","art":"tinted","songs":[],"albums":[],"artists":[],"liked":[],"playlists":[],"lyricsShift":{}}"#
        StubProtocol.answer(200, none, headers: ["ETag": #""v0""#])
        await waiting.sync()
        XCTAssertEqual(waiting.emptyLine, "Your library in String on your PC has no songs yet.")
        try answerWithTheFixture()
        await waiting.sync()
        XCTAssertNil(waiting.emptyLine)
    }

    /// A sync cut short (the app going to the background) is not trouble: nothing changes.
    func test_aCancelledSyncChangesNothing() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.fail(.cancelled)
        await s.sync()
        XCTAssertEqual(s.status, .synced(first))
        XCTAssertNil(s.awayLine)
    }

    func test_pairingProblemsInPlainWords() {
        XCTAssertEqual(LibraryStore.pairingProblem(.refused("That code has run out.")), "That code has run out.")
        XCTAssertEqual(
            LibraryStore.pairingProblem(.stringClosed),
            "Nothing answered there. Is String open on your PC, with Let my phone connect on in Settings → Phone?")
        XCTAssertEqual(
            LibraryStore.pairingProblem(.unreachable),
            "Can't reach your PC. Check the address, and that Tailscale is on here and on the PC.")
        XCTAssertNil(LibraryStore.pairingProblem(.cancelled))
        for error: HubError in [.unpaired, .notReady, .newerString, .unexpected(500)] {
            XCTAssertFalse(LibraryStore.pairingProblem(error)?.isEmpty ?? true, "\(error)")
        }
    }

    func test_unpairForgetsThePairingOnly() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        s.unpair()
        XCTAssertNil(s.pairing)
        XCTAssertEqual(s.status, .notPaired)
        XCTAssertEqual(s.library?.songs.count, 8)
    }

    // MARK: Changes made on the phone

    func test_aLikeShowsAtOnce() async throws {
        try answer(changes: #"{"applied":0,"waiting":true,"skipped":[]}"#)
        let s = store(paired) { self.first }
        await s.sync()
        s.like(lamps)
        XCTAssertEqual(s.library?.liked.first?.song, lamps, "shown before String answers")
        XCTAssertEqual(s.library?.liked.first?.at, first)
        s.unlike(tidewater)
        XCTAssertFalse(s.library?.liked.contains { $0.song == tidewater } ?? true)
        let made = s.newPlaylist(named: "Road trip")
        XCTAssertNotNil(made.range(of: "^[0-9a-f]{16}$", options: .regularExpression), made)
        s.add(lamps, to: made)
        s.remove(glassHarbour, from: "night-drive")
        XCTAssertEqual(s.library?.playlists.last?.name, "Road trip")
        XCTAssertEqual(s.library?.playlists.last?.songs, [lamps])
        XCTAssertEqual(s.library?.playlists.first?.songs.contains(glassHarbour), false)
        XCTAssertEqual(s.changes.pending.count, 5)
        await s.changeSync?.value
    }

    func test_syncSendsChangesBeforeTheLibrary() async throws {
        try answer(changes: #"{"applied":1,"waiting":false,"skipped":[]}"#)
        let s = store(paired) { self.first }
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(calls, ["POST /v1/changes", "GET /v1/snapshot"])
        StubProtocol.answer(304)
        await s.sync()
        XCTAssertEqual(calls, ["GET /v1/snapshot"], "nothing left to send")
    }

    func test_appliedChangesLeaveThePhone() async throws {
        try answer(changes: #"{"applied":2,"waiting":false,"skipped":[]}"#)
        let s = store(paired) { self.first }
        s.like(lamps)
        s.unlike(tidewater)
        await s.changeSync?.value
        XCTAssertEqual(s.changes.pending, [])
        XCTAssertEqual(ChangeLog(file: changesFile).pending, [])
        XCTAssertNil(s.changesLine)
    }

    /// String took the like, then the call for its library dropped: the like still shows until String's copy comes.
    func test_takenChangesShowUntilStringsCopyComes() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.answer { request in
            guard request.url?.path == "/v1/changes" else {
                throw URLError(.timedOut)
            }
            return (200, [:], Data(#"{"applied":1,"waiting":false,"skipped":[]}"#.utf8))
        }
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(s.changes.pending, [])
        XCTAssertEqual(s.library?.liked.first?.song, lamps)
        // String's own copy decides from here (this made-up one doesn't have the like).
        try answerWithTheFixture()
        await s.sync()
        XCTAssertEqual(calls, ["GET /v1/snapshot"])
        XCTAssertNotEqual(s.library?.liked.first?.song, lamps)
    }

    /// String answers the changes only once its own copy has them, so an unchanged copy right after has the last
    /// word: a like String passed over (an unlike made later on the PC wins) doesn't stay shown.
    func test_anUnchangedCopyAfterChangesHasTheLastWord() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.answer { request in
            request.url?.path == "/v1/changes"
                ? (200, [:], Data(#"{"applied":1,"waiting":false,"skipped":[]}"#.utf8))
                : (304, ["ETag": #""v1""#], Data())
        }
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(calls, ["POST /v1/changes", "GET /v1/snapshot"])
        XCTAssertEqual(s.changes.pending, [])
        XCTAssertNotEqual(s.library?.liked.first?.song, lamps)
    }

    func test_waitingChangesStayAndSaySo() async throws {
        try answer(changes: #"{"applied":0,"waiting":true,"skipped":[]}"#)
        let s = store(paired) { self.first }
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(s.changes.pending.count, 1)
        XCTAssertEqual(s.changesLine, "String on your PC isn't taking changes from this phone yet.")
        XCTAssertEqual(s.status, .synced(first), "the library still comes")
        XCTAssertEqual(s.library?.liked.first?.song, lamps)
    }

    /// A String from before the phone could make changes doesn't know the call: the library still syncs.
    func test_anOlderStringStillSyncs() async throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { request in
            request.url?.path == "/v1/changes" ? (404, [:], Data()) : (200, ["ETag": #""v1""#], body)
        }
        let s = store(paired) { self.first }
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(s.status, .synced(first))
        XCTAssertEqual(s.changes.pending.count, 1)
        XCTAssertEqual(s.changesLine, "String on your PC isn't taking changes from this phone yet.")
    }

    func test_awayChangesSayTheyWillReachString() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        StubProtocol.fail(.cannotConnectToHost)
        s.like(lamps)
        await s.changeSync?.value
        XCTAssertEqual(s.status, .away(first, .stringClosed))
        XCTAssertEqual(s.changesLine, "1 change will reach String when it's open on your PC.")
        _ = s.newPlaylist(named: "Road trip")
        await s.changeSync?.value
        XCTAssertEqual(s.changesLine, "2 changes will reach String when it's open on your PC.")
    }

    func test_skippedChangesAreSaid() async throws {
        try answer(
            changes: #"{"applied":1,"waiting":false,"skipped":[{"seq":1,"why":"That playlist is gone from String."}]}"#)
        let s = store(paired) { self.first }
        s.add(lamps, to: "night-drive")
        await s.changeSync?.value
        XCTAssertEqual(s.changesLine, "String skipped 1 change: That playlist is gone from String.")
        XCTAssertEqual(s.changes.pending, [])
        StubProtocol.answer(304)
        await s.sync()
        XCTAssertNil(s.changesLine, "said until the next sync")
    }

    /// Weeks away from the PC: the changes go in parts, each well under what String takes in one call.
    func test_manyChangesGoInParts() async throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { request in
            guard request.url?.path == "/v1/changes" else {
                return (200, ["ETag": #""v1""#], body)
            }
            struct Sent: Decodable {
                let changes: [Change]
            }
            let last = try JSONDecoder().decode(Sent.self, from: StubProtocol.body(of: request)).changes.last?.seq ?? 0
            return (200, [:], Data(#"{"applied":\#(last),"waiting":false,"skipped":[]}"#.utf8))
        }
        let s = store(paired) { self.first }
        for _ in 0..<1_001 {
            s.changes.record(
                .heard(song: lamps, title: "Lamps Along the Quay", artist: "Morrow Lane", seconds: 200, counted: true))
        }
        await s.sync()
        XCTAssertEqual(calls, ["POST /v1/changes", "POST /v1/changes", "POST /v1/changes", "GET /v1/snapshot"])
        XCTAssertLessThan(StubProtocol.requests.map { StubProtocol.body(of: $0).count }.max() ?? 0, 512 * 1024)
        XCTAssertEqual(s.changes.pending, [])
    }
}
