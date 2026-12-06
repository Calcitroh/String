@testable import StringPhone
import XCTest

/// The list playing and what comes after it, as String on the PC does in the common cases: Previous goes back a song
/// within three and a half seconds and starts the song again after; at the end of a list play goes on with the next album or
/// artist, Songs from the top, and after Liked or a playlist the library's other songs, same artist first.
final class PlayQueueTests: XCTestCase {
    private let library: Library = {
        func song(_ id: String, _ artist: String, _ album: String) -> Song {
            Song(
                id: id, title: id, artist: artist, album: album, albumKey: album, artistKey: artist, duration: 60,
                number: 1, disc: 1, year: 2020)
        }
        let songs = [
            song("a1", "ash", "A"), song("a2", "ash", "A"), song("b1", "birch", "B"), song("b2", "birch", "B"),
            song("c1", "ash", "C"),
        ]
        return Library(
            songs: songs,
            albums: [
                Album(key: "A", name: "A", artist: "ash", year: 2020, songs: ["a1", "a2"]),
                Album(key: "B", name: "B", artist: "birch", year: 2020, songs: ["b1", "b2"]),
                Album(key: "C", name: "C", artist: "ash", year: 2020, songs: ["c1"]),
            ],
            artists: [Artist(key: "ash", name: "ash", songs: ["a1", "a2", "c1"]),
                      Artist(key: "birch", name: "birch", songs: ["b1", "b2"])],
            liked: [], playlists: [], tint: .mono, art: .tinted)
    }()

    func test_editAndJumpToTheSecondOccurrenceThenContinueToTheNextAlbum() {
        var q = PlayQueue(songs: ["a1", "a2"], from: 0, context: .album("A"))
        q.insert("a2", at: .next)
        q.insert("c1", at: .end)
        XCTAssertEqual(q.upcoming(in: library, limit: 10).map(\.song), ["a2", "a2", "c1"])
        XCTAssertTrue(q.jump(to: .index(2), song: "a2", in: library))
        XCTAssertEqual(q.index, 2)
        XCTAssertEqual(q.upNext(in: library), "c1")
        q.next(in: library)
        XCTAssertTrue(q.jump(to: .continuation, song: "b1", in: library))
        XCTAssertEqual(q.context, .album("B"))
    }

    func test_explicitNextAndEndSurviveShuffleAndRepeat() {
        var q = PlayQueue(songs: ["a1", "a2", "b1"], from: 0, context: .liked, repeatMode: .one, seed: 17)
        q.insert("c1", at: .end)
        q.insert("b2", at: .next)
        q.setShuffle(true)
        XCTAssertEqual(q.upNext(in: library), "a1")
        XCTAssertEqual(q.upcoming(in: library, limit: 10).first?.song, "b2")
        XCTAssertEqual(q.songs.last, "c1")
        q.setShuffle(false)
        XCTAssertEqual(q.songs, ["a1", "b2", "a2", "b1", "c1"])
        q.repeatMode = .all
        XCTAssertTrue(q.jump(to: .index(4), song: "c1", in: library))
        XCTAssertEqual(q.upNext(in: library), "a1")
    }

    func test_editAnEarlierListKeepsTheFollowingAlbumBoundary() {
        var q = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        q.next(in: library)
        q.previous(at: 0)
        q.insert("c1", at: .end)
        q.next(in: library)
        XCTAssertEqual(q.context, .album("A"))
        q.next(in: library)
        XCTAssertEqual(q.context, .album("B"))
        XCTAssertEqual(q.current, "b1")
    }

