@testable import StringPhone
import XCTest

/// The ring round the record follows the music as String's does on the PC (viz.rs `step` and `ring`).
final class RingTests: XCTestCase {
    private let loud = [Float](repeating: 1, count: Ring.bands)

    func test_oneFrameAtSixtyEasesByThePCsShare() {
        XCTAssertEqual(Ring.ease(0.55, 1.0 / 60), 0.55, accuracy: 1e-12)
        XCTAssertEqual(Ring.ease(0.11, 1.0 / 60), 0.11, accuracy: 1e-12)
        XCTAssertEqual(Ring.ease(0.55, 0), 0)
    }

    func test_aLongerStepIsTheFramesItSpans() {
        var once = Ring.Levels()
        _ = once.step(loud, dt: 1.0 / 30, time: 1.0 / 30)
        var twice = Ring.Levels()
        _ = twice.step(loud, dt: 1.0 / 60, time: 1.0 / 60)
        _ = twice.step(loud, dt: 1.0 / 60, time: 2.0 / 60)
        for i in 0..<Ring.bands {
            XCTAssertEqual(once.level[i], twice.level[i], accuracy: 1e-9)
        }
    }

    func test_levelsRiseQuicklyAndTheTrebleIsLifted() {
        var levels = Ring.Levels()
        _ = levels.step(loud, dt: 1.0 / 60, time: 1.0 / 60)
        XCTAssertEqual(levels.level[0], 0.55, accuracy: 1e-9)
        XCTAssertEqual(levels.level[63], 0.55 * (1 + 63.0 / 64 * 0.55), accuracy: 1e-9)
        XCTAssertEqual(levels.slow[0], 0.55 * 0.06, accuracy: 1e-9)
    }

    func test_aPauseLetsEverythingFallBackToRest() {
        var levels = Ring.Levels()
        var t = 0.0
        for _ in 0..<48 {
            t += 1.0 / 24
            _ = levels.step(loud, dt: 1.0 / 24, time: t)
        }
        XCTAssertGreaterThan(levels.energy, 0.9)
        _ = levels.step(nil, dt: 1.0 / 60, time: t + 1.0 / 60)
        XCTAssertEqual(levels.level[0], 0.89, accuracy: 0.02)
        for _ in 0..<(24 * 4) {
            t += 1.0 / 24
            _ = levels.step(nil, dt: 1.0 / 24, time: t)
        }
        XCTAssertTrue(levels.resting)
    }

    func test_aBeatIsLoudBassAboveItsAverageAndNotTooSoonAfterTheLast() {
        var levels = Ring.Levels()
        let beat = levels.step(loud, dt: 1.0 / 24, time: 10)
        XCTAssertTrue(beat)
        XCTAssertGreaterThan(levels.pulse, 0.8)
        XCTAssertFalse(levels.step(loud, dt: 0.1, time: 10.1), "a beat within 0.23 s of the last is ignored")
        var quiet = Ring.Levels()
        let soft = [Float](repeating: 0.3, count: Ring.bands)
        XCTAssertFalse(quiet.step(soft, dt: 1.0 / 24, time: 10), "quiet bass throws no sparks")
        var paused = Ring.Levels()
        paused.level = [Double](repeating: 1, count: Ring.bands)
        XCTAssertFalse(paused.step(nil, dt: 1.0 / 60, time: 10), "no beats while paused")
    }

    func test_thePulseIsGoneAThirdOfASecondAfterABeat() {
        var levels = Ring.Levels()
        _ = levels.step(loud, dt: 1.0 / 24, time: 0)
        var t = 0.0
        for _ in 0..<8 {
            t += 1.0 / 24
            _ = levels.step(nil, dt: 1.0 / 24, time: t)
        }
        XCTAssertEqual(levels.pulse, 0)
    }

    func test_bandsAreMirroredBassRightTrebleLeft() {
        XCTAssertEqual(Ring.mirrored(0, count: 128), 0)
        XCTAssertEqual(Ring.mirrored(64, count: 128), 63)
        XCTAssertEqual(Ring.mirrored(1, count: 128), Ring.mirrored(127, count: 128))
        XCTAssertEqual(Ring.mirrored(48, count: 96), 63)
        for i in 0..<128 {
            XCTAssertLessThan(Ring.mirrored(i, count: 128), Ring.bands)
        }
    }

    func test_atRestTheRingsAreCirclesJustOutsideTheRecord() {
        for outer in [false, true] {
            let base = outer ? 1.08 : 1.045
            for k in Ring.knots(.rest, outer: outer, time: 123.4) {
                XCTAssertEqual(Double(hypot(k.x, k.y)), base, accuracy: base * 0.021)
            }
        }
    }

    func test_loudMusicPushesTheTightRingOut() {
        var levels = Ring.Levels()
        levels.level = [Double](repeating: 1, count: Ring.bands)
        let far = Ring.knots(levels, outer: false, time: 0).map { Double(hypot($0.x, $0.y)) }
        XCTAssertEqual(far.min() ?? 0, 1.045 * 0.98 + 0.42, accuracy: 0.01)
        XCTAssertLessThan(far.max() ?? 9, 1.045 * 1.021 + 0.42)
    }

    func test_theCurveRunsThroughTheKnotsAtScale() {
        let knots = Ring.knots(.rest, outer: false, time: 0)
        let path = Ring.curve(knots, centre: CGPoint(x: 100, y: 100), radius: 50)
        let box = path.boundingBoxOfPath
        XCTAssertEqual(box.midX, 100, accuracy: 2)
        XCTAssertEqual(box.width, 2 * 50 * 1.045, accuracy: 4)
    }

    func test_ticksSplitIntoTwelveMajorAndEightyFourOthers() {
        let major = Ring.ticks(.rest, major: true, time: 0, centre: .zero, radius: 100)
        let minor = Ring.ticks(.rest, major: false, time: 0, centre: .zero, radius: 100)
        var counts = [0, 0]
        major.applyWithBlock { if $0.pointee.type == .moveToPoint { counts[0] += 1 } }
        minor.applyWithBlock { if $0.pointee.type == .moveToPoint { counts[1] += 1 } }
        XCTAssertEqual(counts, [12, 84])
        XCTAssertEqual(Double(major.boundingBoxOfPath.maxX), 100 * (Ring.tickRadius + 0.025), accuracy: 0.5)
    }

    func test_sparksScatterAsThePCsDo() {
        var scatter = Ring.Scatter()
        XCTAssertEqual(scatter.next(), 0.5210364460945129, accuracy: 1e-12)
        XCTAssertEqual(scatter.next(), 0.49316245317459106, accuracy: 1e-12)
        var fresh = Ring.Scatter()
        let sparks = fresh.beat()
        XCTAssertEqual(sparks.count, 9)
        for spark in sparks {
            XCTAssert((1.02...1.07).contains(spark.radius))
            XCTAssert((1.05...2.23).contains(spark.life))
            let later = spark.place(after: 1)
            XCTAssertEqual(Double(hypot(later.x, later.y)), spark.radius + spark.speed, accuracy: 1e-9)
        }
    }

    func test_theGlowAndSwellFollowTheMusic() {
        XCTAssertEqual(Ring.glow(.rest), 0.06, accuracy: 1e-12)
        XCTAssertEqual(Ring.swell(.rest), 1, accuracy: 1e-12)
        let still = Ring.still()
        XCTAssertGreaterThan(Ring.glow(still), 0.12)
        XCTAssertGreaterThan(Ring.swell(still), 1)
        XCTAssertLessThan(Ring.swell(still), 1.05)
    }
}
