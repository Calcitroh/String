import SwiftUI
import UIKit

/// String's type on the phone: headings in capitals with wide spacing, like the PC's labels, in SF Pro Condensed;
/// text in SF Pro; numbers in Cascadia Mono, as on the PC. Sizes follow the phone's Text Size setting. Cascadia Mono
/// and its licence are in Resources/Fonts.
enum Typeface {
    /// The heading face: SF Pro Condensed Semibold, built into the phone (it covers every script a title may use).
    @MainActor static func heading(_ size: CGFloat) -> Font {
        .system(size: scaled(size), weight: .semibold).width(.condensed)
    }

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
