@testable import StringPhone
import XCTest

/// Leaves the response open until URLSession cancels the request.
private final class PendingSongProtocol: URLProtocol, @unchecked Sendable {
    static let started = Notification.Name("PendingSongProtocol.started")
    static let stopped = Notification.Name("PendingSongProtocol.stopped")

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() { NotificationCenter.default.post(name: Self.started, object: nil) }
    override func stopLoading() { NotificationCenter.default.post(name: Self.stopped, object: nil) }
}

/// A slow fill: the song asked for ("asked") is answered at once, every other one is held until `release()`, and a held
/// request URLSession stops before its answer is noted.
private final class SlowFillProtocol: URLProtocol, @unchecked Sendable {
    private static let lock = NSLock()
    nonisolated(unsafe) private static var released = false
    nonisolated(unsafe) private static var startedIDs: [String] = []
    nonisolated(unsafe) private static var stoppedIDs: [String] = []
    nonisolated(unsafe) static var tone = Data()
    private var answered = false

    static var started: [String] { lock.withLock { startedIDs } }
    static var stopped: [String] { lock.withLock { stoppedIDs } }
    static func reset() { lock.withLock { (released, startedIDs, stoppedIDs) = (false, [], []) } }
    static func release() { lock.withLock { released = true } }

    private var id: String {
        URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "id" }?.value
            ?? ""
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
    override func startLoading() {
        let id = self.id
        let answer = Self.lock.withLock {
            Self.startedIDs.append(id)
            return Self.released || id == "asked"
        }
        guard answer else { return }
        Self.lock.withLock { answered = true }
        let response = HTTPURLResponse(
            url: request.url!, statusCode: 200, httpVersion: "HTTP/1.1", headerFields: ["Content-Type": "audio/flac"])!
        client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
        client?.urlProtocol(self, didLoad: Self.tone)
        client?.urlProtocolDidFinishLoading(self)
    }
    override func stopLoading() {
        let id = self.id
        Self.lock.withLock { if !answered { Self.stoppedIDs.append(id) } }
    }
}

