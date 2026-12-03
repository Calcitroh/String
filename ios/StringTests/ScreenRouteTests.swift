@testable import StringPhone
import XCTest

final class ScreenRouteTests: XCTestCase {
    func test_routeFromLaunchArguments() {
        XCTAssertEqual(ScreenRoute.from(arguments: ["app"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "about"]), .about)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "nope"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen"]), .home)
    }
}
