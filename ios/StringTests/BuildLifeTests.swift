import XCTest

@testable import StringPhone

final class BuildLifeTests: XCTestCase {
    private let utc = TimeZone(identifier: "UTC")!
    /// Eight hours behind UTC in December: an evening build there is already the next day in UTC.
    private let pacific = TimeZone(identifier: "America/Los_Angeles")!
    private let berlin = TimeZone(identifier: "Europe/Berlin")!

    private func day(_ text: String) -> Date {
        ISO8601DateFormatter().date(from: text)!
    }

    func test_readsTheBuildDate() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-04"], arguments: []))
        XCTAssertEqual(life.made, day("2026-12-04T00:00:00Z"))
        XCTAssertEqual(life.until, day("2027-03-04T00:00:00Z"))
    }

    func test_noDateMeansNoLife() {
        XCTAssertNil(BuildLife.from(info: [:], arguments: []))
        XCTAssertNil(BuildLife.from(info: ["StringBuildDate": ""], arguments: []))
        XCTAssertNil(BuildLife.from(info: ["StringBuildDate": "4 Dec"], arguments: []))
        XCTAssertNil(BuildLife.from(info: [:], arguments: ["-build-date"]))
    }

    func test_theLaunchArgumentWins() throws {
        let life = try XCTUnwrap(
            BuildLife.from(info: ["StringBuildDate": "2026-12-04"], arguments: ["-build-date", "2026-01-10"]))
        XCTAssertEqual(life.made, day("2026-01-10T00:00:00Z"))
    }

    func test_warnsFromFourteenDaysBefore() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-04"], arguments: []))
        XCTAssertNil(life.warning(now: day("2027-02-17T23:59:59Z"), zone: utc))
        XCTAssertEqual(
            life.warning(now: day("2027-02-18T00:00:00Z"), zone: utc),
            "This test build stops working on 4 Mar. Start a new build before then.")
    }

    func test_versionLine() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-04"], arguments: []))
        XCTAssertEqual(
            BuildLife.versionLine(version: "0.1.0", build: "12", life: life, zone: utc),
            "Version 0.1.0 (12) · made 4 Dec 2026 · good until 4 Mar 2027")
        XCTAssertEqual(BuildLife.versionLine(version: "0.1.0", build: "1", life: nil), "Version 0.1.0 (1)")
    }

    /// A build made at 7:30 pm on 4 December on the US west coast is 03:30 on 5 December in UTC.
    func test_readsTheBuildMoment() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-05T03:30:00Z"], arguments: []))
        XCTAssertEqual(life.made, day("2026-12-05T03:30:00Z"))
        XCTAssertEqual(life.until, day("2027-03-05T03:30:00Z"))
    }

    func test_daysShowInThePhonesOwnZone() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-05T03:30:00Z"], arguments: []))
        XCTAssertEqual(
            BuildLife.versionLine(version: "0.1.0", build: "7", life: life, zone: pacific),
            "Version 0.1.0 (7) · made 4 Dec 2026 · good until 4 Mar 2027")
        XCTAssertEqual(
            BuildLife.versionLine(version: "0.1.0", build: "7", life: life, zone: berlin),
            "Version 0.1.0 (7) · made 5 Dec 2026 · good until 5 Mar 2027")
    }

    func test_theWarningStartsFourteenDaysBeforeTheMoment() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-05T03:30:00Z"], arguments: []))
        XCTAssertNil(life.warning(now: day("2027-02-19T03:29:59Z"), zone: pacific))
        XCTAssertEqual(
            life.warning(now: day("2027-02-19T03:30:00Z"), zone: pacific),
            "This test build stops working on 4 Mar. Start a new build before then.")
    }
}
