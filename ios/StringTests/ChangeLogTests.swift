@testable import StringPhone
import XCTest

/// The phone's saved list of changes for String on the PC: numbered in the order they were made, kept across restarts
/// until String has them, and a play in progress held back until it ends, so nothing made later overtakes it.
@MainActor
final class ChangeLogTests: XCTestCase {
    private let folder = FileManager.default.temporaryDirectory.appending(path: "changes-\(UUID().uuidString)")
    private var file: URL { folder.appending(path: "changes.json") }
    private let noon = Date(timeIntervalSince1970: 1_764_849_600)

    override func tearDown() {
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private func log() -> ChangeLog {
        let noon = noon
        return ChangeLog(file: file, now: { noon })
    }

    private let heard = Change.Kind.heard(
        song: "s1", title: "Lantern", artist: "Morrow Lane", seconds: 12.5, counted: false)

    /// A saved list the app can't read (a later version's, a damaged one) is set aside, not written over.
    func test_anUnreadableListIsSetAside() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let unreadable = Data(#"{"device": 7}"#.utf8)
        try unreadable.write(to: file)
        let changes = log()
        changes.record(.like(song: "s1"))
        let kept = try FileManager.default.contentsOfDirectory(atPath: folder.path())
            .filter { $0.hasPrefix("changes-unreadable-") }
        XCTAssertEqual(kept.count, 1)
        let aside = try XCTUnwrap(kept.first, "the unreadable list wasn't set aside")
        XCTAssertEqual(try Data(contentsOf: folder.appending(path: aside)), unreadable)
        XCTAssertEqual(log().pending.map(\.seq), [1])
    }

    func test_failedWriteStaysVisibleAndRetriesWithoutAnotherEdit() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        try Data([0]).write(to: folder.appending(path: "blocked"))
        let target = folder.appending(path: "blocked/changes.json")
        let changes = ChangeLog(file: target)
        changes.record(.like(song: "s"))
        XCTAssertTrue(changes.unsaved)
        try FileManager.default.removeItem(at: target.deletingLastPathComponent())
        changes.retrySave()
        XCTAssertFalse(changes.unsaved)
        XCTAssertEqual(ChangeLog(file: target).pending, changes.pending)
    }

    func test_changesAreNumberedAndKept() {
        let changes = log()
        changes.record(.like(song: "s1"))
        changes.record(.newPlaylist(id: "00000000000000a1", name: "Road trip"))
        changes.record(.add(playlist: "00000000000000a1", song: "s1"))
        let again = log()
        XCTAssertEqual(again.device, changes.device)
        XCTAssertEqual(again.pending.map(\.seq), [1, 2, 3])
        XCTAssertEqual(again.pending.first?.at, 1_764_849_600_000)
        XCTAssertEqual(again.pending.last?.kind, .add(playlist: "00000000000000a1", song: "s1"))
        XCTAssertEqual(again.record(.unlike(song: "s1")).seq, 4)
    }

    func test_eachPhoneInstallHasItsOwnName() {
        let changes = log()
        XCTAssertNotNil(UUID(uuidString: changes.device))
    }

    /// A phone restored from an older backup would number new changes String already counted from it, and String
    /// would pass them over: the list stays out of the backup, so a restored phone starts as a new install.
    func test_keptOutOfThePhonesBackup() throws {
        log().record(.like(song: "s1"))
        XCTAssertEqual(try file.resourceValues(forKeys: [.isExcludedFromBackupKey]).isExcludedFromBackup, true)
    }

    func test_appliedChangesLeave() {
        let changes = log()
        for song in ["s1", "s2", "s3"] {
            changes.record(.like(song: song))
        }
        changes.drop(through: 2)
        XCTAssertEqual(changes.pending.map(\.seq), [3])
        XCTAssertEqual(log().pending.map(\.seq), [3])
    }

    func test_anOpenPlayIsntSentUntilItEnds() {
        let changes = log()
        changes.play(heard, started: noon, ended: false)
        XCTAssertEqual(changes.pending, [])
        let ended = Change.Kind.heard(song: "s1", title: "Lantern", artist: "Morrow Lane", seconds: 30, counted: true)
        changes.play(ended, started: noon, ended: true)
        XCTAssertEqual(changes.pending, [Change(seq: 1, at: 1_764_849_600_000, kind: ended)])
    }

    /// A like made while the song plays is numbered first; the play takes the next number when it ends, so String
    /// never sees the like's number before the play's.
    func test_aPlayEndingAfterALikeIsNumberedAfterIt() {
        let changes = log()
        changes.play(heard, started: noon, ended: false)
        changes.record(.like(song: "s1"))
        changes.play(heard, started: noon, ended: true)
        XCTAssertEqual(changes.pending.map(\.seq), [1, 2])
        XCTAssertEqual(changes.pending.last?.kind, heard)
    }

    /// iOS closed the app mid-song: the play ends at its last update, at the next start.
    func test_anOpenPlayEndsAtTheNextStart() {
        let changes = log()
        changes.play(heard, started: noon, ended: false)
        let again = log()
        XCTAssertEqual(again.pending, [Change(seq: 1, at: 1_764_849_600_000, kind: heard)])
    }

    func test_theWireShape() throws {
        let like = try JSONSerialization.jsonObject(
            with: JSONEncoder().encode(Change(seq: 7, at: 1_764_849_600_000, kind: .like(song: "s1")))) as? NSDictionary
        XCTAssertEqual(like, ["seq": 7, "at": 1_764_849_600_000, "kind": "like", "song": "s1"])
        let play = try JSONSerialization.jsonObject(
            with: JSONEncoder().encode(Change(seq: 8, at: 1_764_849_600_000, kind: heard))) as? NSDictionary
        XCTAssertEqual(
            play,
            [
                "seq": 8, "at": 1_764_849_600_000, "kind": "heard", "song": "s1", "title": "Lantern",
                "artist": "Morrow Lane", "seconds": 12.5, "counted": false,
            ])
        let made = try JSONSerialization.jsonObject(
            with: JSONEncoder().encode(
                Change(seq: 9, at: 1, kind: .newPlaylist(id: "00000000000000a1", name: "Road trip")))) as? NSDictionary
        XCTAssertEqual(
            made, ["seq": 9, "at": 1, "kind": "newPlaylist", "playlist": "00000000000000a1", "name": "Road trip"])
        let back = try JSONDecoder().decode(
            Change.self, from: JSONEncoder().encode(Change(seq: 10, at: 2, kind: .remove(playlist: "p", song: "s2"))))
        XCTAssertEqual(back, Change(seq: 10, at: 2, kind: .remove(playlist: "p", song: "s2")))
    }
}
