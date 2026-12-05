@testable import StringPhone
import XCTest

/// Keeping the phone's copy in step with each library String sends: more than 20 songs gone waits for a yes, the
/// first fill asks for Wi-Fi only, and without a Navidrome login nothing is fetched and Home says what's missing.
@MainActor
final class SongSyncTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "sync-\(UUID().uuidString)")
    private let suite = "songsync-\(UUID().uuidString)"
    private let login = NavidromeLogin(address: "100.64.0.1:4533", user: "ana", password: "sesame")

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        UserDefaults().removePersistentDomain(forName: suite)
        super.tearDown()
    }

    private func store(holding ids: [String]) throws -> SongStore {
        let store = SongStore(folder: folder)
        for id in ids {
            let file = store.incoming(navidrome: id)
            try FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try Data("fLaC made-up sound".utf8).write(to: file)
            try store.keep(navidrome: id, from: file)
        }
        return store
    }

    private func sync(_ store: SongStore, login: NavidromeLogin?, wifiOnly: WifiAsked = WifiAsked()) -> SongSync {
        SongSync(
            store: store, downloader: Downloader(store: store), login: { login },
            session: { wifi in
                wifiOnly.asked.append(wifi)
                return StubProtocol.session()
            }, defaults: UserDefaults(suiteName: suite)!)
    }

    final class WifiAsked {
        var asked: [Bool] = []
    }

    func test_twentyOneSongsGoneAsksFirst() async throws {
        let ids = (1...21).map { "n\($0)" }
        let store = try store(holding: ids)
        let songs = sync(store, login: login)
        await songs.follow(songs: [], complete: true)
        XCTAssertEqual(songs.askingToRemove?.count, 21)
        XCTAssertEqual(store.kept.count, 21, "nothing goes before the yes")
        XCTAssertEqual(songs.question, "String on your PC no longer has 21 songs. Remove them from this phone?")
        songs.removeAsked()
        XCTAssertEqual(store.kept, [])
        XCTAssertNil(songs.askingToRemove)
    }

    func test_keepingThemAsksAgainOnlyWhenMoreGo() async throws {
        let store = try store(holding: (1...21).map { "n\($0)" })
        let songs = sync(store, login: login)
        await songs.follow(songs: [], complete: true)
        songs.keepAsked()
        XCTAssertNil(songs.askingToRemove)
        await songs.follow(songs: [], complete: true)
        XCTAssertNil(songs.askingToRemove, "the same songs aren't asked about twice")
        XCTAssertEqual(store.kept.count, 21)
    }

    func test_twentyGoneGoQuietly() async throws {
        let store = try store(holding: (1...20).map { "n\($0)" })
        let songs = sync(store, login: login)
        await songs.follow(songs: [], complete: true)
        XCTAssertNil(songs.askingToRemove)
        XCTAssertEqual(store.kept, [])
    }

    func test_withoutALoginNothingIsFetched() async throws {
        let store = try store(holding: [])
        let songs = sync(store, login: nil)
        await songs.follow(songs: [("s1", "n1")], complete: true)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        XCTAssertEqual(songs.line, "Add your Navidrome login in Settings to bring your songs over.")
    }

    func test_theFirstFillIsOnWiFiOnly() async throws {
        StubProtocol.answer(200, "fLaC made-up sound", headers: ["Content-Type": "audio/flac"])
        let store = try store(holding: [])
        let asked = WifiAsked()
        let songs = sync(store, login: login, wifiOnly: asked)
        await songs.follow(songs: [("s1", "n1")], complete: true)
        XCTAssertEqual(store.kept, ["n1"])
        await songs.follow(songs: [("s1", "n1"), ("s2", "n2")], complete: true)
        XCTAssertEqual(store.kept, ["n1", "n2"])
        XCTAssertEqual(asked.asked, [true, false], "once the first fill is done, new songs come on any network")
        XCTAssertNil(songs.line)
    }

    /// A song asked to play that isn't on the phone comes first, whole, on any network.
    func test_aSongAskedForComesNow() async throws {
        StubProtocol.answer(200, "fLaC made-up sound", headers: ["Content-Type": "audio/flac"])
        let store = try store(holding: [])
        let asked = WifiAsked()
        let songs = sync(store, login: login, wifiOnly: asked)
        let song = Song(
            id: "s9", title: "Lantern", artist: "ash", album: "A", albumKey: "A", artistKey: "ash", duration: 1,
            number: 1, disc: 1, year: 2020, navidrome: "n9")
        let arrived = await songs.fetchNow(song)
        XCTAssertEqual(arrived, .ready)
        XCTAssertNotNil(store.file(navidrome: "n9"))
        XCTAssertEqual(asked.asked, [false])
        let elsewhere = Song(
            id: "s8", title: "Ember", artist: "ash", album: "A", albumKey: "A", artistKey: "ash", duration: 1,
            number: 1, disc: 1, year: 2020)
        let missing = await songs.fetchNow(elsewhere)
        XCTAssertEqual(missing, .missing, "a song Navidrome doesn't have can't come, and the next one still may")
    }

    /// Without a Navidrome login nothing can come: the player stops trying for the rest of the list.
    func test_noLoginSaysSo() async throws {
        let songs = sync(try store(holding: []), login: nil)
        let song = Song(
            id: "s9", title: "Lantern", artist: "ash", album: "A", albumKey: "A", artistKey: "ash", duration: 1,
            number: 1, disc: 1, year: 2020, navidrome: "n9")
        let result = await songs.fetchNow(song)
        XCTAssertEqual(result, .noLogin)
    }

    /// Navidrome saying it hasn't got the file is that one song missing, not the PC away.
    func test_aFileNavidromeLacksIsMissingNotAFailure() async throws {
        StubProtocol.answer(404, "")
        let songs = sync(try store(holding: []), login: login, wifiOnly: WifiAsked())
        let song = Song(
            id: "s9", title: "Lantern", artist: "ash", album: "A", albumKey: "A", artistKey: "ash", duration: 1,
            number: 1, disc: 1, year: 2020, navidrome: "n9")
        let result = await songs.fetchNow(song)
        XCTAssertEqual(result, .missing)
    }

    /// Settings: how many of the library's songs are on the phone, and their space.
    func test_storageCountsTheLibrarysSongs() async throws {
        let store = try store(holding: ["n1", "gone"])
        let songs = sync(store, login: nil)
        let storage = songs.storage(songs: [("s1", "n1"), ("s2", "n1"), ("s3", "n3"), ("s4", nil)])
        XCTAssertEqual(storage.onPhone, 2)
        XCTAssertEqual(storage.total, 4)
        XCTAssertEqual(storage.bytes, 36)
    }
}
