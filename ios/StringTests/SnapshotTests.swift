@testable import StringPhone
import XCTest

/// The phone reads what String on the PC sends: `Fixtures/snapshot-v1.json` is written by String's own test
/// (`phone_fixture_is_current` in `phone_link/snapshot.rs`), so both ends agree on the wire format.
final class SnapshotTests: XCTestCase {
    static func fixture() throws -> Data {
        let url = try XCTUnwrap(
            Bundle(for: SnapshotTests.self).url(forResource: "snapshot-v1", withExtension: "json"),
            "the hub's fixture is missing from the test bundle")
        return try Data(contentsOf: url)
    }

    func test_decodesTheHubFixture() throws {
        let s = try Snapshot.decode(Self.fixture())
        XCTAssertEqual(s.api, 1)
        XCTAssertTrue(s.complete)
        XCTAssertEqual(s.tint, "arc")
        XCTAssertEqual(s.art, "tinted")
        XCTAssertEqual(s.songs.count, 8)
        let tide = try XCTUnwrap(s.songs.first { $0.title == "Tidewater" })
        XCTAssertEqual(tide.id, #"d:\music\morrow lane\glass harbour\01 tidewater.flac"#)
        XCTAssertEqual(tide.artist, "Morrow Lane")
        XCTAssertEqual(tide.album, "Glass Harbour")
        XCTAssertEqual(tide.number, 1)
        XCTAssertEqual(tide.duration, 214)
        XCTAssertEqual(tide.year, 2019)
        XCTAssertEqual(tide.navidrome, "nd0001")
        XCTAssertNil(try XCTUnwrap(s.songs.first { $0.title == "Mile Marker" }).navidrome)
        XCTAssertEqual(s.lyricsShift, [#"d:\music\morrow lane\glass harbour\03 glass harbour.flac"#: 0.4])
    }

    /// Each song keeps Navidrome's id for its file, which is how the phone finds its own copy.
    func test_songsKnowTheirFileInNavidrome() throws {
        let library = Library(snapshot: try Snapshot.decode(Self.fixture()))
        XCTAssertEqual(library.songs.first { $0.title == "Tidewater" }?.navidrome, "nd0001")
        XCTAssertNil(try XCTUnwrap(library.songs.first { $0.title == "Mile Marker" }).navidrome)
    }

    func test_libraryFromSnapshot() throws {
        let library = Library(snapshot: try Snapshot.decode(Self.fixture()))
        XCTAssertEqual(library.tint, .arc)
        XCTAssertEqual(library.art, .tinted)
        XCTAssertEqual(
            library.albums.map(\.name),
            ["Songs for the Long Drive Home, After the Last Ferry Has Left the Docks", "Lowlight Ferry",
             "Glass Harbour", "夜明けの手紙"])
        let harbour = try XCTUnwrap(library.albums.first { $0.name == "Glass Harbour" })
        XCTAssertEqual(harbour.artist, "Morrow Lane")
        XCTAssertEqual(harbour.year, 2019)
        XCTAssertEqual(harbour.songs.count, 3)
        XCTAssertEqual(library.album(harbour.key)?.name, "Glass Harbour")
        XCTAssertEqual(library.song(harbour.songs[0])?.album, "Glass Harbour")
        XCTAssertNil(library.songs.first { $0.title == "Harbourmaster" }, "hidden songs never reach the phone")
        XCTAssertEqual(
            library.liked.map(\.song),
            [#"d:\music\shiokaze ensemble\夜明けの手紙\01 遠回り.opus"#,
             #"d:\music\morrow lane\glass harbour\01 tidewater.flac"#,
             #"d:\music\atlas kite\songs for the long drive home\01 slow tide (full night).flac"#])
        XCTAssertEqual(library.liked.first?.at, Date(timeIntervalSince1970: 1_764_892_800))
        XCTAssertEqual(library.playlists.map(\.name), ["Night drive", "New playlist"])
        XCTAssertEqual(library.playlists[0].songs.count, 3)
        XCTAssertTrue(library.playlists[1].songs.isEmpty)
        XCTAssertEqual(library.artists.map(\.name), ["Atlas Kite", "Cinder Bloom", "Morrow Lane", "Shiokaze Ensemble"])
    }

    func test_newerStringIsRefused() {
        XCTAssertThrowsError(try Snapshot.decode(Data(#"{"api": 2, "complete": true}"#.utf8))) { error in
            XCTAssertEqual(error as? SnapshotError, .newerString)
        }
        XCTAssertThrowsError(try Snapshot.decode(Data("not json".utf8))) { error in
            XCTAssertEqual(error as? SnapshotError, .unreadable)
        }
    }

    /// A library the size of a real one, with long and Japanese names, reads in well under a second.
    func test_bigSnapshotDecodesQuickly() throws {
        var songs: [[String: Any]] = []
        var albums: [[String: Any]] = []
        for a in 0..<300 {
            let name = a % 3 == 0 ? "夜明けの手紙 第\(a)集" : "A Rather Long Album Name for Testing Number \(a)"
            let key = "\(name.lowercased())\u{1}artist \(a % 40)"
            var ids: [String] = []
            for n in 1...10 {
                let id = #"d:\music\artist \#(a % 40)\\#(name)\\#(n) song.flac"#
                ids.append(id)
                songs.append([
                    "id": id, "title": "Song \(n) of \(name)", "artist": "Artist \(a % 40)", "album": name,
                    "albumKey": key, "artistKey": "artist \(a % 40)", "duration": 200.0 + Double(n), "number": n,
                    "disc": 1, "year": 2000 + a % 25, "navidrome": NSNull(),
                ])
            }
            albums.append(["key": key, "name": name, "artist": "Artist \(a % 40)", "year": 2000 + a % 25, "songs": ids])
        }
        let doc: [String: Any] = [
            "api": 1, "complete": true, "tint": "mono", "art": "tinted", "songs": songs, "albums": albums,
            "artists": [] as [Any], "liked": [] as [Any], "playlists": [] as [Any], "lyricsShift": [:] as [String: Any],
        ]
        let data = try JSONSerialization.data(withJSONObject: doc)
        let start = Date()
        let library = Library(snapshot: try Snapshot.decode(data))
        let took = Date().timeIntervalSince(start)
        XCTAssertEqual(library.songs.count, 3000)
        XCTAssertLessThan(took, 1.0, "3,000 songs took \(took) s")
    }
}
