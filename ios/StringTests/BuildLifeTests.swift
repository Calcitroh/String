import XCTest

@testable import StringPhone

final class BuildLifeTests: XCTestCase {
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
        XCTAssertNil(life.warning(now: day("2027-02-17T23:59:59Z")))
        XCTAssertEqual(
            life.warning(now: day("2027-02-18T00:00:00Z")),
            "This test build stops working on 4 Mar. Start a new build before then.")
    }

    func test_versionLine() throws {
        let life = try XCTUnwrap(BuildLife.from(info: ["StringBuildDate": "2026-12-04"], arguments: []))
        XCTAssertEqual(
            BuildLife.versionLine(version: "0.1.0", build: "12", life: life),
            "Version 0.1.0 (12) · made 4 Dec 2026 · good until 4 Mar 2027")
        XCTAssertEqual(BuildLife.versionLine(version: "0.1.0", build: "1", life: nil), "Version 0.1.0 (1)")
    }
}
