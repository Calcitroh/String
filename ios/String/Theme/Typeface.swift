import SwiftUI
import UIKit

/// The heading face: the three candidates the person picks from on the review page. The screenshot run picks one with
/// `-heading <name>`; anything else is SF Pro.
enum Heading: String, CaseIterable {
    case sf, barlow, ddin

    static func from(arguments: [String]) -> Heading {
        guard let flag = arguments.firstIndex(of: "-heading"), flag + 1 < arguments.count else {
            return .sf
        }
        return Heading(rawValue: arguments[flag + 1]) ?? .sf
    }

    /// The face at `size` points, grown or shrunk with the phone's Text Size setting.
    @MainActor func font(_ size: CGFloat) -> Font {
        let size = Typeface.scaled(size)
        return switch self {
        case .sf: .system(size: size, weight: .semibold).width(.condensed)
        case .barlow: .custom("BarlowSemiCondensed-SemiBold", fixedSize: size)
        case .ddin: .custom("D-DIN-Bold", fixedSize: size)
        }
    }

    var label: String {
        switch self {
        case .sf: "SF Pro Condensed Semibold · Apple's, built in"
        case .barlow: "Barlow Semi Condensed SemiBold · SIL OFL"
        case .ddin: "D-DIN Bold · SIL OFL"
        }
    }
}

/// String's type on the phone: headings in capitals with wide spacing, like the PC's labels; text in SF Pro; numbers
/// in Cascadia Mono, as on the PC. Sizes follow the phone's Text Size setting. The bundled fonts and their licences
/// are in Resources/Fonts.
enum Typeface {
    static let heading = Heading.from(arguments: ProcessInfo.processInfo.arguments)

    @MainActor static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .system(size: scaled(size), weight: weight)
    }

    @MainActor static func mono(_ size: CGFloat) -> Font {
        .custom("CascadiaMono-Regular", fixedSize: scaled(size))
    }

    /// A size as the phone's Text Size setting would have it: 17 points of body text become 23 at the largest.
    /// Fonts are made with `fixedSize` from it, so the setting isn't applied twice.
    @MainActor static func scaled(_ size: CGFloat) -> CGFloat {
        UIFontMetrics.default.scaledValue(for: size)
    }
}
