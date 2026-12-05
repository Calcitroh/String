@testable import StringPhone
import XCTest

/// The record turns as String's does on the PC (viz.rs `step`): up to 40° a second, gathering speed and coasting.
final class SpinTests: XCTestCase {
    func test_aRecordAtRestGathersSpeedToFortyDegreesASecond() {
        let later = Spin.after(10, from: .rest, target: Spin.speed, rate: Spin.rise)
        XCTAssertEqual(later.velocity, 40, accuracy: 0.01)
        let then = Spin.after(11, from: .rest, target: Spin.speed, rate: Spin.rise)
        XCTAssertEqual(then.angle - later.angle, 40, accuracy: 0.05)
    }

    func test_itStartsSlowly() {
        let first = Spin.after(0.25, from: .rest, target: Spin.speed, rate: Spin.rise)
        XCTAssertLessThan(first.velocity, 40 * 0.4)
        XCTAssertGreaterThan(first.angle, 0)
        XCTAssertLessThan(first.angle, 2)
    }

    func test_aPauseCoastsToAStopAboutFortyFourDegreesOn() {
        let turning = Spin.Motion(angle: 100, velocity: 40)
        let stopped = Spin.after(30, from: turning, target: 0, rate: Spin.fall)
        XCTAssertEqual(stopped.velocity, 0, accuracy: 0.001)
        XCTAssertEqual(stopped.angle - 100, 40 / 0.9, accuracy: 0.01)
    }

    func test_noTimeMovesNothing() {
        let turning = Spin.Motion(angle: 12, velocity: 33)
        XCTAssertEqual(Spin.after(0, from: turning, target: Spin.speed, rate: Spin.rise), turning)
    }

    /// Play pressed while it coasts picks up from where it is, at the speed it has: no jump.
    func test_motionCarriesOnSmoothlyAcrossAChange() {
        let start = Spin.Motion(angle: 0, velocity: 40)
        let split = Spin.after(1.5, from: Spin.after(1, from: start, target: 0, rate: Spin.fall), target: 0, rate: Spin.fall)
        let whole = Spin.after(2.5, from: start, target: 0, rate: Spin.fall)
        XCTAssertEqual(split.angle, whole.angle, accuracy: 1e-9)
        XCTAssertEqual(split.velocity, whole.velocity, accuracy: 1e-9)
    }

    func test_theStepsCoverTheRampAndEndWhereTheMotionDoes() {
        let steps = Spin.steps(from: .rest, target: Spin.speed, rate: Spin.rise, over: 3.5)
        XCTAssertEqual(steps.count, 36)
        XCTAssertEqual(steps.first ?? -1, 0, accuracy: 1e-12)
        let end = Spin.after(3.5, from: .rest, target: Spin.speed, rate: Spin.rise)
        XCTAssertEqual(steps.last ?? 0, end.angle * .pi / 180, accuracy: 1e-9)
    }
}