/// Songs coming down from Navidrome a few at a time: each one kept as it lands, a refusal or a silent PC pausing the
/// rest with the reason in plain words, and a song Navidrome lacks skipped without stopping the others.
@MainActor
final class DownloaderTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "fill-\(UUID().uuidString)")
    private let login = NavidromeLogin(address: "100.64.0.1:4533", user: "ana", password: "sesame")
    nonisolated private static let refused =
        #"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#
    nonisolated private static let notFound =
        #"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Song not found"}}}"#

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private func client() throws -> NavidromeClient {
        try NavidromeClient(login: login, session: StubProtocol.session())
    }

    private func plan(_ ids: [String]) -> DownloadPlan {
        DownloadPlan(songs: ids.map { ("song-\($0)", $0) }, complete: true, kept: [])
    }

    /// Answers each download by the song's Navidrome id: a sound, Subsonic's JSON refusal, or a failed connection.
    private func answer(_ reply: @escaping @Sendable (String) -> String?) {
        StubProtocol.answer { request in
            let id = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems?
                .first { $0.name == "id" }?.value ?? ""
            guard let body = reply(id) else {
                throw URLError(.cannotConnectToHost)
            }
            let json = body.hasPrefix("{")
            let data = json ? Data(body.utf8) : try StubProtocol.tone()
            return (200, ["Content-Type": json ? "application/json" : "audio/flac"], data)
        }
    }

    private func asked() -> [String] {
        StubProtocol.requests.compactMap {
            URLComponents(url: $0.url!, resolvingAgainstBaseURL: false)?.queryItems?.first { $0.name == "id" }?.value
        }
    }

    func test_songsLandOnThePhone() async throws {
        answer { _ in "fLaC made-up sound" }
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store)
        await downloader.run(plan(["n1", "n2", "n3", "n4", "n5", "n6"]), client: try client())
        XCTAssertEqual(store.kept, ["n1", "n2", "n3", "n4", "n5", "n6"])
        XCTAssertEqual(downloader.state, .finished(skipped: 0))
        XCTAssertNil(downloader.state.line)
    }

    func test_skippingTheLastWaiterStopsTheNetworkRequestAndAllowsReplay() async throws {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [PendingSongProtocol.self]
        let session = URLSession(configuration: config)
        let hanging = try NavidromeClient(login: login, session: session)
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store)
        let item = try XCTUnwrap(plan(["n1"]).fetch.first)
        let started = expectation(forNotification: PendingSongProtocol.started, object: nil)
        let stopped = expectation(forNotification: PendingSongProtocol.stopped, object: nil)
        let tap = Task { await downloader.fetch(item, with: hanging) }
        let start = await XCTWaiter.fulfillment(of: [started], timeout: 3)
        XCTAssertEqual(start, .completed)
        tap.cancel()
        let stop = await XCTWaiter.fulfillment(of: [stopped], timeout: 3)
        XCTAssertEqual(stop, .completed, "skipping the song must stop URLSession before it receives any audio")
        session.invalidateAndCancel()
        let cancelled = await tap.value
        XCTAssertEqual(cancelled, .cancelled)
        XCTAssertTrue(store.kept.isEmpty)

        answer { _ in "audio" }
        let replay = await downloader.fetch(item, with: try client())
        XCTAssertNil(replay)
        XCTAssertEqual(store.kept, ["n1"])
    }

    func test_skippingPlaybackLeavesTheBulkWaiterDownloading() async throws {
        let release = DispatchSemaphore(value: 0)
        let tone = try StubProtocol.tone()
        StubProtocol.answer { _ in
            guard release.wait(timeout: .now() + 5) == .success else { throw URLError(.timedOut) }
            return (200, ["Content-Type": "audio/flac"], tone)
        }
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store)
        let client = try client()
        let plan = plan(["n1"])
        let bulk = Task { await downloader.run(plan, client: client) }
        for _ in 0..<200 where StubProtocol.requests.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        let joined = expectation(description: "playback asks for the same file")
        let left = expectation(description: "the skipped caller returns while the fill is still waiting")
        let tap = Task {
            joined.fulfill()
            let result = await downloader.fetch(plan.fetch[0], with: client)
            XCTAssertEqual(result, .cancelled)
            left.fulfill()
        }
        _ = await XCTWaiter.fulfillment(of: [joined], timeout: 2)
        tap.cancel()
        let skipped = await XCTWaiter.fulfillment(of: [left], timeout: 2)
        XCTAssertEqual(skipped, .completed)
        release.signal()
        await tap.value
        await bulk.value
        XCTAssertEqual(store.kept, ["n1"])
        XCTAssertEqual(StubProtocol.requests.count, 1)
    }

    /// A song someone is waiting to hear doesn't share the connection with the fill: the fill's songs stop, wait for
    /// it, and then come down as before.
    func test_aSongAskedForGoesBeforeTheFill() async throws {
        SlowFillProtocol.reset()
        SlowFillProtocol.tone = try StubProtocol.tone()
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [SlowFillProtocol.self]
        let session = URLSession(configuration: config)
        defer { session.invalidateAndCancel() }
        let client = try NavidromeClient(login: login, session: session)
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store, window: 2)
        let bulk = Task { await downloader.run(plan(["n1", "n2", "n3"]), client: client) }
        for _ in 0..<300 where SlowFillProtocol.started.count < 2 { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(Set(SlowFillProtocol.started), ["n1", "n2"])

        let asked = DownloadPlan.Fetch(song: "song-asked", navidrome: "asked", revision: nil)
        let result = await downloader.fetch(asked, with: client, asked: true)
        XCTAssertNil(result)
        XCTAssertEqual(store.kept, ["asked"])
        XCTAssertEqual(SlowFillProtocol.started.last, "asked", "nothing new started while it came")

        SlowFillProtocol.release()
        await bulk.value
        XCTAssertEqual(Set(SlowFillProtocol.stopped), ["n1", "n2"], "the fill made way")
        XCTAssertEqual(store.kept, ["asked", "n1", "n2", "n3"])
        XCTAssertEqual(downloader.state, .finished(skipped: 0))
    }

    func test_aRefusedLoginPausesAndKeepsWhatArrived() async throws {
        answer { $0 == "n2" ? Self.refused : "fLaC made-up sound" }
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store, window: 1)
        await downloader.run(plan(["n1", "n2", "n3"]), client: try client())
        XCTAssertEqual(store.kept, ["n1"])
        XCTAssertEqual(downloader.state, .paused(.refused, done: 1, of: 3))
        XCTAssertEqual(
            downloader.state.line, "Navidrome didn't take that user and password. 1 of 3 songs on this phone.")
        XCTAssertEqual(asked(), ["n1", "n2"], "nothing more is asked once Navidrome says no")
    }

    func test_thePCGoingQuietPausesAndKeepsWhatArrived() async throws {
        answer { $0 == "n3" ? nil : "fLaC made-up sound" }
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store, window: 1)
        await downloader.run(plan(["n1", "n2", "n3", "n4"]), client: try client())
        XCTAssertEqual(store.kept, ["n1", "n2"])
        XCTAssertEqual(downloader.state, .paused(.notAnswering, done: 2, of: 4))
        XCTAssertEqual(asked(), ["n1", "n2", "n3"])
    }

    func test_aSongNavidromeLacksIsSkipped() async throws {
        answer { $0 == "n2" ? Self.notFound : "fLaC made-up sound" }
        let store = SongStore(folder: folder)
        let downloader = Downloader(store: store, window: 1)
        await downloader.run(plan(["n1", "n2", "n3"]), client: try client())
        XCTAssertEqual(store.kept, ["n1", "n3"])
        XCTAssertEqual(downloader.state, .finished(skipped: 1))
        XCTAssertEqual(downloader.state.line, "Navidrome couldn't send 1 song.")
    }

    func test_progressInPlainWords() {
        XCTAssertEqual(FillState.fetching(done: 120, of: 2622).line, "Getting your songs onto this phone: 120 of 2622.")
        XCTAssertEqual(
            FillState.paused(.needsWiFi, done: 0, of: 2622).line,
            "Waiting for Wi-Fi to bring your songs over. 0 of 2622 songs on this phone.")
        XCTAssertNil(FillState.idle.line)
    }
}
