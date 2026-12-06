import SwiftUI

/// Stats, as String's Stats page on the PC: the four periods with their totals, the chart of the one picked, when you
/// listen by hour, and your top artists and songs. All of it counted on the PC (your phone's plays reach it through
/// Navidrome); this page only reads it.
struct StatsScreen: View {
    let store: StatsStore
    let library: Library
    /// String on the PC, for its pairing; nil for the mockups.
    var hub: LibraryStore?
    var back: () -> Void = {}
    var open: (Place) -> Void = { _ in }
    /// Now Playing, the queue or Lyrics is over the page: it doesn't ask the PC while out of sight.
    var covered = false
    @Environment(\.scenePhase) private var phase
    @State private var kind = ListeningStats.Kind.week
    @State private var more: Set<Bool> = []

    private var tint: Tint { library.tint }
    private var coverTint: Tint? { library.art == .tinted ? library.tint : nil }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 18) {
                BackButton(action: back)
                VStack(alignment: .leading, spacing: 6) {
                    HeadingText("Stats", size: 22)
                    Text((store.stats?.heading ?? "Your listening, counted by String on your PC").uppercased())
                        .font(Typeface.mono(11))
                        .foregroundStyle(Palette.faint.color)
                }
                if let stats = store.stats {
                    full(stats)
                } else {
                    waiting
                }
                footer
            }
            .padding(.horizontal, 18)
            .padding(.top, 14)
            .padding(.bottom, 28)
        }
        .scrollIndicators(.hidden)
        .task(id: phase == .active && !covered) {
            // While the page is in sight, a fresh copy now and then a minute apart (the PC makes it in a moment); out
            // of sight, covered or locked, nothing is asked and an ask on its way stops.
            guard phase == .active, !covered else {
                store.cancel()
                return
            }
            while !Task.isCancelled {
                store.refresh(pairing: hub?.pairing)
                try? await Task.sleep(for: .seconds(60))
            }
            store.cancel()
        }
    }

    @ViewBuilder private func full(_ stats: ListeningStats) -> some View {
        tiles(stats)
        switcher
        if let found = stats.period(kind) {
            // A copy from an earlier day has no "now" to light.
            let period = store.upToDate ? found : found.withoutNow
            if (stats.period(.all)?.total ?? period.total) <= 0 {
                Text("Play something: the time you spend listening adds up here, with your top artists and songs.")
                    .font(Typeface.ui(14))
                    .foregroundStyle(Palette.muted.color)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                StatsPanel {
                    ChartPanel(period: period, kind: kind, tint: tint)
                }
                if period.total > 0 {
                    StatsPanel {
                        HourStrip(hours: period.hours, tint: tint)
                    }
                    ranks(period, artists: true)
                    ranks(period, artists: false)
                }
            }
        }
    }

    /// Today, this week, this month and this year in two columns: the total, and the one before. A tap shows it.
    private func tiles(_ stats: ListeningStats) -> some View {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
            ForEach([ListeningStats.Kind.day, .week, .month, .year], id: \.self) { k in
                let period = stats.period(k)
                let picked = k == kind
                // A copy from an earlier day says which day, week, month and year it counted, never "Today".
                let current = store.upToDate
                Button {
                    kind = k
                } label: {
                    VStack(alignment: .leading, spacing: 5) {
                        HeadingText(
                            current ? k.title : period.map { ListeningStats.name($0, kind: k) } ?? k.title,
                            size: 10.5, color: picked ? Palette.text : Palette.muted)
                        Text(length(period?.total ?? 0, short: false))
                            .font(Typeface.ui(19, .semibold))
                            .foregroundStyle(Palette.text.color)
                            .lineLimit(1)
                            .minimumScaleFactor(0.8)
                        Text(verbatim: "\(current ? k.before : k.earlier) \(length(period?.previous ?? 0, short: false))")
                            .font(Typeface.mono(10.5))
                            .foregroundStyle(Palette.faint.color)
                            .lineLimit(1)
                    }
                    .padding(.horizontal, 13)
                    .padding(.vertical, 12)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(picked ? tint.rgba.color.opacity(0.06) : Palette.bg2.color)
                    .overlay(
                        Rectangle().strokeBorder(
                            picked ? tint.rgba.color.opacity(0.35) : Palette.hair2.color, lineWidth: 1))
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityAddTraits(picked ? .isSelected : [])
            }
        }
    }

    /// Day, Week, Month, Year and All: the PC's row of periods under the tiles.
    private var switcher: some View {
        HStack(spacing: 0) {
            ForEach(ListeningStats.Kind.allCases, id: \.self) { k in
                let picked = k == kind
                Button {
                    kind = k
                } label: {
                    HeadingText(k.tab, size: 10.5, color: picked ? Palette.text : Palette.muted)
                        .frame(maxWidth: .infinity)
                        .frame(height: 30)
                        .background(picked ? tint.rgba.color.opacity(0.14) : .clear)
                        .overlay(
                            Rectangle().strokeBorder(picked ? tint.rgba.color.opacity(0.35) : .clear, lineWidth: 1))
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(k.title)
                .accessibilityAddTraits(picked ? .isSelected : [])
            }
        }
        .padding(2)
        .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
    }

    /// Top artists or Top songs: ten rows, all that came with Show all.
    @ViewBuilder private func ranks(_ period: ListeningStats.Period, artists: Bool) -> some View {
        let count = artists ? period.artists.count : period.songs.count
        if count > 0 {
            let shown = more.contains(artists) ? count : min(count, 10)
            let most = artists ? period.artists.map(\.seconds).max() ?? 1 : period.songs.map(\.seconds).max() ?? 1
            StatsPanel {
                VStack(alignment: .leading, spacing: 4) {
                    HStack {
                        HeadingText(artists ? "Top artists" : "Top songs", size: 12)
                        Spacer()
                        if count > 10 {
                            Button(more.contains(artists) ? "Show fewer" : "Show all \(count)") {
                                if more.contains(artists) {
                                    more.remove(artists)
                                } else {
                                    more.insert(artists)
                                }
                            }
                            .font(Typeface.mono(10.5))
                            .foregroundStyle(Palette.muted.color)
                            .buttonStyle(.plain)
                        }
                    }
                    .padding(.bottom, 6)
                    if artists {
                        ForEach(Array(period.artists.prefix(shown).enumerated()), id: \.offset) { i, artist in
                            artistRow(artist, place: i, most: most)
                        }
                    } else {
                        let playable = period.songs.compactMap { $0.id.flatMap(library.song) }.map(\.id)
                        ForEach(Array(period.songs.prefix(shown).enumerated()), id: \.offset) { i, song in
                            songRow(song, place: i, most: most, playable: playable)
                        }
                    }
                }
            }
        }
    }

    @ViewBuilder private func artistRow(_ artist: ListeningStats.ArtistRank, place: Int, most: Double) -> some View {
        let known = artist.key.flatMap { key in library.artists.first { $0.key == key } }
        let row = RankRow(
            place: place, title: artist.name.isEmpty ? "Unknown artist" : artist.name, subtitle: nil,
            seconds: artist.seconds, most: most, live: known != nil, round: true, tint: tint
        ) {
            if let cover = known?.songs.first.flatMap(library.song)?.albumKey {
                CoverImage(seed: cover, tint: coverTint)
            } else {
                Palette.raised.color
            }
        }
        if let known {
            Button {
                open(.artist(known.key))
            } label: {
                row
            }
            .buttonStyle(.plain)
            .accessibilityHint("Opens the artist")
        } else {
            row
        }
    }

    @ViewBuilder private func songRow(
        _ rank: ListeningStats.SongRank, place: Int, most: Double, playable: [String]
    ) -> some View {
        let song = rank.id.flatMap(library.song)
        let row = RankRow(
            place: place, title: rank.title, subtitle: rank.artist, seconds: rank.seconds, most: most,
            live: song != nil, round: false, tint: tint
        ) {
            if let song {
                CoverImage(seed: song.albumKey, tint: coverTint)
            } else {
                Palette.raised.color
            }
        }
        if let song, let index = playable.firstIndex(of: song.id) {
            row.plays(playable, from: index, context: .top)
                .accessibilityAddTraits(.isButton)
                .accessibilityHint("Plays your top songs from here")
        } else {
            row
        }
    }

    /// Before the first copy has come from the PC.
    private var waiting: some View {
        VStack(alignment: .leading, spacing: 16) {
            Record(seed: "string", tint: .mono)
                .frame(width: 180, height: 180)
                .opacity(0.4)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 12)
                .accessibilityHidden(true)
            if store.state == .loading {
                Text("Getting your listening from String on your PC…")
                    .font(Typeface.ui(14))
                    .foregroundStyle(Palette.secondary.color)
            }
        }
    }

    /// Why the PC didn't answer (with Try again), and when the copy shown was counted: both, when both apply.
    private var footer: some View {
        VStack(alignment: .leading, spacing: 10) {
            if case .away(let words) = store.state {
                AwayLine(text: words)
                if hub?.pairing != nil {
                    OutlineButton(title: "Try again") {
                        store.refresh(pairing: hub?.pairing, fresh: 0)
                    }
                }
            }
            if let at = store.at, hub != nil {
                Text(verbatim: "Counted on your PC · updated \(LibraryStore.when(at, now: Date()))")
                    .font(Typeface.mono(10.5))
                    .foregroundStyle(Palette.faint.color)
            }
        }
    }
}

