import SwiftUI

/// A colour as String keeps it: red, green, blue and opacity, each 0 to 255, not premultiplied.
struct RGBA: Equatable, Sendable {
    let r: UInt8
    let g: UInt8
    let b: UInt8
    let a: UInt8

    init(_ r: UInt8, _ g: UInt8, _ b: UInt8, a: UInt8 = 255) {
        self.r = r
        self.g = g
        self.b = b
        self.a = a
    }

    var color: Color {
        Color(.sRGB, red: Double(r) / 255, green: Double(g) / 255, blue: Double(b) / 255, opacity: Double(a) / 255)
    }
}

/// String's own palette, the colours of `STRING` in the PC's native/string-app/src/theme/themes.rs.
enum Palette {
    /// The page behind everything.
    static let bg = RGBA(5, 5, 6)
    static let bg2 = RGBA(8, 8, 10)
    static let panel = RGBA(11, 11, 13)
    static let panel2 = RGBA(16, 16, 19)
    static let raised = RGBA(22, 22, 26)
    /// A dim mark: an unpicked dot, a selection.
    static let ghost = RGBA(58, 58, 65)
    /// The tab bar and the player.
    static let deep = RGBA(4, 4, 5)
    /// Hairlines, faintest first: white at a low opacity (the PC keeps them premultiplied).
    static let hair = RGBA(255, 255, 255, a: 18)
    static let hair2 = RGBA(255, 255, 255, a: 31)
    static let hair3 = RGBA(255, 255, 255, a: 56)
    static let text = RGBA(233, 233, 236)
    static let secondary = RGBA(201, 201, 207)
    static let muted = RGBA(142, 142, 150)
    static let faint = RGBA(90, 90, 98)
}
