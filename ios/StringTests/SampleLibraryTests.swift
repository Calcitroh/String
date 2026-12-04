@testable import StringPhone
import XCTest

/// The made-up library behind the mockups holds together, and carries the awkward cases the screens must survive.
final class SampleLibraryTests: XCTestCase {
    let library = SampleLibrary.library

    func test_everyIdResolves() {
        let ids = library.albums.flatMap(\.songs) + library.artists.flatMap(\.songs)
            + library.playlists.flatMap(\.songs) + library.liked.map(\.song) + [SampleLibrary.nowPlaying.song.id]
        for id in ids {
            XCTAssertNotNil(library.song(id), id)
        }
        for key in SampleLibrary.recent {
            XCTAssertNotNil(library.album(key), key)
        }
    }

    /// Likes come newest first, as String on the PC sends them.
    func test_likesAreNewestFirst() {
        let times = library.liked.map(\.at)
        XCTAssertEqual(times, times.sorted(by: >))
    }

    func test_songsSitOnTheirAlbum() {
        for song in library.songs {
            let album = library.album(song.albumKey)
            XCTAssertNotNil(album, song.title)
            XCTAssertTrue(album?.songs.contains(song.id) ?? false, song.title)
        }
    }

    func test_hasLongAndNonLatinNames() {
        XCTAssertTrue(library.albums.contains { $0.name.count >= 60 })
        XCTAssertTrue(library.songs.contains { $0.title.unicodeScalars.contains { $0.value > 0x3000 } })
    }

    func test_hasEmptyPlaylistAndSingle() {
        XCTAssertTrue(library.playlists.contains { $0.songs.isEmpty })
        XCTAssertTrue(library.albums.contains { $0.songs.count == 1 })
    }

    func test_nowPlayingIsInTheLibrary() {
        let now = SampleLibrary.nowPlaying
        XCTAssertEqual(library.song(now.song.id), now.song)
        XCTAssertLessThan(now.position, now.song.duration)
    }
}
