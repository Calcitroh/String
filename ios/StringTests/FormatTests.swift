@testable import StringPhone
import XCTest

/// Times and lengths read the way String writes them: theme.rs `time` and screens/stats.rs `duration`.
final class FormatTests: XCTestCase {
    func test_clockIsMinutesAndSeconds() {
        XCTAssertEqual(clock(0), "0:00")
        XCTAssertEqual(clock(5), "0:05")
        XCTAssertEqual(clock(187.9), "3:07")
        XCTAssertEqual(clock(3723), "62:03")
        XCTAssertEqual(clock(-4), "0:00")
    }

    func test_lengthInWords() {
        XCTAssertEqual(length(0, short: false), "0 min")
        XCTAssertEqual(length(30, short: false), "< 1 min")
        XCTAssertEqual(length(2820, short: false), "47 min")
        XCTAssertEqual(length(3600, short: false), "1 hr")
        XCTAssertEqual(length(4320, short: false), "1 hr 12 min")
    }

    func test_lengthShort() {
        XCTAssertEqual(length(0, short: true), "0m")
        XCTAssertEqual(length(30, short: true), "<1m")
        XCTAssertEqual(length(4320, short: true), "1h 12m")
    }

    /// Sizes as iPhone Storage writes them: decimal megabytes and gigabytes.
    func test_sizeOnThePhone() {
        XCTAssertEqual(size(0), "0 MB")
        XCTAssertEqual(size(400_000), "< 1 MB")
        XCTAssertEqual(size(820_400_000), "820 MB")
        XCTAssertEqual(size(4_249_000_000), "4.2 GB")
        XCTAssertEqual(size(12_000_000_000), "12 GB")
    }
}