    func test_previousAtThreeAndAHalfSecondsGoesBackASong() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        queue.previous(at: 3.5)
        XCTAssertEqual(queue.current, "a1")
    }

    func test_previousPastThreeAndAHalfSecondsStartsTheSongAgain() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        XCTAssertEqual(queue.previous(at: 3.501), .restart)
        XCTAssertEqual(queue.current, "a2")
    }

    func test_previousOnTheFirstSongStartsItAgain() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 0, context: .album("A"))
        XCTAssertEqual(queue.previous(at: 1), .restart)
        XCTAssertEqual(queue.current, "a1")
    }

    func test_theEndOfAnAlbumGoesOnToTheNextAlbum() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.current, "b1")
        XCTAssertEqual(queue.context, .album("B"))
    }

    func test_theEndOfTheLastAlbumGoesBackToTheFirst() {
        var queue = PlayQueue(songs: ["c1"], from: 0, context: .album("C"))
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.current, "a1")
    }

    func test_theEndOfAnArtistGoesOnToTheNextArtist() {
        var queue = PlayQueue(songs: ["a1", "a2", "c1"], from: 2, context: .artist("ash"))
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.current, "b1")
        XCTAssertEqual(queue.context, .artist("birch"))
    }

    func test_theEndOfSongsStartsFromTheTop() {
        var queue = PlayQueue(songs: ["a1", "a2", "b1", "b2", "c1"], from: 4, context: .songs)
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.current, "a1")
        XCTAssertEqual(queue.context, .songs)
    }

    func test_theEndOfLikedGoesOnWithTheSameArtistFirst() {
        var queue = PlayQueue(songs: ["b2", "a1"], from: 1, context: .liked)
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.songs.suffix(3), ["a2", "c1", "b1"], "the library's other songs, ash's first")
        XCTAssertEqual(queue.current, "a2")
        XCTAssertEqual(queue.context, .songs)
    }

    /// Previous still reaches the list that played before the continuation.
    func test_previousGoesBackAcrossTheContinuation() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        queue.next(in: library)
        queue.previous(at: 0)
        XCTAssertEqual(queue.current, "a2")
    }

    func test_nextWithinTheListMovesOn() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 0, context: .album("A"))
        XCTAssertTrue(queue.next(in: library))
        XCTAssertEqual(queue.current, "a2")
        XCTAssertEqual(queue.upNext(in: library), "b1", "what plays after a2, for the hand-over")
    }

    func test_shuffleKeepsThePrefixAndRestoresTheOriginalTailAtTheAudibleSong() throws {
        let ids = library.songs.map(\.id)
        for seed in UInt64(0)..<16 {
            var queue = PlayQueue(songs: ids, from: 2, context: .songs, seed: seed)
            queue.setShuffle(true)
            XCTAssertEqual(Array(queue.songs.prefix(3)), Array(ids.prefix(3)))
            XCTAssertEqual(queue.songs.dropFirst(3).sorted(), ids.filter { $0 != ids[2] }.sorted())
            queue.next(in: library)
            let current = try XCTUnwrap(queue.current)
            let index = try XCTUnwrap(ids.firstIndex(of: current))
            queue.setShuffle(false)
            XCTAssertEqual(queue.current, current)
            XCTAssertEqual(Array(queue.songs.dropFirst(queue.index + 1)), Array(ids.dropFirst(index + 1)))
        }
    }

    func test_startingShuffledPinsTheSelectedOccurrenceAndKeepsDuplicateEntries() {
        let ids = ["a1", "b1", "a1", "b2"]
        let queue = PlayQueue(songs: ids, from: 1, context: .playlist("p"), shuffled: true)
        XCTAssertEqual(queue.index, 0)
        XCTAssertEqual(queue.current, "b1")
        XCTAssertEqual(queue.songs.sorted(), ids.sorted())
    }

    func test_shuffledAlbumContinuationPrefersAGroupOutsideTheLast31Places() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        queue.next(in: library)
        queue.next(in: library)
        XCTAssertEqual(queue.current, "b2")
        queue.setShuffle(true)
        queue.next(in: library)
        XCTAssertEqual(queue.current, "b1")
        XCTAssertEqual(queue.upNext(in: library), "c1")
        queue.next(in: library)
        XCTAssertEqual(queue.context, .album("C"))
    }

    func test_shuffledPlaylistContinuationKeepsTheSameArtistFirstAndPreviewMatchesPlayback() {
        var queue = PlayQueue(songs: ["b2", "a1"], from: 0, context: .playlist("p"), shuffled: true)
        queue.next(in: library)
        XCTAssertEqual(queue.current, "a1")
        let preview = queue.upNext(in: library)
        queue.next(in: library)
        XCTAssertEqual(queue.current, preview)
        XCTAssertEqual(queue.songs.suffix(3).dropLast().sorted(), ["a2", "c1"])
        XCTAssertEqual(queue.songs.last, "b1")
    }

    func test_shuffledSongsPutTheJustFinishedSongLastInTheContinuation() {
        var queue = PlayQueue(songs: ["b1"], from: 0, context: .songs, shuffled: true)
        queue.next(in: library)
        XCTAssertEqual(queue.songs.dropFirst().sorted(), library.songs.map(\.id).sorted())
        XCTAssertEqual(queue.songs.last, "b1")
    }

    func test_repeatAllStaysInAnEarlierListAfterGoingBackAcrossAContinuation() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"))
        queue.next(in: library)
        queue.previous(at: 0)
        queue.repeatMode = .all
        queue.next(in: library, userSkip: true)
        XCTAssertEqual(queue.current, "a1")
        XCTAssertEqual(queue.previous(at: 0), .previous)
        XCTAssertEqual(queue.current, "a2")
        XCTAssertEqual(queue.context, .album("A"))
    }

    func test_repeatOneAtListEndAllowsManualNextIntoAContinuation() {
        var queue = PlayQueue(songs: ["a1", "a2"], from: 1, context: .album("A"), repeatMode: .one)
        XCTAssertEqual(queue.upNext(in: library), "a2")
        queue.next(in: library, userSkip: true)
        XCTAssertEqual(queue.current, "b1")
        XCTAssertEqual(queue.previous(at: 0), .previous)
        XCTAssertEqual(queue.current, "a2")
    }
}
