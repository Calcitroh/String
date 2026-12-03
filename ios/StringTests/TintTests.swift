@testable import StringPhone
import XCTest

/// The tint follows the PC's `tint` setting the way native/string-app/src/theme.rs reads it.
final class TintTests: XCTestCase {
    func test_tintFromSetting() {
        XCTAssertEqual(Tint(setting: nil), .mono)
        XCTAssertEqual(Tint(setting: "arc"), .arc)
        XCTAssertEqual(Tint(setting: "ember"), .ember)
        XCTAssertEqual(Tint(setting: "forest"), .mono)
        XCTAssertEqual(Tint.mono.rgba, RGBA(236, 238, 242))
        XCTAssertEqual(Tint.arc.rgba, RGBA(120, 220, 255))
        XCTAssertEqual(Tint.ember.rgba, RGBA(255, 190, 112))
    }
}
