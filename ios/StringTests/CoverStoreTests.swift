import Observation
@testable import StringPhone
import XCTest

/// A solid rust-coloured 12 × 8 PNG, small enough to compare the downloaded bytes and decoded sizes.
let coverTestPNG = Data(base64Encoded:
    "iVBORw0KGgoAAAANSUhEUgAAAAwAAAAICAIAAABChommAAAAEUlEQVR4nGO45KZMEDGMKgIAkUR2Ifj4pa8AAAAASUVORK5CYII=")!

private func item(_ name: String, in request: URLRequest) -> String? {
    let parts = request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false) }
    return parts?.queryItems?.first { $0.name == name }?.value
}

private func metadata(song: String, cover: String?) -> Data {
    var fields = ["id": song]
    fields["coverArt"] = cover
    return try! JSONSerialization.data(withJSONObject: ["subsonic-response": ["status": "ok", "song": fields]])
}

@MainActor
final class CoverStoreTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "covers-\(UUID().uuidString)")
    private let day: TimeInterval = 86400

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private func library(_ ids: [String?] = ["n1"]) -> Library {
        let songs = ids.enumerated().map { index, id in
            Song(id: "s\(index)", title: "", artist: "", album: "", albumKey: "album/1", artistKey: "artist",
                 duration: 1, number: index + 1, disc: 1, year: 0, navidrome: id)
        }
        let keys = songs.map(\.id)
        return Library(songs: songs, albums: [Album(key: "album/1", name: "", artist: "", year: 0, songs: keys)],
                       artists: [Artist(key: "artist", name: "", songs: keys)], liked: [], playlists: [],
                       tint: .ember, art: .tinted)
    }

    private func client() throws -> NavidromeClient {
        try NavidromeClient(login: NavidromeLogin(address: "https://music.invalid", user: "test", password: "test"),
                            session: StubProtocol.session())
    }

    /// The first linked song can lack art. Send getCoverArt the opaque ID of the song that has it.
    private func serveCover(headers: [String: String] = [:], bytes: Data = coverTestPNG) {
        StubProtocol.answer { request in
            let id = item("id", in: request) ?? ""
            switch request.url?.lastPathComponent {
            case "getSong":
                return (200, ["Content-Type": "application/json"], metadata(song: id, cover: id == "n1" ? "al-7_hash" : nil))
            case "getCoverArt" where id == "al-7_hash":
                return (200, headers.merging(["Content-Type": "image/png"]) { first, _ in first }, bytes)
            default:
                throw URLError(.badServerResponse)
            }
        }
    }

    func test_albumAndArtistUseOneFileAndReopenOffline() async throws {
        let store = CoverStore(folder: folder)
        let list = library([nil, "n0", "n1"])
        await store.follow(list, active: true, wifi: false, client: nil)
        let (updates, observer) = AsyncStream<Void>.makeStream()
        withObservationTracking {
            XCTAssertNil(store.file(seed: "artist"))
        } onChange: {
            observer.yield(())
        }
        serveCover()
        await store.follow(list, active: true, wifi: true, client: try client())
        observer.finish()
        var observed = false
        for await _ in updates { observed = true }
        XCTAssertTrue(observed, "An artist card already on screen is notified when its first cover arrives")
        let file = try XCTUnwrap(store.file(seed: "album/1"))
        XCTAssertEqual(try Data(contentsOf: file), coverTestPNG)
        XCTAssertEqual(store.file(seed: "artist"), file)
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [file.lastPathComponent])
        let asks = StubProtocol.requests
        XCTAssertEqual(asks.compactMap { item("id", in: $0) }, ["n0", "n1", "al-7_hash"])
        XCTAssertEqual(asks.last.flatMap { item("size", in: $0) }, "600")
        XCTAssertTrue(asks.allSatisfy { item("t", in: $0)?.count == 32 && item("s", in: $0) != nil })

        let reopened = CoverStore(folder: folder)
        await reopened.follow(list, active: true, wifi: false, client: nil)
        XCTAssertEqual(reopened.file(seed: "album/1"), file)
        XCTAssertEqual(reopened.file(seed: "artist"), file)
        await reopened.follow(list, active: true, wifi: true, client: try client())
        XCTAssertEqual(StubProtocol.requests.count, 3)
    }

    func test_confirmedAbsenceSurvivesRestartAndExpiresAfterThirtyDays() async throws {
        let start = Date(timeIntervalSince1970: 1000)
        StubProtocol.answer { _ in (200, [:], metadata(song: "n1", cover: nil)) }
        let store = CoverStore(folder: folder)
        let client = try client()
        await store.follow(library(), active: true, wifi: true, client: client, now: start)
        XCTAssertNil(store.file(seed: "album/1"))
        XCTAssertEqual(StubProtocol.requests.compactMap { $0.url?.lastPathComponent }, ["getSong"])
        let reopened = CoverStore(folder: folder)
        serveCover()
        await reopened.follow(library(), active: true, wifi: true, client: client, now: start + 30 * day - 1)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        await reopened.follow(library(), active: true, wifi: true, client: client, now: start + 30 * day)
        XCTAssertNotNil(reopened.file(seed: "album/1"))
        XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path).count, 1)
    }

    func test_onlyACompleteCatalogPrunesOrphanCoversAndMissMarkers() async throws {
        let fm = FileManager.default
        let store = CoverStore(folder: folder)
        serveCover()
        await store.follow(library(), active: true, wifi: true, client: try client())
        let file = try XCTUnwrap(store.file(seed: "album/1"))
        let marker = file.appendingPathExtension("missing")
        try Data([0]).write(to: marker)
        let other = folder.appending(path: "unrelated")
        try Data([0]).write(to: other)
        var empty = Library.empty
        await store.follow(empty, active: true, wifi: false, client: nil)
        XCTAssertTrue(fm.fileExists(atPath: file.path))
        empty.confirmedComplete = true
        await store.follow(empty, active: true, wifi: false, client: nil)
        XCTAssertFalse(fm.fileExists(atPath: file.path))
        XCTAssertFalse(fm.fileExists(atPath: marker.path))
        XCTAssertTrue(fm.fileExists(atPath: other.path))
    }

    func test_noRequestsOnMobileDataOrInBackground() async throws {
        serveCover()
        let store = CoverStore(folder: folder)
        let client = try client()
        await store.follow(library(), active: true, wifi: false, client: client)
        await store.follow(library(), active: false, wifi: true, client: client)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        let wifi = NavidromeClient.session(wifiOnly: true)
        defer { wifi.invalidateAndCancel() }
        XCTAssertFalse(wifi.configuration.allowsCellularAccess)
        XCTAssertFalse(wifi.configuration.allowsExpensiveNetworkAccess)
        XCTAssertFalse(wifi.configuration.allowsConstrainedNetworkAccess)
    }

    func test_failedOrMalformedAsksAreRetriedAtTheNextSync() async throws {
        let store = CoverStore(folder: folder)
        let client = try client()
        StubProtocol.fail(.timedOut)
        await store.follow(library(), active: true, wifi: true, client: client)
        StubProtocol.answer(200, #"{"subsonic-response":{"status":"ok"}}"#)
        await store.follow(library(), active: true, wifi: true, client: client)
        XCTAssertEqual(StubProtocol.requests.count, 1)
        serveCover(bytes: Data("invalid image".utf8))
        await store.follow(library(), active: true, wifi: true, client: client)
        XCTAssertNil(store.file(seed: "album/1"))
        serveCover(headers: ["Cache-Control": "private, no-store"])
        await store.follow(library(), active: true, wifi: true, client: client)
        XCTAssertNil(store.file(seed: "album/1"))
        XCTAssertEqual(StubProtocol.requests.count, 2)
        serveCover()
        await store.follow(library(), active: true, wifi: true, client: client)
        XCTAssertNotNil(store.file(seed: "album/1"))
    }

    func test_cancellingDuringMetadataStopsTheArtworkRequestAndAllowsRetry() async throws {
        let store = CoverStore(folder: folder)
        let client = try client()
        let list = library()
        let pass = Task { await store.follow(list, active: true, wifi: true, client: client) }
        StubProtocol.answer { _ in
            pass.cancel()
            return (200, [:], metadata(song: "n1", cover: "al-7_hash"))
        }
        await pass.value
        XCTAssertEqual(StubProtocol.requests.compactMap { $0.url?.lastPathComponent }, ["getSong"])
        XCTAssertNil(store.file(seed: "album/1"))
        serveCover()
        await store.follow(list, active: true, wifi: true, client: client)
        XCTAssertNotNil(store.file(seed: "album/1"))
    }
}
