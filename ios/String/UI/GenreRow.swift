import SwiftUI

/// Home's Genres row, as the PC's (`ui/genre_row.rs`): a dark button per genre, biggest first, its song count fainter
/// beside it; a tap plays that genre shuffled. The first twelve show, More genres shows the rest.
struct GenreRow: View {
    let genres: [Genres.Genre]
    let tint: Tint
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @State private var all = false

    static let shown = 12

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            SectionHeading("Genres")
            Flow(spacing: 8) {
                ForEach(all ? genres : Array(genres.prefix(Self.shown))) { genre in
                    Button {
                        player?.playShuffled(genre.songs, context: .genre(genre.name))
                    } label: {
                        HStack(spacing: 8) {
                            Text(genre.name)
                                .font(Typeface.ui(13))
                                .foregroundStyle(Palette.text.color)
                                .lineLimit(1)
                            Text(verbatim: "\(genre.songs.count)")
                                .font(Typeface.mono(10.5))
                                .foregroundStyle(Palette.faint.color)
                        }
                        .padding(.horizontal, 13)
                        .frame(height: 32)
                        .background(RoundedRectangle(cornerRadius: 3).fill(Palette.panel2.color))
                        .overlay(RoundedRectangle(cornerRadius: 3).strokeBorder(Palette.hair2.color, lineWidth: 1))
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("\(genre.name), \(songCount(genre.songs.count))")
                    .accessibilityHint("Plays the genre shuffled")
                }
                if genres.count > Self.shown {
                    Button(all ? "Fewer genres" : "More genres") {
                        all.toggle()
                    }
                    .font(Typeface.mono(11))
                    .foregroundStyle(Palette.faint.color)
                    .frame(height: 32)
                    .buttonStyle(.plain)
                }
            }
        }
    }
}

/// Lays its views out in rows, as many as fit across, each row starting at the left.
struct Flow: Layout {
    var spacing: CGFloat = 8

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        arrange(subviews, width: proposal.width ?? .infinity).size
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let places = arrange(subviews, width: bounds.width).places
        for (view, at) in zip(subviews, places) {
            view.place(at: CGPoint(x: bounds.minX + at.x, y: bounds.minY + at.y), proposal: .unspecified)
        }
    }

    private func arrange(_ subviews: Subviews, width: CGFloat) -> (places: [CGPoint], size: CGSize) {
        var places: [CGPoint] = []
        var x: CGFloat = 0
        var y: CGFloat = 0
        var row: CGFloat = 0
        var widest: CGFloat = 0
        for view in subviews {
            let size = view.sizeThatFits(.unspecified)
            if x > 0, x + size.width > width {
                x = 0
                y += row + spacing
                row = 0
            }
            places.append(CGPoint(x: x, y: y))
            widest = max(widest, x + size.width)
            x += size.width + spacing
            row = max(row, size.height)
        }
        return (places, CGSize(width: widest, height: y + row))
    }
}
