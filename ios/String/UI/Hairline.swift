import SwiftUI

/// A one-point hairline, white at a low opacity.
struct Rule: View {
    var color: RGBA = Palette.hair2

    var body: some View {
        Rectangle()
            .fill(color.color)
            .frame(height: 1)
    }
}

/// A panel as String draws them: a near-black fill inside a hairline, square corners.
struct HairlinePanel<Content: View>: View {
    private let content: Content

    init(@ViewBuilder content: () -> Content) {
        self.content = content()
    }

    var body: some View {
        content
            .padding(16)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.panel.color)
            .overlay(Rectangle().strokeBorder(Palette.hair.color, lineWidth: 1))
    }
}

/// A quiet button: capitals in the heading face inside a hairline, like the PC's OPEN and NOT NOW. `strong` is the one
/// that does what the panel is for: white words in a brighter line, so it never reads like Cancel beside it.
struct OutlineButton: View {
    let title: String
    var strong = false
    var action: () -> Void = {}

    var body: some View {
        Button(action: action) {
            HeadingText(title, size: 11, color: strong ? Palette.text : Palette.secondary)
                .padding(.horizontal, 14)
                .frame(height: 34)
                .background(strong ? Palette.bg2.color : .clear)
                .overlay(Rectangle().strokeBorder((strong ? Palette.muted : Palette.hair3).color, lineWidth: 1))
        }
        .buttonStyle(.plain)
    }
}
