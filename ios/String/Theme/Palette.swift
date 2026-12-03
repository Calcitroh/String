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

/// String's own palette. Still a stub: every colour black.
enum Palette {
    static let bg = RGBA(0, 0, 0)
    static let bg2 = RGBA(0, 0, 0)
    static let panel = RGBA(0, 0, 0)
    static let panel2 = RGBA(0, 0, 0)
    static let raised = RGBA(0, 0, 0)
    static let ghost = RGBA(0, 0, 0)
    static let deep = RGBA(0, 0, 0)
    static let hair = RGBA(0, 0, 0)
    static let hair2 = RGBA(0, 0, 0)
    static let hair3 = RGBA(0, 0, 0)
    static let text = RGBA(0, 0, 0)
    static let secondary = RGBA(0, 0, 0)
    static let muted = RGBA(0, 0, 0)
    static let faint = RGBA(0, 0, 0)
}
