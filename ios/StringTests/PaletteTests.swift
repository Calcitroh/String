@testable import StringPhone
import XCTest

/// The phone draws with the PC's colours exactly: `STRING` in native/string-app/src/theme/themes.rs.
final class PaletteTests: XCTestCase {
    func test_stringPaletteMatchesPC() {
        XCTAssertEqual(Palette.bg, RGBA(5, 5, 6))
        XCTAssertEqual(Palette.bg2, RGBA(8, 8, 10))
        XCTAssertEqual(Palette.panel, RGBA(11, 11, 13))
        XCTAssertEqual(Palette.panel2, RGBA(16, 16, 19))
        XCTAssertEqual(Palette.raised, RGBA(22, 22, 26))
        XCTAssertEqual(Palette.ghost, RGBA(58, 58, 65))
        XCTAssertEqual(Palette.deep, RGBA(4, 4, 5))
        XCTAssertEqual(Palette.hair, RGBA(255, 255, 255, a: 18))
        XCTAssertEqual(Palette.hair2, RGBA(255, 255, 255, a: 31))
        XCTAssertEqual(Palette.hair3, RGBA(255, 255, 255, a: 56))
        XCTAssertEqual(Palette.text, RGBA(233, 233, 236))
        XCTAssertEqual(Palette.secondary, RGBA(201, 201, 207))
        XCTAssertEqual(Palette.muted, RGBA(142, 142, 150))
        XCTAssertEqual(Palette.faint, RGBA(90, 90, 98))
    }
}
