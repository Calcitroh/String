@testable import StringPhone
import XCTest

@MainActor
final class LibraryStoreTests: XCTestCase {
    private var folder: URL!
    private let paired = Pairing(host: "100.101.102.103", port: 47533, token: "tok", phone: "ph1")
    private let first = Date(timeIntervalSince1970: 1_764_900_000)
    private let later = Date(timeIntervalSince1970: 1_764_900_600)

    override func setUp() {
        super.setUp()
        folder = FileManager.default.temporaryDirectory.appending(path: "store-\(UUID().uuidString)")
    }

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private func store(_ pairing: Pairing?, now: @escaping () -> Date) -> LibraryStore {
        LibraryStore(
            pairings: MemoryPairingStore(pairing), cache: SnapshotCache(folder: folder),
            session: StubProtocol.session(), now: now)
    }

    private func answerWithTheFixture() throws {
        let body = try SnapshotTests.fixture()
        StubProtocol.answer { _ in (200, ["ETag": #""v1""#], body) }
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
        XCTAssertEqual(s.pairing, paired)
        XCTAssertEqual(s.library?.songs.count, 8)
        XCTAssertEqual(s.status, .synced(first))
        XCTAssertEqual(SnapshotCache(folder: folder).load()?.etag, #""v1""#)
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

    func test_unpairForgetsThePairingOnly() async throws {
        try answerWithTheFixture()
        let s = store(paired) { self.first }
        await s.sync()
        s.unpair()
        XCTAssertNil(s.pairing)
        XCTAssertEqual(s.status, .notPaired)
        XCTAssertEqual(s.library?.songs.count, 8)
    }
}