/// Stats' panels sit a shade darker than the other pages', as on the PC, so the bars carry the page.
private struct StatsPanel<Content: View>: View {
    @ViewBuilder let content: () -> Content

    var body: some View {
        content()
            .padding(.horizontal, 16)
            .padding(.vertical, 15)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Palette.bg2.color)
            .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
    }
}

/// The chart's panel: what the bars are, the period's total with what came from the phone and Spotify, and the bars.
/// A tapped bar says its time where the total was.
private struct ChartPanel: View {
    let period: ListeningStats.Period
    let kind: ListeningStats.Kind
    let tint: Tint
    @State private var touched: Int?

    private var note: String {
        if let touched, period.units.indices.contains(touched) {
            let unit = period.units[touched]
            return "\(ListeningStats.long(unit, kind: kind)) · \(length(unit.seconds, short: false))"
        }
        var words = "\(length(period.total, short: false)) in all"
        if period.phone > 0 {
            words += " · \(length(period.phone, short: false)) on your phone"
        }
        if period.spotify > 0 {
            words += " · \(length(period.spotify, short: false)) from Spotify"
        }
        return words
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 5) {
            HeadingText(kind.chart, size: 12)
            Text(note)
                .font(Typeface.mono(10.5))
                .foregroundStyle((touched == nil ? Palette.faint : Palette.secondary).color)
                .fixedSize(horizontal: false, vertical: true)
            Bars(period: period, kind: kind, tint: tint, touched: touched) { hit in
                touched = hit == touched ? nil : hit
            }
            .frame(height: 190)
            .padding(.top, 8)
            .accessibilityElement()
                .accessibilityLabel("\(kind.chart): \(note)")
        }
        .onChange(of: kind) { touched = nil }
    }
}

