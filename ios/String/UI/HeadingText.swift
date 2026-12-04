import SwiftUI

/// A heading as String sets them: capitals, widely spaced, in the heading face.
struct HeadingText: View {
    let text: String
    var size: CGFloat = 12
    var color: RGBA = Palette.text

    init(_ text: String, size: CGFloat = 12, color: RGBA = Palette.text) {
        self.text = text
        self.size = size
        self.color = color
    }

    var body: some View {
        Text(text.uppercased())
            .font(Typeface.heading.font(size))
            .tracking(size * 0.22)
            .foregroundStyle(color.color)
            .lineLimit(1)
    }
}

/// A section's name with a hairline running on after it, as the PC heads its rows ("PLAYED LATELY ———").
struct SectionHeading: View {
    let text: String
    var count: String?

    init(_ text: String, count: String? = nil) {
        self.text = text
        self.count = count
    }

    var body: some View {
        HStack(spacing: 10) {
            HeadingText(text, size: 12)
            if let count {
                Text(count)
                    .font(Typeface.mono(11))
                    .foregroundStyle(Palette.faint.color)
            }
            Rule()
        }
    }
}
