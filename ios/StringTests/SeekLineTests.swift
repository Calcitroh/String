@testable import StringPhone
import XCTest

/// Where a touch on Now Playing's seek line lands, and VoiceOver's 15-second steps.
final class SeekLineTests: XCTestCase {
    func test_aTouchLandsWhereItIsAlongTheLine() {
        XCTAssertEqual(SeekMath.seconds(at: 0, width: 300, duration: 240), 0)
        XCTAssertEqual(SeekMath.seconds(at: 75, width: 300, duration: 240), 60)
        XCTAssertEqual(SeekMath.seconds(at: 300, width: 300, duration: 240), 240)
    }

    func test_aDragPastTheEndsStaysInTheSong() {
        XCTAssertEqual(SeekMath.seconds(at: -40, width: 300, duration: 240), 0)
        XCTAssertEqual(SeekMath.seconds(at: 900, width: 300, duration: 240), 240)
    }

    func test_noLengthYetMovesNothing() {
        XCTAssertNil(SeekMath.seconds(at: 50, width: 0, duration: 240))
        XCTAssertNil(SeekMath.seconds(at: 50, width: 300, duration: 0))
    }

    func test_voiceOverStepsFifteenSecondsWithinTheSong() {
        XCTAssertEqual(SeekMath.step(from: 100, by: 15, duration: 240), 115)
        XCTAssertEqual(SeekMath.step(from: 100, by: -15, duration: 240), 85)
        XCTAssertEqual(SeekMath.step(from: 233, by: 15, duration: 240), 240)
        XCTAssertEqual(SeekMath.step(from: 9, by: -15, duration: 240), 0)
    }
}