/// The PC's bars: lines at a round step with their times on the left, a bar per hour, day or month in the tint, the
/// one that is now (or the one tapped) at full strength and glowing most, the tallest one's time over it.
private struct Bars: View {
    let period: ListeningStats.Period
    let kind: ListeningStats.Kind
    let tint: Tint
    let touched: Int?
    /// A tap on the bars: the one under it, or nil.
    var tap: (Int?) -> Void = { _ in }

    static let left: CGFloat = 34
    static let right: CGFloat = 2

    /// The bar under `x` on a chart `width` wide, or nil left of the bars (over the times).
    static func unit(at x: CGFloat, count: Int, width: CGFloat) -> Int? {
        let plot = width - left - right
        guard count > 0, plot > 0, x >= left - 4 else { return nil }
        let i = Int(((x - left) / (plot / CGFloat(count))).rounded(.down))
        return min(max(i, 0), count - 1)
    }

    var body: some View {
        let mono = Typeface.mono(10)
        let peakFont = Typeface.mono(10.5)
        let ink = tint.rgba.color
        let units = period.units
        let current = period.current
        let touched = touched
        let kind = kind
        Canvas { ctx, size in
            let plot = CGRect(
                x: Self.left, y: 16, width: max(1, size.width - Self.left - Self.right), height: max(1, size.height - 36))
            let most = units.map(\.seconds).max() ?? 0
            let (step, top, minutes) = ListeningStats.scale(most)
            func y(_ seconds: Double) -> CGFloat { plot.maxY - CGFloat(seconds / top) * plot.height }
            for tick in 0...Int((top / step).rounded()) {
                let value = Double(tick) * step
                let at = y(value)
                var line = Path()
                line.move(to: CGPoint(x: plot.minX, y: at))
                line.addLine(to: CGPoint(x: plot.maxX, y: at))
                ctx.stroke(line, with: .color((tick == 0 ? Palette.hair3 : Palette.hair).color), lineWidth: 1)
                ctx.draw(
                    Text(ListeningStats.tick(value, minutes: minutes)).font(mono).foregroundStyle(Palette.faint.color),
                    at: CGPoint(x: plot.minX - 8, y: at), anchor: .trailing)
            }
            let slot = plot.width / CGFloat(max(units.count, 1))
            let width = min(max(slot * 0.62, 2), 18)
            var peaked = false
            for (i, unit) in units.enumerated() {
                let x = plot.minX + (CGFloat(i) + 0.5) * slot
                let lit = touched.map { $0 == i } ?? (current == i)
                let h = plot.maxY - y(unit.seconds)
                if h >= 0.5 {
                    let bar = CGRect(x: x - width / 2, y: y(unit.seconds), width: width, height: h)
                    let rad = min(3, width / 2, h)
                    let shape = Path(
                        roundedRect: bar,
                        cornerRadii: RectangleCornerRadii(topLeading: rad, bottomLeading: 0, bottomTrailing: 0,
                                                          topTrailing: rad))
                    ctx.drawLayer { layer in
                        layer.addFilter(.shadow(color: ink.opacity(lit ? 0.38 : 0.14), radius: lit ? 7 : 4))
                        layer.fill(shape, with: .color(ink.opacity(lit ? 1 : 0.5)))
                    }
                    if unit.seconds == most, !peaked {
                        peaked = true
                        ctx.draw(
                            Text(length(most, short: true)).font(peakFont).foregroundStyle(Palette.secondary.color),
                            at: CGPoint(x: min(max(x, plot.minX + 14), plot.maxX - 14), y: bar.minY - 4),
                            anchor: .bottom)
                    }
                }
                let label = ListeningStats.label(unit, at: i, kind: kind)
                if !label.isEmpty {
                    ctx.draw(
                        Text(label).font(mono).foregroundStyle((lit ? Palette.secondary : Palette.faint).color),
                        at: CGPoint(x: x, y: size.height - 2), anchor: .bottom)
                }
            }
        }
        .overlay {
            GeometryReader { geo in
                Color.clear
                    .contentShape(Rectangle())
                    .onTapGesture(coordinateSpace: .local) { at in
                        tap(Self.unit(at: at.x, count: units.count, width: geo.size.width))
                    }
            }
        }
    }
}

