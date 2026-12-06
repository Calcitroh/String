@testable import StringPhone
import XCTest

/// The phone's own copy of the songs: Navidrome's original files in Application Support, out of the iCloud backup,
/// with a list of what's there that survives a restart and drops a file that has gone.
@MainActor
final class SongStoreTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "songs-\(UUID().uuidString)")

    override func tearDown() {
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    /// A downloaded file, as the client leaves it where the store said.
    private func arrive(_ store: SongStore, _ navidrome: String, _ bytes: String? = nil) throws {
        let file = store.incoming(navidrome: navidrome)
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        let body = try bytes.map { Data($0.utf8) } ?? StubProtocol.tone()
        try body.write(to: file)
        try store.keep(navidrome: navidrome, from: file)
    }

    func test_whatIsKeptSurvivesARestart() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "nd0001")
        let again = SongStore(folder: folder)
        XCTAssertEqual(again.kept, ["nd0001"])
        let file = try XCTUnwrap(again.file(navidrome: "nd0001"))
        XCTAssertEqual(file.pathExtension, "flac")
        let tone = try StubProtocol.tone()
        XCTAssertEqual(try Data(contentsOf: file), tone)
        XCTAssertEqual(again.bytes, Int64(tone.count))
    }

    func test_reopenedUnreadableAudioOfTheIndexedSizeIsReleasedForDownload() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "m")
        let file = try XCTUnwrap(store.file(navidrome: "m"))
        try Data(repeating: 0, count: Int(store.bytes)).write(to: file)
        let reopened = SongStore(folder: folder)
        XCTAssertTrue(reopened.kept.contains("m"))
        XCTAssertNil(reopened.file(navidrome: "m"))
        XCTAssertFalse(reopened.kept.contains("m"))
        XCTAssertTrue(SongStore(folder: folder).kept.isEmpty)
    }

    func test_aFileGoneFromThePhoneIsFetchedAgain() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "nd0001")
        try arrive(store, "nd0007", "ID3 made-up sound")
        try FileManager.default.removeItem(at: try XCTUnwrap(store.file(navidrome: "nd0001")))
        let again = SongStore(folder: folder)
        XCTAssertEqual(again.kept, ["nd0007"])
        XCTAssertNil(again.file(navidrome: "nd0001"))
        let plan = DownloadPlan(songs: [("a", "nd0001"), ("b", "nd0007")], complete: true, kept: again.kept)
        XCTAssertEqual(plan.fetch.map(\.navidrome), ["nd0001"])
    }

    func test_theSongsStayOutOfTheBackup() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "nd0001")
        XCTAssertEqual(try folder.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
    }

    func test_indexFailureKeepsThePreviousRevisionAndRemappedCopyPlayable() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "m")
        store.match([("track", "m")], complete: true)
        let before = try XCTUnwrap(store.file(navidrome: "m"))
        let fm = FileManager.default
        let index = folder.appending(path: "songs.json")
        let saved = folder.appending(path: "original-index")
        try fm.moveItem(at: index, to: saved)
        try fm.createDirectory(at: index, withIntermediateDirectories: false)
        try Data([1]).write(to: index.appending(path: "block-replacement"))
        let incoming = store.incoming(navidrome: "m")
        try Data("fLaC replacement".utf8).write(to: incoming)
        XCTAssertThrowsError(try store.keep(navidrome: "m", from: incoming, revision: "2"))
        XCTAssertEqual(store.file(navidrome: "m"), before)
        store.match([("track", "new-id")], complete: true)
        try Data("fLaC replacement".utf8).write(to: incoming)
        XCTAssertThrowsError(try store.keep(navidrome: "new-id", from: incoming, revision: "2", song: "track"))
        XCTAssertEqual(store.file(navidrome: "new-id"), before)
        XCTAssertEqual(store.kept, ["m"])
        XCTAssertEqual(try Data(contentsOf: before), try StubProtocol.tone())
        try fm.removeItem(at: index)
        try fm.moveItem(at: saved, to: index)
        XCTAssertEqual(SongStore(folder: folder).file(navidrome: "m"), before)
    }

    func test_removedSongsLeaveThePhone() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "nd0001")
        try arrive(store, "nd0007")
        let gone = try XCTUnwrap(store.file(navidrome: "nd0001"))
        store.remove(["nd0001"])
        XCTAssertFalse(FileManager.default.fileExists(atPath: gone.path))
        XCTAssertEqual(store.kept, ["nd0007"])
        XCTAssertEqual(SongStore(folder: folder).kept, ["nd0007"])
    }

    func test_remapWaitsForTheRequestedRevisionOfAnAlreadyCachedMediaID() throws {
        let store = SongStore(folder: folder)
        try arrive(store, "old")
        store.match([("track", "old")], complete: true)
        let old = try XCTUnwrap(store.file(navidrome: "old"))
        try arrive(store, "new")
        store.match([("track", "new")], complete: true, revisions: ["track": "v2"])
        XCTAssertEqual(store.file(navidrome: "new"), old)
        let incoming = store.incoming(navidrome: "new")
        try StubProtocol.tone().write(to: incoming)
        try store.keep(navidrome: "new", from: incoming, revision: "v2", song: "track")
        XCTAssertEqual(store.kept, ["new"])
        XCTAssertFalse(FileManager.default.fileExists(atPath: old.path))
    }

    /// Files are named by what they hold (Navidrome's headers don't always say), so the decoder gets the right hint.
    func test_eachFileIsNamedByWhatItHolds() throws {
        for (tone, kind) in [("tone.opus", "opus"), ("tone.m4a", "m4a"), ("tone.flac", "flac"), ("tone.mp3", "mp3")] {
            let url = try XCTUnwrap(Bundle(for: SongStoreTests.self).url(forResource: tone, withExtension: nil), tone)
            XCTAssertEqual(SongStore.kind(of: try Data(contentsOf: url).prefix(64)), kind, tone)
        }
        XCTAssertEqual(SongStore.kind(of: Data("RIFF\u{0}\u{0}\u{0}\u{0}WAVEfmt ".utf8)), "wav")
        XCTAssertEqual(SongStore.kind(of: Data("something else".utf8)), "audio")
    }
}
