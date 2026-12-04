@testable import StringPhone
import XCTest

/// What the phone shows while its changes wait for String: String's last library with them applied on top.
final class LibraryChangesTests: XCTestCase {
    private let library: Library = {
        func song(_ id: String, _ title: String) -> Song {
            Song(
                id: id, title: title, artist: "Morrow Lane", album: "Glass Harbour", albumKey: "gh",
                artistKey: "morrow lane", duration: 200, number: 1, disc: 1, year: 2019)
        }
        return Library(
            songs: [song("s1", "Lantern"), song("s2", "Tidewater"), song("s3", "Ember")],
            albums: [], artists: [],
            liked: [Like(song: "s2", at: Date(timeIntervalSince1970: 100))],
            playlists: [Playlist(id: "p1", name: "Night drive", songs: ["s1", "s2"])], tint: .mono, art: .tinted)
    }()

    private func change(_ seq: Int, _ kind: Change.Kind) -> Change {
        Change(seq: seq, at: Int64(seq) * 1_000_000, kind: kind)
    }

    func test_aLikeShowsFirst() {
        let shown = library.applying([change(1, .like(song: "s3"))])
        XCTAssertEqual(shown.liked.map(\.song), ["s3", "s2"])
        XCTAssertEqual(shown.liked.first?.at, Date(timeIntervalSince1970: 1_000))
        XCTAssertEqual(shown.song("s3")?.title, "Ember")
    }

    func test_anUnlikeLeaves() {
        XCTAssertEqual(library.applying([change(1, .unlike(song: "s2"))]).liked.map(\.song), [])
    }

    func test_aNewPlaylistFillsInOrder() {
        let shown = library.applying([
            change(1, .newPlaylist(id: "00000000000000a1", name: "Road trip")),
            change(2, .add(playlist: "00000000000000a1", song: "s3")),
            change(3, .add(playlist: "00000000000000a1", song: "s1")),
            change(4, .add(playlist: "00000000000000a1", song: "s3")),
        ])
        XCTAssertEqual(shown.playlists.map(\.name), ["Night drive", "Road trip"])
        XCTAssertEqual(shown.playlists.last?.songs, ["s3", "s1"])
    }

    func test_aRemoveTakesTheSongOut() {
        let shown = library.applying([change(1, .remove(playlist: "p1", song: "s1"))])
        XCTAssertEqual(shown.playlists.first?.songs, ["s2"])
    }

    func test_changesForAMissingPlaylistAreIgnored() {
        let shown = library.applying([
            change(1, .add(playlist: "gone", song: "s1")), change(2, .remove(playlist: "gone", song: "s1")),
        ])
        XCTAssertEqual(shown.playlists.map(\.id), ["p1"])
        XCTAssertEqual(shown.playlists.first?.songs, ["s1", "s2"])
    }

    func test_listeningChangesNothingShown() {
        let shown = library.applying([
            change(1, .heard(song: "s1", title: "Lantern", artist: "Morrow Lane", seconds: 40, counted: true))
        ])
        XCTAssertEqual(shown.liked.map(\.song), ["s2"])
        XCTAssertEqual(shown.playlists.first?.songs, ["s1", "s2"])
    }
}