/// When you listen, by hour of the day: 24 cells lit by how much was heard in each, 12 AM at the left.
private struct HourStrip: View {
    let hours: [Double]
    let tint: Tint

    private var most: Int? {
        let top = hours.max() ?? 0
        return top > 0 ? hours.firstIndex(of: top) : nil
    }

    var body: some View {
        let top = max(hours.max() ?? 0, 1)
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                HeadingText("When you listen", size: 12)
                Spacer(minLength: 8)
                if let most {
                    Text(verbatim: "MOST AT \(ListeningStats.long(.init(from: "", hour: most, seconds: 0), kind: .day))")
                        .font(Typeface.mono(10.5))
                        .foregroundStyle(Palette.faint.color)
                }
            }
            HStack(spacing: 2) {
                ForEach(0..<24, id: \.self) { h in
                    let share = h < hours.count ? hours[h] / top : 0
                    Rectangle()
                        .fill(share > 0 ? tint.rgba.color.opacity(0.1 + 0.85 * share) : Palette.panel2.color)
                        .shadow(color: tint.rgba.color.opacity(h == most ? 0.35 : 0), radius: 5)
                        .frame(height: 26)
                }
            }
            HStack(spacing: 0) {
                ForEach(["12a", "6a", "12p", "6p"], id: \.self) { label in
                    Text(label)
                        .font(Typeface.mono(10))
                        .foregroundStyle(Palette.faint.color)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(
            most.map { "When you listen: most at \(ListeningStats.long(.init(from: "", hour: $0, seconds: 0), kind: .day))" }
                ?? "When you listen")
    }
}

/// A row of Top artists or Top songs, as the PC draws them: the place, a picture (round for an artist), the name with
/// the artist under it, a thin bar as long as its share of the first one's time, and the time. Dimmer when the phone
/// has nothing to open or play for it.
private struct RankRow<Picture: View>: View {
    let place: Int
    let title: String
    let subtitle: String?
    let seconds: Double
    let most: Double
    let live: Bool
    let round: Bool
    let tint: Tint
    @ViewBuilder let picture: () -> Picture

