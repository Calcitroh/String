import SwiftUI

/// Home until the library arrives: String's name over a hairline with a dot of the tint.
struct HomePlaceholder: View {
    var tint: Tint = .mono

    var body: some View {
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            VStack(spacing: 18) {
                Text("String")
                    .font(.system(size: 34, weight: .semibold))
                    .foregroundStyle(Palette.text.color)
                ZStack {
                    Rectangle()
                        .fill(Palette.hair2.color)
                        .frame(width: 120, height: 1)
                    Circle()
                        .fill(tint.rgba.color)
                        .frame(width: 2, height: 2)
                }
                Text("Nothing here yet.")
                    .font(.system(size: 15))
                    .foregroundStyle(Palette.muted.color)
            }
        }
    }
}
