@testable import StringPhone
import XCTest

/// Which song and frame each scheduled buffer holds, so the position read from the player's sample clock is exact
/// across a hand-over: song A's last frame, then song B's frame 0.
final class ScheduleTests: XCTestCase {
    func test_thePositionAcrossAHandOverIsExact() {
        var schedule = Schedule()
        for piece in 0..<4 {
            schedule.add(place: 0, from: Int64(piece) * 24_000, frames: 24_000)
        }
        schedule.add(place: 1, from: 0, frames: 24_000)
        XCTAssertEqual(schedule.position(at: 0)?.place, 0)
        XCTAssertEqual(schedule.position(at: 95_999)?.place, 0)
        XCTAssertEqual(schedule.position(at: 95_999)?.frame, 95_999)
        XCTAssertEqual(schedule.position(at: 96_000)?.place, 1)
        XCTAssertEqual(schedule.position(at: 96_000)?.frame, 0)
        XCTAssertEqual(schedule.position(at: 100_000)?.frame, 4_000)
        XCTAssertEqual(schedule.end, 120_000)
    }

    /// A song started part-way (after a seek) counts from where it started.
    func test_aSongStartedPartWayCountsFromThere() {
        var schedule = Schedule()
        schedule.add(place: 3, from: 480_000, frames: 1_000)
        XCTAssertEqual(schedule.position(at: 10)?.frame, 480_010)
    }

    /// Past the last scheduled frame (the player ran dry) the position stays on the last frame.
    func test_pastTheEndStaysOnTheLastFrame() {
        var schedule = Schedule()
        schedule.add(place: 0, from: 0, frames: 1_000)
        XCTAssertEqual(schedule.position(at: 5_000)?.frame, 999)
        XCTAssertNil(Schedule().position(at: 0))
    }

    func test_playedPiecesAreLetGo() {
        var schedule = Schedule()
        schedule.add(place: 0, from: 0, frames: 1_000)
        schedule.add(place: 0, from: 1_000, frames: 1_000)
        schedule.add(place: 1, from: 0, frames: 1_000)
        schedule.forget(before: 2_500)
        XCTAssertEqual(schedule.pieces, 1)
        XCTAssertEqual(schedule.position(at: 2_500)?.frame, 500)
        XCTAssertEqual(schedule.end, 3_000)
    }
}
