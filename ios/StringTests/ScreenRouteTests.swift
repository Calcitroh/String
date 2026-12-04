@testable import StringPhone
import XCTest

final class ScreenRouteTests: XCTestCase {
    func test_everyRouteParsesToItself() {
        for route in ScreenRoute.allCases {
            XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", route.rawValue]), route)
        }
        XCTAssertEqual(
            ScreenRoute.allCases.map(\.rawValue),
            ["home", "albums", "artists", "songs", "liked", "playlist", "album", "nowplaying", "queue", "search",
             "settings", "pair", "fonts"])
    }

    func test_unknownOrMissingOpensHome() {
        XCTAssertEqual(ScreenRoute.from(arguments: ["app"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "about"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen", "nope"]), .home)
        XCTAssertEqual(ScreenRoute.from(arguments: ["app", "-screen"]), .home)
    }

    /// The app shows the library String on the PC sent; only the screenshot run asks for the made-up one.
    func test_libraryComesFromThePCUnlessSampleIsAsked() {
        XCTAssertEqual(LibrarySource.from(arguments: ["app"]), .hub)
        XCTAssertEqual(LibrarySource.from(arguments: ["app", "-library", "sample"]), .sample)
        XCTAssertEqual(LibrarySource.from(arguments: ["app", "-screen", "home", "-library", "sample"]), .sample)
        XCTAssertEqual(LibrarySource.from(arguments: ["app", "-library", "other"]), .hub)
        XCTAssertEqual(LibrarySource.from(arguments: ["app", "-library"]), .hub)
    }
}
