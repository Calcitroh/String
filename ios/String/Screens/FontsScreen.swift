import SwiftUI

/// Every heading candidate on one page, each in the same lines, so they can be compared side by side.
struct FontsScreen: View {
    var body: some View {
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            ScrollView {
                VStack(alignment: .leading, spacing: 34) {
                    ForEach(Heading.allCases, id: \.self) { face in
                        VStack(alignment: .leading, spacing: 12) {
                            Text(face.label)
                                .font(Typeface.mono(11))
                                .foregroundStyle(Palette.faint.color)
                            Sample(face: face, text: "Recently played", size: 13)
                            Sample(face: face, text: "Albums · 8", size: 13)
                            Text("Glass Harbour")
                                .font(face.font(30))
                                .foregroundStyle(Palette.text.color)
                            Sample(face: face, text: "12 songs · 47 min", size: 12, color: Palette.muted)
                            Rule(color: Palette.hair)
                        }
                    }
                }
                .padding(.horizontal, 18)
                .padding(.vertical, 20)
            }
        }
    }
}

/// A line in capitals in one heading face, spaced as String spaces its headings.
private struct Sample: View {
    let face: Heading
    let text: String
    let size: CGFloat
    var color: RGBA = Palette.text

    var body: some View {
        Text(text.uppercased())
            .font(face.font(size))
            .tracking(size * 0.22)
            .foregroundStyle(color.color)
    }
}
