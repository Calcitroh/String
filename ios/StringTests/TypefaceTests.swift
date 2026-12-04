@testable import StringPhone
import UIKit
import XCTest

final class TypefaceTests: XCTestCase {
    func test_headingFromArguments() {
        XCTAssertEqual(Heading.from(arguments: ["app", "-heading", "barlow"]), .barlow)
        XCTAssertEqual(Heading.from(arguments: ["app", "-heading", "ddin"]), .ddin)
        XCTAssertEqual(Heading.from(arguments: ["app", "-heading", "sf"]), .sf)
        XCTAssertEqual(Heading.from(arguments: ["app"]), .sf)
        XCTAssertEqual(Heading.from(arguments: ["app", "-heading", "comic"]), .sf)
        XCTAssertEqual(Heading.from(arguments: ["app", "-heading"]), .sf)
        XCTAssertEqual(Heading.allCases.map(\.rawValue), ["sf", "barlow", "ddin"])
    }

    /// The PostScript names, read from each file's name table when it was downloaded.
    func test_bundledFontsLoad() {
        for name in ["BarlowSemiCondensed-SemiBold", "D-DIN-Bold", "CascadiaMono-Regular"] {
            XCTAssertNotNil(UIFont(name: name, size: 17), "\(name) is not in the app")
        }
    }

    /// Each bundled font travels with its licence, as the SIL Open Font License asks.
    func test_everyFontHasItsLicence() throws {
        for name in ["Barlow-OFL", "D-DIN-OFL", "CascadiaMono-OFL"] {
            let url = try XCTUnwrap(Bundle.main.url(forResource: name, withExtension: "txt"), "\(name).txt is missing")
            let text = try String(contentsOf: url, encoding: .utf8)
            XCTAssertTrue(text.contains("SIL OPEN FONT LICENSE Version 1.1"), "\(name).txt is not the OFL")
        }
    }
}
