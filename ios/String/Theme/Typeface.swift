import SwiftUI
import UIKit

/// The heading face. Only SF Pro until the fonts step brings the other candidates; the screenshot run picks one with
/// `-heading <name>`.
enum Heading: String, CaseIterable {
    case sf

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
        }
    }

    var label: String {
        switch self {
        case .sf: "SF Pro Condensed Semibold · Apple's, built in"
        }
    }
}

/// String's type on the phone: headings in capitals with wide spacing, like the PC's labels; text in SF Pro; numbers
/// in a monospaced face (the system's until Cascadia Mono comes with the fonts step). Sizes follow the phone's Text
/// Size setting.
enum Typeface {
    static let heading = Heading.from(arguments: ProcessInfo.processInfo.arguments)

    @MainActor static func ui(_ size: CGFloat, _ weight: Font.Weight = .regular) -> Font {
        .system(size: scaled(size), weight: weight)
    }

    @MainActor static func mono(_ size: CGFloat) -> Font {
        .system(size: scaled(size), weight: .regular, design: .monospaced)
    }

    /// A size as the phone's Text Size setting would have it: 17 points of body text become 23 at the largest.
    @MainActor static func scaled(_ size: CGFloat) -> CGFloat {
        UIFontMetrics.default.scaledValue(for: size)
    }
}