    var body: some View {
        HStack(spacing: 12) {
            Text(verbatim: "\(place + 1)")
                .font(Typeface.mono(12))
                .foregroundStyle(Palette.faint.color)
                .frame(width: 20, alignment: .trailing)
            picture()
                .frame(width: 40, height: 40)
                .clipShape(round ? AnyShape(Circle()) : AnyShape(Rectangle()))
            VStack(alignment: .leading, spacing: 3) {
                Text(title)
                    .font(Typeface.ui(14, .semibold))
                    .foregroundStyle((live ? Palette.text : Palette.muted).color)
                    .lineLimit(1)
                if let subtitle {
                    Text(subtitle)
                        .font(Typeface.mono(10.5))
                        .foregroundStyle(Palette.faint.color)
                        .lineLimit(1)
                }
                GeometryReader { geo in
                    ZStack(alignment: .leading) {
                        Capsule().fill(Palette.panel2.color)
                        Capsule()
                            .fill(tint.rgba.color.opacity(live ? 0.75 : 0.35))
                            .frame(width: max(4, geo.size.width * min(1, seconds / max(most, 0.1))))
                            .shadow(color: tint.rgba.color.opacity(live ? 0.3 : 0.12), radius: 4)
                    }
                }
                .frame(height: 4)
                .padding(.top, 3)
            }
            Text(length(seconds, short: true))
                .font(Typeface.mono(12))
                .foregroundStyle((live ? Palette.secondary : Palette.faint).color)
                .fixedSize()
        }
        .padding(.vertical, 6)
        .contentShape(Rectangle())
        .accessibilityElement(children: .combine)
    }
}

/// Home's way into Stats: this week's time beside the week's days as small bars, today's lit.
struct ListeningCard: View {
    let store: StatsStore
    let tint: Tint
    var open: () -> Void = {}

    private var week: ListeningStats.Period? {
        store.stats?.period(.week)
    }

    private var line: String {
        guard let week else { return "From String on your PC" }
        guard store.upToDate else {
            // The PC hasn't been reached since: say which week this is and when it was counted.
            let when = store.at.map { " · counted \(LibraryStore.when($0, now: Date()))" } ?? ""
            return ListeningStats.name(week, kind: .week) + when
        }
        guard let previous = week.previous else { return "This week" }
        return "This week · last week \(length(previous, short: false))"
    }

    var body: some View {
        Button(action: open) {
            HStack(alignment: .center, spacing: 14) {
                VStack(alignment: .leading, spacing: 5) {
                    HeadingText("Your listening", size: 10.5, color: Palette.muted)
                    Text(week.map { length($0.total, short: false) } ?? "Stats")
                        .font(Typeface.ui(19, .semibold))
                        .foregroundStyle(Palette.text.color)
                        .lineLimit(1)
                    Text(line)
                        .font(Typeface.mono(10.5))
                        .foregroundStyle(Palette.faint.color)
                        .lineLimit(1)
                        .minimumScaleFactor(0.85)
                }
                Spacer(minLength: 8)
                if let week {
                    WeekBars(units: week.units.map(\.seconds), current: store.upToDate ? week.current : nil, tint: tint)
                        .frame(width: 88, height: 38)
                        .accessibilityHidden(true)
                }
                Image(systemName: "chevron.right")
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Palette.faint.color)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 12)
            .background(Palette.bg2.color)
            .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityHint("Opens Stats")
    }
}

/// A week's days as seven small bars on a hairline: today's at full strength, a day without listening a stub.
private struct WeekBars: View {
    let units: [Double]
    let current: Int?
    let tint: Tint

    var body: some View {
        let top = max(units.max() ?? 0, 1)
        HStack(alignment: .bottom, spacing: 5) {
            ForEach(Array(units.enumerated()), id: \.offset) { i, seconds in
                let lit = i == current
                if seconds > 0 {
                    UnevenRoundedRectangle(topLeadingRadius: 2, topTrailingRadius: 2)
                        .fill(tint.rgba.color.opacity(lit ? 1 : 0.45))
                        .shadow(color: tint.rgba.color.opacity(lit ? 0.4 : 0), radius: 4)
                        .frame(maxWidth: .infinity)
                        .frame(height: max(2, 36 * seconds / top))
                } else {
                    Rectangle()
                        .fill(Palette.hair3.color)
                        .frame(maxWidth: .infinity)
                        .frame(height: 1)
                }
            }
        }
        .frame(maxHeight: .infinity, alignment: .bottom)
    }
}
