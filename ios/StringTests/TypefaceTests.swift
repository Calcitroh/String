@testable import StringPhone
import UIKit
import XCTest

final class TypefaceTests: XCTestCase {
    /// Headings are SF Pro, built into the phone; the one font the app carries is Cascadia Mono, for numbers.
    func test_theAppCarriesOnlyCascadiaMono() {
        XCTAssertEqual(Bundle.main.object(forInfoDictionaryKey: "UIAppFonts") as? [String], ["CascadiaMono-Regular.ttf"])
        for name in ["BarlowSemiCondensed-SemiBold.ttf", "D-DIN-Bold.otf", "Barlow-OFL.txt", "D-DIN-OFL.txt"] {
            XCTAssertNil(Bundle.main.url(forResource: name, withExtension: nil), "\(name) is still in the app")
        }
    }

    /// The PostScript name, read from the file's name table when it was downloaded.
    func test_cascadiaMonoLoads() {
        XCTAssertNotNil(UIFont(name: "CascadiaMono-Regular", size: 17), "Cascadia Mono is not in the app")
    }

    /// The bundled font travels with its licence, as the SIL Open Font License asks.
    func test_everyFontHasItsLicence() throws {
        for name in ["CascadiaMono-OFL"] {
            let url = try XCTUnwrap(Bundle.main.url(forResource: name, withExtension: "txt"), "\(name).txt is missing")
            let text = try String(contentsOf: url, encoding: .utf8)
            XCTAssertTrue(text.contains("SIL OPEN FONT LICENSE Version 1.1"), "\(name).txt is not the OFL")
        }
    }
}
