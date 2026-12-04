import SwiftUI

/// String's round play button: a dark face inside a bright ring, with a soft glow in the tint.
struct PlayButton: View {
    var playing: Bool
    var size: CGFloat = 64
    var tint: Tint = .mono
    var action: () -> Void = {}

    var body: some View {
        Button(action: action) {
            ZStack {
                Circle()
                    .fill(Palette.raised.color)
                Circle()
                    .strokeBorder(Color.white.opacity(0.6), lineWidth: 1.2)
                Image(systemName: playing ? "pause.fill" : "play.fill")
                    .font(.system(size: size * 0.3, weight: .semibold))
                    .foregroundStyle(Palette.text.color)
                    .offset(x: playing ? 0 : size * 0.03)
            }
            .frame(width: size, height: size)
            .shadow(color: tint.rgba.color.opacity(0.3), radius: size * 0.2)
        }
        .buttonStyle(.plain)
        .accessibilityLabel(playing ? "Pause" : "Play")
    }
}

/// A plain glyph button in a muted grey: shuffle, previous, next, more.
struct GlyphButton: View {
    let symbol: String
    var size: CGFloat = 18
    var color: RGBA = Palette.secondary
    var label: String
    var action: () -> Void = {}

    var body: some View {
        Button(action: action) {
            Image(systemName: symbol)
                .font(.system(size: size, weight: .regular))
                .foregroundStyle(color.color)
                .frame(width: size * 2.2, height: size * 2.2)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}
