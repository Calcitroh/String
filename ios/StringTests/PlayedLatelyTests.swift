@testable import StringPhone
import XCTest

/// What the phone played lately: Home's "Played lately" albums and the queue's Recent list.
final class PlayedLatelyTests: XCTestCase {
    private let library: Library = {
        func song(_ id: String, _ album: String) -> Song {
            Song(id: id, title: id, artist: "", album: album, albumKey: album, artistKey: "a", duration: 60, number: 1,
                 disc: 1, year: 0)
        }
        let songs = [song("s1", "A"), song("s2", "A"), song("s3", "B"), song("s4", "C")]
        return Library(
            songs: songs,
            albums: [
                Album(key: "A", name: "A", artist: "", year: 0, songs: ["s1", "s2"]),
                Album(key: "B", name: "B", artist: "", year: 0, songs: ["s3"]),
                Album(key: "C", name: "C", artist: "", year: 0, songs: ["s4"]),
            ],
            artists: [], liked: [], playlists: [], tint: .mono, art: .tinted)
    }()

    func test_theNewestComesFirstAndAReplayMovesToTheFront() {
        var lately = PlayedLately()
        lately.heard("s1")
        lately.heard("s3")
        lately.heard("s1")
        XCTAssertEqual(lately.songs, ["s1", "s3"])
    }

    func test_itKeepsSixtySongsAtMost() {
        var lately = PlayedLately()
        for i in 0..<100 { lately.heard("s\(i)") }
        XCTAssertEqual(lately.songs.count, 60)
        XCTAssertEqual(lately.songs.first, "s99")
    }

    func test_albumsComeOnceEachNewestFirstAndOnlyFromTheLibrary() {
        let lately = PlayedLately(songs: ["s2", "gone", "s3", "s1", "s4"])
        XCTAssertEqual(lately.albums(in: library), ["A", "B", "C"])
        XCTAssertEqual(lately.albums(in: library, most: 2), ["A", "B"])
    }

    func test_theRecentListLeavesOutTheSongPlayingAndSongsNoLongerThere() {
        let lately = PlayedLately(songs: ["s3", "gone", "s1"])
        XCTAssertEqual(lately.list(in: library, leaving: "s3").map(\.id), ["s1"])
    }

    func test_itComesBackAfterARelaunch() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "lately-\(UUID()).json")
        defer { try? FileManager.default.removeItem(at: file) }
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "PlayedLatelyTests"))
        defaults.removePersistentDomain(forName: "PlayedLatelyTests")
        var lately = PlayedLately()
        lately.heard("s4")
        lately.heard("s2")
        lately.save(file: file)
        XCTAssertEqual(PlayedLately.load(file: file, defaults: defaults).songs, ["s2", "s4"])
        XCTAssertEqual(try file.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
    }

    /// The list was kept in the app's settings, which go into the phone's backup: it moves to the file, out of it.
    func test_theListKeptInTheSettingsMovesToTheFile() throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "lately-\(UUID()).json")
        defer { try? FileManager.default.removeItem(at: file) }
        let defaults = try XCTUnwrap(UserDefaults(suiteName: "PlayedLatelyTests"))
        defaults.removePersistentDomain(forName: "PlayedLatelyTests")
        defaults.set(["s3", "s1"], forKey: "playedLately")
        XCTAssertEqual(PlayedLately.load(file: file, defaults: defaults).songs, ["s3", "s1"])
        XCTAssertNil(defaults.stringArray(forKey: "playedLately"))
        XCTAssertEqual(PlayedLately.load(file: file, defaults: defaults).songs, ["s3", "s1"])
        defaults.removePersistentDomain(forName: "PlayedLatelyTests")
    }
}
