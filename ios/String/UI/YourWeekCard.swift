import SwiftUI

/// Home's card for last week, as String on the PC sums it up in "Your week": the week pressed into one small record,
/// its dates and hours, the top artist and the new find. A tap plays the week's top songs; × puts it away until the
/// next week.
struct YourWeekCard: View {
    let week: ListeningStats.Week
    let library: Library
    let tint: Tint
    var play: ([String]) -> Void = { _ in }
    var dismiss: () -> Void = {}

    private static let dayNames = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]

    /// The week's top songs still in the library, the new find after them when it isn't one already.
    private var songs: [String] {
        var ids = week.songs.compactMap(\.id)
        if let found = week.newSong?.id, !ids.contains(found) { ids.append(found) }
        return ids.filter { library.song($0) != nil }
    }

    private var busiest: String {
        week.days.indices.contains(week.busiestDay) && week.days[week.busiestDay] > 0
            ? "Most on \(Self.dayNames[week.busiestDay])" : ""
    }

    private var change: String? {
        guard let previous = week.previous, previous > 0 else { return nil }
        let delta = week.total - previous
        guard abs(delta) >= 60 else { return "the same as the week before" }
        return "\(length(abs(delta), short: false)) \(delta > 0 ? "more" : "less") than the week before"
    }

    var body: some View {
        HStack(alignment: .center, spacing: 14) {
            Button {
                play(songs)
            } label: {
                HStack(alignment: .center, spacing: 14) {
                    WeekRecord(days: week.days, busiest: week.busiestDay, tint: tint)
                        .frame(width: 66, height: 66)
                        .accessibilityHidden(true)
                    VStack(alignment: .leading, spacing: 4) {
                        HeadingText("Your week · \(week.dates)", size: 10.5, color: Palette.muted)
                            .lineLimit(1)
                        Text(length(week.total, short: false))
                            .font(Typeface.ui(19, .semibold))
                            .foregroundStyle(Palette.text.color)
                            .lineLimit(1)
                        if let artist = week.artists.first {
                            Text(verbatim: "\(busiest.isEmpty ? "Top" : busiest) · \(artist.name)")
                                .font(Typeface.ui(13))
                                .foregroundStyle(Palette.secondary.color)
                                .lineLimit(1)
                        }
                        if let found = week.newSong {
                            Text(verbatim: "New find: \(found.title)")
                                .font(Typeface.mono(10.5))
                                .foregroundStyle(Palette.faint.color)
                                .lineLimit(1)
                        } else if let change {
                            Text(verbatim: change)
                                .font(Typeface.mono(10.5))
                                .foregroundStyle(Palette.faint.color)
                                .lineLimit(1)
                                .minimumScaleFactor(0.85)
                        }
                    }
                    Spacer(minLength: 0)
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(songs.isEmpty)
            .accessibilityElement(children: .combine)
            .accessibilityHint(songs.isEmpty ? "" : "Plays last week's top songs")
            Button(action: dismiss) {
                Image(systemName: "xmark")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Palette.faint.color)
                    .frame(width: 32, height: 32)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Put away until next week")
        }
        .padding(.leading, 14)
        .padding(.trailing, 6)
        .padding(.vertical, 12)
        .background(Palette.bg2.color)
        .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
    }
}

/// A week as one record, the way the PC's recap draws it: Monday on the outside, Sunday by the label, each day a band
/// of grooves as wide as its listening, the busiest day's band lit. Drawn once: nothing on it moves.
private struct WeekRecord: View {
    let days: [Double]
    let busiest: Int
    let tint: Tint

    var body: some View {
        Canvas { ctx, size in
            let r = min(size.width, size.height) / 2
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            func circle(_ radius: CGFloat) -> Path {
                Path(ellipseIn: CGRect(x: c.x - radius, y: c.y - radius, width: radius * 2, height: radius * 2))
            }
            ctx.fill(circle(r), with: .color(Palette.deep.color))
            ctx.stroke(circle(r - 0.5), with: .color(Palette.hair3.color), lineWidth: 1)
            let label = r * 0.3
            let edge = r * 0.93
            let room = edge - label - 1
            // A day without listening is still a thin band, so the seven always read as seven.
            let least = room * 0.035
            let total = max(days.reduce(0, +), 1)
            var outer = edge
            for (i, seconds) in days.prefix(7).enumerated() {
                let width = least + (room - least * 7) * CGFloat(seconds / total)
                let lit = i == busiest && seconds > 0
                let groove = (lit ? tint.rgba : Palette.muted).color.opacity(lit ? 0.85 : 0.3)
                var g = outer - 0.7
                while g > outer - width + 0.4 {
                    ctx.stroke(circle(g), with: .color(groove), lineWidth: 0.5)
                    g -= 1.3
                }
                outer -= width
                // The quiet line between two days.
                ctx.stroke(circle(outer), with: .color(Palette.bg.color), lineWidth: 0.8)
            }
            ctx.fill(circle(label), with: .color(tint.rgba.color.opacity(0.8)))
            ctx.fill(circle(max(1.2, r * 0.04)), with: .color(Palette.deep.color))
        }
    }
}
