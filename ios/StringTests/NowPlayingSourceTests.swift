@testable import StringPhone
import XCTest

/// Now Playing's "Playing from" names where the list playing came from.
final class NowPlayingSourceTests: XCTestCase {
    private let song = Song(
        id: "s1", title: "Lantern", artist: "ash", album: "Field Notes", albumKey: "A", artistKey: "ash", duration: 1,
        number: 1, disc: 1, year: 2020, navidrome: "s1")

    private var library: Library {
        Library(
            songs: [song], albums: [Album(key: "A", name: "Field Notes", artist: "ash", year: 2020, songs: ["s1"])],
            artists: [Artist(key: "ash", name: "ash", songs: ["s1"])], liked: [],
            playlists: [Playlist(id: "p1", name: "Road trip", songs: ["s1"])], tint: .mono, art: .tinted)
    }

    func test_namesTheListThePlayCameFrom() {
        XCTAssertEqual(NowPlayingScreen.source(.album("A"), song: song, library: library), "Field Notes")
        XCTAssertEqual(NowPlayingScreen.source(.artist("ash"), song: song, library: library), "ash")
        XCTAssertEqual(NowPlayingScreen.source(.playlist("p1"), song: song, library: library), "Road trip")
        XCTAssertEqual(NowPlayingScreen.source(.liked, song: song, library: library), "Liked songs")
        XCTAssertEqual(NowPlayingScreen.source(.songs, song: song, library: library), "Songs")
        XCTAssertEqual(NowPlayingScreen.source(.search, song: song, library: library), "Search")
    }

    func test_fallsBackToTheSongsAlbum() {
        XCTAssertEqual(NowPlayingScreen.source(nil, song: song, library: library), "Field Notes")
        XCTAssertEqual(NowPlayingScreen.source(.playlist("gone"), song: song, library: library), "A playlist")
    }
}
