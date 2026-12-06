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
        let restarted = sync(SongStore(folder: folder), login: login)
        await restarted.follow(songs: [], complete: true)
        XCTAssertNil(restarted.askingToRemove, "Keep survives a restart")
        XCTAssertEqual(restarted.store.kept.count, 21)
        await restarted.follow(songs: [("returned", "n1")], complete: true)
        XCTAssertEqual(restarted.store.kept.count, 21, "The other twenty are still protected")
        await restarted.follow(songs: [], complete: true)
        XCTAssertEqual(restarted.store.kept.count, 20)
        XCTAssertFalse(restarted.store.kept.contains("n1"), "A returning file retires its old Keep decision")
    }

    func test_twentyGoneGoQuietly() async throws {
        let store = try store(holding: (1...20).map { "n\($0)" })
        let songs = sync(store, login: login)
        await songs.follow(songs: [], complete: true)
        XCTAssertNil(songs.askingToRemove)
        XCTAssertEqual(store.kept, [])
    }

    func test_remappedSongPlaysOfflineUntilItsReplacementLands() async throws {
        let store = try store(holding: [])
        let sync = sync(store, login: login)
        let tone = try StubProtocol.tone()
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], tone) }
        await sync.follow(songs: [("track", "old")], complete: true)
        let old = try XCTUnwrap(store.file(navidrome: "old"))

        StubProtocol.fail(.cannotConnectToHost)
        await sync.follow(songs: [("track", "new")], complete: true)
        XCTAssertEqual(store.file(navidrome: "new"), old, "the player's lookup still opens the saved song")
        XCTAssertEqual(try Data(contentsOf: old), tone)
        XCTAssertEqual(sync.storage(songs: [("track", "new")]).onPhone, 1)

        let reopened = self.sync(SongStore(folder: folder), login: nil)
        XCTAssertEqual(reopened.store.file(navidrome: "new"), old, "the player can open it before sync runs")
        let song = Song(id: "track", title: "", artist: "", album: "", albumKey: "", artistKey: "",
                        duration: 1, number: 1, disc: 1, year: 0, navidrome: "new")
        let result = await reopened.fetchNow(song)
        XCTAssertEqual(result, .ready, "a tap also works before the first sync after restart")
        XCTAssertEqual(reopened.store.file(navidrome: "new"), old)

        let replacement = try StubProtocol.tone("mp3")
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/mpeg"], replacement) }
        await sync.follow(songs: [("track", "new")], complete: true)
        let new = try XCTUnwrap(SongStore(folder: folder).file(navidrome: "new"))
        XCTAssertEqual(try Data(contentsOf: new), replacement)
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
    }

    func test_remappedSongIsExcludedFromTheRemovalQuestionAndKeep() async throws {
        let removed = (1...21).map { "gone-\($0)" }
        let store = try store(holding: removed)
        let sync = sync(store, login: login)
        let tone = try StubProtocol.tone()
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], tone) }
        await sync.follow(songs: [("track", "old")], complete: false)
        let old = try XCTUnwrap(store.file(navidrome: "old"))
        StubProtocol.answer(404)
        await sync.follow(songs: [("track", "new")], complete: true)
        XCTAssertEqual(sync.askingToRemove, removed.sorted())
        sync.keepAsked()
        XCTAssertEqual(store.file(navidrome: "new"), old)
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], tone) }
        await sync.follow(songs: [("track", "new")], complete: true)
        XCTAssertEqual(store.kept, Set(removed + ["new"]))
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
        XCTAssertNil(sync.askingToRemove)
    }

    func test_sharedFileStaysUntilBothRemappedSongsHaveReplacements() async throws {
        let store = try store(holding: [])
        let initial = sync(store, login: login)
        let tone = try StubProtocol.tone()
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], tone) }
        await initial.follow(songs: [("a", "shared"), ("b", "shared")], complete: true)
        let old = try XCTUnwrap(store.file(navidrome: "shared"))

        let reopened = SongStore(folder: folder)
        let songs = sync(reopened, login: login)
        let remapped: [(id: String, navidrome: String?)] = [("a", "new-a"), ("b", "new-b")]
        StubProtocol.answer { request in
            let query = URLComponents(url: request.url!, resolvingAgainstBaseURL: false)?.queryItems
            if query?.contains(URLQueryItem(name: "id", value: "new-b")) == true { throw URLError(.timedOut) }
            return (200, ["Content-Type": "audio/flac"], tone)
        }
        await songs.follow(songs: remapped, complete: true)
        XCTAssertEqual(reopened.kept, ["shared", "new-a"])
        XCTAssertEqual(reopened.file(navidrome: "new-b"), old)
        XCTAssertEqual(songs.storage(songs: remapped).onPhone, 2)
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], tone) }
        await songs.follow(songs: remapped, complete: true)
        XCTAssertEqual(reopened.kept, ["new-a", "new-b"])
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
    }

    /// Before each profile had a folder of its own, the songs lived in the songs folder itself. The first profile
    /// opened takes them in, with the songs kept on purpose, so the phone neither fetches them all again nor keeps
    /// them twice; another profile starts empty.
    func test_songsKeptBeforeProfilesMoveIntoTheFirstProfile() async throws {
        let root = try store(holding: ["n1", "n2"])
        let names = root.files.mapValues(\.file)
        let defaults = UserDefaults(suiteName: suite)!
        defaults.set(["n2"], forKey: "songs.keep")
        let songs = sync(root, login: login)
        songs.select("pc-a")
        XCTAssertEqual(songs.store.kept, ["n1", "n2"])
        XCTAssertNotEqual(songs.store.folder.standardizedFileURL, folder.standardizedFileURL)
        let fm = FileManager.default
        for (id, name) in names {
            XCTAssertTrue(fm.fileExists(atPath: songs.store.folder.appending(path: name).path), "\(id) moved in")
            XCTAssertFalse(fm.fileExists(atPath: folder.appending(path: name).path), "\(id) not left behind")
        }
        XCTAssertFalse(fm.fileExists(atPath: folder.appending(path: "songs.json").path), "the old list goes")
        XCTAssertNil(defaults.stringArray(forKey: "songs.keep"))
        XCTAssertEqual(defaults.stringArray(forKey: "songs.keep.\(SnapshotCache.folderName(for: "pc-a"))"), ["n2"])

        songs.select("pc-b")
        XCTAssertEqual(songs.store.kept, [])
        songs.select("pc-a")
        XCTAssertEqual(songs.store.kept, ["n1", "n2"])
    }

    /// A song the profile already fetched again keeps that copy, and the old one is deleted, not kept twice.
    func test_aSongFetchedAgainKeepsTheNewCopyAndTheOldOneGoes() async throws {
        let root = try store(holding: ["n1", "n2"])
        let oldName = try XCTUnwrap(root.files["n1"]).file
        let profile = SongStore(folder: folder.appending(path: "profiles/\(SnapshotCache.folderName(for: "pc-a"))"))
        let incoming = profile.incoming(navidrome: "n1")
        try FileManager.default.createDirectory(
            at: incoming.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("fLaC fetched again".utf8).write(to: incoming)
        try profile.keep(navidrome: "n1", from: incoming)
        let freshName = try XCTUnwrap(profile.files["n1"]).file
        let songs = sync(root, login: login)
        songs.select("pc-a")
        XCTAssertEqual(songs.store.kept, ["n1", "n2"])
        XCTAssertEqual(songs.store.files["n1"]?.file, freshName)
        XCTAssertFalse(FileManager.default.fileExists(atPath: folder.appending(path: oldName).path))
    }

    func test_withoutALoginNothingIsFetched() async throws {
        let store = try store(holding: [])
        let songs = sync(store, login: nil)
        await songs.follow(songs: [("s1", "n1")], complete: true)
        XCTAssertTrue(StubProtocol.requests.isEmpty)
        XCTAssertEqual(songs.line, "Add your Navidrome login in Settings to bring your songs over.")
    }

    func test_theFirstFillIsOnWiFiOnly() async throws {
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], try StubProtocol.tone()) }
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

    func test_skipsAndAnIncompleteInventoryKeepTheAutomaticFillOnWiFi() async throws {
        let store = try store(holding: [])
        let asked = WifiAsked()
        let songs = sync(store, login: login, wifiOnly: asked)
        StubProtocol.answer(404)
        await songs.follow(songs: [("a", "n1")], complete: true)
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], try StubProtocol.tone()) }
        await songs.follow(songs: [("a", "n1")], complete: false)
        await songs.follow(songs: [("a", "n1"), ("b", "n2")], complete: true)
        XCTAssertEqual(asked.asked, [true, true, true])
        await songs.follow(songs: [("a", "n1"), ("b", "n2"), ("c", "n3")], complete: true)
        XCTAssertEqual(asked.asked.last, false)
    }

    func test_playbackJoinsTheBulkTransferAndANewerInventoryRunsAfterIt() async throws {
        let store = try store(holding: [])
        let sync = sync(store, login: login)
        let release = DispatchSemaphore(value: 0)
        let tone = try StubProtocol.tone()
        StubProtocol.answer { req in
            if URLComponents(url: req.url!, resolvingAgainstBaseURL: false)?.queryItems?.contains(
                URLQueryItem(name: "id", value: "n1")) == true {
                guard release.wait(timeout: .now() + 4) == .success else { throw URLError(.timedOut) }
            }
            return (200, ["Content-Type": "audio/flac"], tone)
        }
        let bulk = Task { await sync.follow(songs: [("a", "n1")], complete: false) }
        for _ in 0..<100 where StubProtocol.requests.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        let song = Song(id: "a", title: "", artist: "", album: "", albumKey: "", artistKey: "",
                        duration: 1, number: 1, disc: 1, year: 0, navidrome: "n1")
        let tap = Task { await sync.fetchNow(song) }
        await Task.yield()
        await sync.follow(songs: [("a", "n1"), ("b", "n2")], complete: true)
        release.signal()
        let result = await tap.value
        await bulk.value
        XCTAssertEqual(result, .ready)
        XCTAssertEqual(store.kept, ["n1", "n2"])
        XCTAssertEqual(StubProtocol.requests.count, 2)
    }

    /// A song asked to play that isn't on the phone comes first, whole, on any network.
    func test_aSongAskedForComesNow() async throws {
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/flac"], try StubProtocol.tone()) }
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
