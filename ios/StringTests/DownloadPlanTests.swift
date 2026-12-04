@testable import StringPhone
import XCTest

/// What the phone fetches and drops after each library String sends: songs Navidrome has and the phone doesn't come
/// down; files go only when String had read the whole library, and more than 20 at once wait for a yes.
final class DownloadPlanTests: XCTestCase {
    private func fetched(_ plan: DownloadPlan) -> [String] {
        plan.fetch.map { "\($0.song)=\($0.navidrome)" }
    }

    func test_songsInNavidromeWithoutAFileAreFetched() {
        let plan = DownloadPlan(songs: [("s1", "n1"), ("s2", "n2"), ("s3", "n3")], complete: true, kept: ["n2"])
        XCTAssertEqual(fetched(plan), ["s1=n1", "s3=n3"])
        XCTAssertEqual(plan.remove, [])
    }

    func test_songsNavidromeDoesntHaveAreListed() {
        let plan = DownloadPlan(songs: [("s1", nil), ("s2", "n2"), ("s3", nil)], complete: true, kept: [])
        XCTAssertEqual(plan.notInNavidrome, ["s1", "s3"])
        XCTAssertEqual(fetched(plan), ["s2=n2"])
    }

    /// String still reading the library sends part of it: nothing leaves the phone, however much is missing.
    func test_anIncompleteLibraryRemovesNothing() {
        let kept = Set((1...40).map { "n\($0)" })
        let plan = DownloadPlan(songs: [("s1", "n1"), ("s50", "n50")], complete: false, kept: kept)
        XCTAssertEqual(plan.remove, [])
        XCTAssertFalse(plan.needsAsking)
        XCTAssertEqual(fetched(plan), ["s50=n50"])
    }

    func test_aCompleteLibraryRemovesWhatItLacks() {
        let plan = DownloadPlan(songs: [("s1", "n1")], complete: true, kept: ["n1", "n3", "n2"])
        XCTAssertEqual(plan.remove, ["n2", "n3"])
        XCTAssertFalse(plan.needsAsking)
    }

    func test_moreThanTwentyToRemoveAsksFirst() {
        let twenty = DownloadPlan(songs: [], complete: true, kept: Set((1...20).map { "n\($0)" }))
        XCTAssertEqual(twenty.remove.count, 20)
        XCTAssertFalse(twenty.needsAsking)
        let twentyOne = DownloadPlan(songs: [], complete: true, kept: Set((1...21).map { "n\($0)" }))
        XCTAssertEqual(twentyOne.remove.count, 21)
        XCTAssertTrue(twentyOne.needsAsking)
    }

    /// A song renamed on the PC gets a new song id, but Navidrome's id for the file stays: the file on the phone is
    /// the same one, so nothing is fetched or removed.
    func test_aRenamedSongIsNotFetchedAgain() {
        let plan = DownloadPlan(songs: [("renamed", "n1")], complete: true, kept: ["n1"])
        XCTAssertEqual(fetched(plan), [])
        XCTAssertEqual(plan.remove, [])
    }

    func test_twoSongsOnOneFileFetchItOnce() {
        let plan = DownloadPlan(songs: [("s1", "n1"), ("s2", "n1")], complete: true, kept: [])
        XCTAssertEqual(fetched(plan), ["s1=n1"])
    }
}
