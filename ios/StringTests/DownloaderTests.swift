@testable import StringPhone
import XCTest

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
