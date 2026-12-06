@testable import StringPhone
import XCTest

@MainActor
final class LyricsTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "lyrics-\(UUID())")
    private let paired = Pairing(host: "100.101.102.103", port: 47533, token: "test", phone: "phone-1")
    private let song = #"d:\music\demo #1\a & b.flac"#
    private let synced = #"{"status":"synced","shift":0.5,"lines":[{"t":2,"text":"Glow"},{"t":5,"text":"Again"}]}"#

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    func testLyricsScreenshotOpensOverNowPlaying() {
        let launch = ScreenRoute.launch(arguments: ["app", "-screen", "lyrics"])
        XCTAssertEqual(launch.screen, .nowplaying)
        XCTAssertTrue(launch.lyricsOpen)
        XCTAssertFalse(ScreenRoute.launch(arguments: ["app", "-screen", "nowplaying"]).lyricsOpen)
    }

    func testPairedRequestAndLinesReopenedOffline() async throws {
        StubProtocol.answer(200, synced)
        let store = LyricsStore(folder: folder, now: Date.init)
        let got = try await store.load(song: song, pairing: paired, session: StubProtocol.session(), localOnly: true)
        XCTAssertEqual(got.lines.map(\.text), ["Glow", "Again"])
        XCTAssertEqual(got.shift, 0.5)
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.url?.path, "/v1/lyrics")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer test")
        let body = try XCTUnwrap(try JSONSerialization.jsonObject(with: StubProtocol.body(of: request)) as? [String: Any])
        XCTAssertEqual(body["song"] as? String, song)
        XCTAssertEqual(body["localOnly"] as? Bool, true)

        StubProtocol.fail(.notConnectedToInternet)
        let reopened = LyricsStore(folder: folder, now: Date.init)
        let offline = try await reopened.load(song: song, pairing: paired, session: StubProtocol.session(), localOnly: true)
        XCTAssertEqual(offline, got)
        let shifted = try await reopened.load(song: song, pairing: paired, session: StubProtocol.session(), localOnly: true,
                                              snapshotShift: 0, snapshotDate: .distantFuture)
        XCTAssertEqual(shifted.shift, 0, "A later snapshot can reset the saved timing while offline")
        XCTAssertTrue(StubProtocol.requests.isEmpty)
    }

    func testConfirmedMissExpiresAtThirtyDays() async throws {
        let start = Date(timeIntervalSince1970: 1_760_000_000)
        var now = start
        let store = LyricsStore(folder: folder, now: { now })
        let session = StubProtocol.session()
        StubProtocol.answer(200, #"{"status":"none","shift":0,"lines":[]}"#)
        let miss = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(miss.status, .none)
        StubProtocol.answer(200, synced)
        now = start.addingTimeInterval(30 * 86_400 - 1)
        let reopened = LyricsStore(folder: folder, now: { now })
        let kept = try await reopened.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(kept.status, .none)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        now = now.addingTimeInterval(1)
        let found = try await reopened.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(found.status, .synced)
        XCTAssertEqual(StubProtocol.requests.count, 1)
    }

    func testKeptWordsAreAskedForAgainAfterAMinuteForATranslationMadeSince() async throws {
        let start = Date(timeIntervalSince1970: 1_760_000_000)
        var now = start
        let store = LyricsStore(folder: folder, now: { now })
        let session = StubProtocol.session()
        StubProtocol.answer(200, synced)
        let first = try await store.load(song: song, pairing: paired, session: session, localOnly: true)
        XCTAssertNil(first.tr)
        let translated = #"{"status":"synced","shift":0.5,"lines":[{"t":2,"text":"Glow"},{"t":5,"text":"Again"}],"tr":["Brilla","Otra vez"]}"#
        StubProtocol.answer(200, translated)
        now = start.addingTimeInterval(59)
        let soon = try await store.load(song: song, pairing: paired, session: session, localOnly: true, recheckAfter: 60)
        XCTAssertNil(soon.tr)
        XCTAssertTrue(StubProtocol.requests.isEmpty, "words just fetched aren't asked for again")
        now = start.addingTimeInterval(60)
        let later = try await store.load(song: song, pairing: paired, session: session, localOnly: true, recheckAfter: 60)
        XCTAssertEqual(later.translation(1), "Otra vez")
        XCTAssertEqual(StubProtocol.requests.count, 1)
        StubProtocol.fail(.notConnectedToInternet)
        now = start.addingTimeInterval(600)
        let away = try await store.load(song: song, pairing: paired, session: session, localOnly: true, recheckAfter: 60)
        XCTAssertEqual(away, later, "with String out of reach the kept words still show")
        let unpaired = try await store.load(song: song, pairing: nil, session: session, localOnly: true, recheckAfter: 60)
        XCTAssertEqual(unpaired, later)
    }

    func testARecheckWithoutWordsKeepsTheWordsOnThePhone() async throws {
        let start = Date(timeIntervalSince1970: 1_760_000_000)
        var now = start
        let store = LyricsStore(folder: folder, now: { now })
        let session = StubProtocol.session()
        StubProtocol.answer(200, synced)
        let first = try await store.load(song: song, pairing: paired, session: session, localOnly: true)
        // The PC lost its copy since: it hasn't looked again yet.
        StubProtocol.answer(200, #"{"status":"unsearched","shift":0,"lines":[]}"#)
        now = start.addingTimeInterval(120)
        let again = try await store.load(song: song, pairing: paired, session: session, localOnly: true, recheckAfter: 60)
        XCTAssertEqual(again, first)
        let offline = try await store.load(song: song, pairing: nil, session: session, localOnly: true)
        XCTAssertEqual(offline, first, "the words kept on the phone are still there with String out of reach")
    }

    func testFailedAndLookingRepliesLeaveNoDiskEntry() async throws {
        let store = LyricsStore(folder: folder, now: Date.init)
        let session = StubProtocol.session()
        for status in [0, 502] {
            if status == 0 { StubProtocol.fail(.cannotConnectToHost) } else { StubProtocol.answer(status) }
            do {
                _ = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
                XCTFail("Expected a failed lookup")
            } catch {
                XCTAssertEqual(error as? HubError, status == 0 ? .stringClosed : .unexpected(502))
            }
        }
        StubProtocol.answer(200, #"{"status":"synced","shift":0,"lines":[]}"#)
        do {
            _ = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
            XCTFail("Expected a malformed synced answer to fail")
        } catch {
            XCTAssertEqual(error as? HubError, .unexpected(200))
        }
        StubProtocol.answer(200, #"{"status":"looking"}"#)
        let waiting = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(waiting.status, .looking)
        let cached = await LyricsCache(folder: folder).read(song)
        XCTAssertNil(cached)
        StubProtocol.answer(200, synced)
        let ready = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(ready.status, .synced)
        XCTAssertEqual(StubProtocol.requests.count, 1)
    }

    func testWifiFillCanKeepPlainWordsWithoutSuppressingAnOnlineLookup() async throws {
        let store = LyricsStore(folder: folder, now: Date.init)
        let session = StubProtocol.session()
        StubProtocol.answer(200, #"{"status":"unsearched","shift":0,"lines":[{"t":null,"text":"A verse"}]}"#)
        let fill = try await store.load(song: song, pairing: paired, session: session, localOnly: true, filling: true)
        XCTAssertFalse(try XCTUnwrap(StubProtocol.requests.first).allowsCellularAccess)
        XCTAssertNil(fill.lit(at: 12))
        StubProtocol.fail(.notConnectedToInternet)
        let offline = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(offline.lines, fill.lines)
        StubProtocol.answer(200, synced)
        let found = try await store.load(song: song, pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(found.status, .synced)
        XCTAssertEqual(StubProtocol.requests.count, 1)
    }

    func testLitAndTapMatchThePCTimingIncludingDuplicateAndNegativeTimes() {
        let lines = [SongLyrics.Line(t: 2, text: "One"), .init(t: 4, text: "Two"), .init(t: 4, text: "Three")]
        var words = SongLyrics(status: .synced, lines: lines, shift: 0.5)
        XCTAssertNil(words.lit(at: 2.349))
        XCTAssertEqual(words.lit(at: 2.351), 0)
        XCTAssertEqual(words.lit(at: 4.351), 2)
        XCTAssertEqual(words.seekTime(for: 2), 4.5)
        words.shift = -3
        XCTAssertEqual(words.seekTime(for: 0), 0)
        let plain = SongLyrics(status: .plain, lines: [.init(t: nil, text: "Words")])
        XCTAssertNil(plain.lit(at: 4))
        XCTAssertNil(plain.seekTime(for: 0))
    }

    func testThePCsTranslationShowsUnderItsLineAndOnlyWhenItFits() throws {
        let fits = #"{"status":"synced","shift":0,"lines":[{"t":1,"text":"Glow"},{"t":2,"text":"Oh"},{"t":3,"text":""}],"tr":["Brilla","oh ",null]}"#
        let words = try JSONDecoder().decode(SongLyrics.self, from: Data(fits.utf8))
        XCTAssertEqual(words.translation(0), "Brilla")
        XCTAssertNil(words.translation(1), "a line the translation leaves as it is shows once")
        XCTAssertNil(words.translation(2))
        XCTAssertNil(words.translation(3))
        let again = try JSONDecoder().decode(SongLyrics.self, from: JSONEncoder().encode(words))
        XCTAssertEqual(again, words, "the phone keeps the translation with the words it saved")
        let short = #"{"status":"synced","shift":0,"lines":[{"t":1,"text":"Glow"},{"t":2,"text":"Fade"}],"tr":["Brilla"]}"#
        XCTAssertNil(try JSONDecoder().decode(SongLyrics.self, from: Data(short.utf8)).tr)
        let older = #"{"status":"plain","shift":0,"lines":[{"t":null,"text":"Glow"}]}"#
        XCTAssertNil(try JSONDecoder().decode(SongLyrics.self, from: Data(older.utf8)).translation(0))
    }

    func testFillSkipsCellularAndAdvancesThroughSmallLocalOnlyBatches() async throws {
        let session = StubProtocol.session()
        let ids = (0..<6).map { "song-\($0)" }
        StubProtocol.answer(200, #"{"status":"unsearched","shift":0,"lines":[]}"#)
        let cellular = LyricsStore(folder: folder, now: Date.init, onWifi: { false })
        await cellular.fill(songs: ids, pairing: paired, session: session)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        let wifi = LyricsStore(folder: folder, now: Date.init, onWifi: { true })
        await wifi.fill(songs: ids, pairing: paired, session: session)
        XCTAssertEqual(StubProtocol.requests.count, 4)
        await wifi.fill(songs: ids, pairing: paired, session: session)
        let asked = try StubProtocol.requests.map { request in
            XCTAssertFalse(request.allowsCellularAccess)
            let ask = try XCTUnwrap(try JSONSerialization.jsonObject(with: StubProtocol.body(of: request)) as? [String: Any])
            XCTAssertEqual(ask["localOnly"] as? Bool, true)
            return try XCTUnwrap(ask["song"] as? String)
        }
        XCTAssertEqual(asked, ids)
        StubProtocol.answer(200, synced)
        let shown = try await wifi.load(song: ids[0], pairing: paired, session: session, localOnly: false)
        XCTAssertEqual(shown.status, .synced, "A prefetch miss still allows a lookup when the listener opens Lyrics")
    }
}
