import SwiftUI

/// The quiet line under Home's library size when the phone can't reach String on the PC: small and faint, so the
/// library stays the first thing seen, and saying which copy is showing.
struct AwayLine: View {
    let text: String

    var body: some View {
        Text(text)
            .font(Typeface.ui(12))
            .foregroundStyle(Palette.muted.color)
            .fixedSize(horizontal: false, vertical: true)
            .padding(.top, 2)
    }
}
