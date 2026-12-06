import SwiftUI

extension EnvironmentValues {
    @Entry var openLyrics: @MainActor @Sendable () -> Void = {}
}

struct LyricsButton: View {
    @Environment(\.openLyrics) private var open

    var body: some View { QuietWord(title: "Lyrics") { open() } }
}

struct LyricsScreen: View {
    let song: Song
    let hub: LibraryStore?
    let stillPosition: Double
    /// The covers' tint, as on Now Playing: nil when covers show in their own colours.
    var coverTint: Tint?
    let close: () -> Void
    @Environment(\.scenePhase) private var phase
    @State private var answer: SongLyrics?
    @State private var problem: String?
    @State private var retry = 0

    private struct Load: Equatable {
        let active, reachable: Bool
        let retry: Int
        let shift: Double?
    }

    private var load: Load {
        var reachable = false
        if case .synced? = hub?.status { reachable = true }
        return Load(active: phase == .active, reachable: reachable, retry: retry, shift: hub?.lyricsShift(song.id))
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack {
                GlyphButton(symbol: "chevron.down", size: 17, color: Palette.secondary,
                            label: "Back to Now Playing", action: close)
                Spacer()
                HeadingText("Lyrics", size: 12, color: Palette.secondary)
                Spacer()
                Color.clear.frame(width: 38, height: 1)
            }
            .padding(.horizontal, 8)
            HStack(spacing: 18) {
                LyricsRecord(seed: song.albumKey, tint: coverTint)
                    .frame(width: 78, height: 78)
                    .accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 4) {
                    Text(song.title).font(Typeface.heading(24)).foregroundStyle(Palette.text.color)
                    Text(song.artist).font(Typeface.ui(15)).foregroundStyle(Palette.muted.color)
                }
                .lineLimit(2)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 22)
            .padding(.vertical, 12)
            Rule()
            if phase == .active, let answer, !answer.lines.isEmpty {
                if answer.status == .synced {
                    TimedLyrics(answer: answer, song: song.id, stillPosition: stillPosition)
                } else {
                    LyricsWords(answer: answer, active: nil, song: song.id, playing: false)
                }
            } else {
                VStack(alignment: .leading, spacing: 12) {
                    Text(problem ?? (answer?.status == SongLyrics.Status.none ? "No lyrics for this song" : "Looking for lyrics…"))
                        .font(Typeface.ui(18, .medium))
                        .foregroundStyle(Palette.secondary.color)
                    if problem != nil {
                        QuietWord(title: "Try again") { retry += 1 }
                    }
                }
                .padding(.horizontal, 24)
                .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .leading)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background(Palette.bg.color.ignoresSafeArea())
        .task(id: load) {
            if phase == .active { await read() }
        }
    }

    private func read() async {
        let away = "Lyrics come from String on your PC. They'll show here once it's reachable."
        guard let hub else { problem = away; return }
        problem = nil
        do {
            var result = try await hub.songLyrics(song.id, localOnly: true)
            try Task.checkCancellation()
            answer = result
            if result.status == .synced || result.status == .plain {
                // The words kept on the phone show at once; String is asked once more for a translation made since.
                // It may still be looking (another lookup on its way): asked again a few times while Lyrics is open.
                guard load.reachable else { return }
                for delay in [0, 2, 4, 8] {
                    if delay > 0 { try await Task.sleep(for: .seconds(delay)) }
                    guard let fresh = try? await hub.songLyrics(song.id, localOnly: true, recheckAfter: 60) else {
                        return
                    }
                    try Task.checkCancellation()
                    if fresh.status == .looking { continue }
                    if fresh.status == .synced || fresh.status == .plain, fresh != result { answer = fresh }
                    return
                }
                return
            }
            guard result.status == .looking || result.status == .unsearched else { return }
            // Like the PC, skipping out of Lyrics within 1.2 s never starts an online lookup.
            try await Task.sleep(for: .milliseconds(1200))
            for delay in [2, 4, 8, 8, 8, 8] {
                result = try await hub.songLyrics(song.id, localOnly: false)
                try Task.checkCancellation()
                if result.status != .looking {
                    answer = result
                    if result.status == .unsearched, result.lines.isEmpty { problem = away }
                    return
                }
                try await Task.sleep(for: .seconds(delay))
            }
            problem = "String is still looking for these lyrics."
        } catch {
            guard !Task.isCancelled else { return }
            switch error as? HubError {
            case .unexpected(502)?: problem = "String couldn't finish looking for lyrics."
            case .unexpected(404)?: problem = "This version of String on your PC couldn't provide lyrics."
            default: problem = away
            }
        }
    }
}

/// Now Playing's record, smaller, still turning while the song plays: it reads only whether the player plays, never
/// its position, so it doesn't redraw four times a second.
private struct LyricsRecord: View {
    let seed: String
    let tint: Tint?
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        Record(seed: seed, tint: tint, turning: player?.playing == true)
    }
}

/// Only synced words subscribe to the player's existing position updates.
private struct TimedLyrics: View {
    let answer: SongLyrics
    let song: String
    let stillPosition: Double
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        let now = player?.now
        LyricsWords(answer: answer, active: answer.lit(at: now?.position ?? stillPosition),
                    song: song, playing: now?.playing == true)
            .equatable()
    }
}

private struct LyricsWords: View, Equatable {
    let answer: SongLyrics
    let active: Int?
    let song: String
    let playing: Bool
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    nonisolated static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.song == rhs.song && lhs.active == rhs.active && lhs.playing == rhs.playing && lhs.answer == rhs.answer
    }

    var body: some View {
        GeometryReader { geo in
            let timed = answer.status == .synced
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 17) {
                        ForEach(answer.lines.indices, id: \.self) { i in
                            let line = answer.lines[i]
                            if timed {
                                Button {
                                    guard let player, player.now?.song.id == song,
                                          let time = answer.seekTime(for: i) else { return }
                                    player.seek(to: time)
                                    player.resume()
                                } label: {
                                    words(line, i).frame(maxWidth: .infinity, alignment: .leading)
                                        .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                                .accessibilityAddTraits(active == i ? .isSelected : [])
                                .id(i)
                            } else {
                                words(line, i)
                            }
                        }
                    }
                    .padding(.horizontal, 24)
                    .padding(.top, geo.size.height * (timed ? 0.38 : 0.12))
                    .padding(.bottom, geo.size.height * (timed ? 0.62 : 0.18))
                }
                .scrollIndicators(.hidden)
                .mask(LinearGradient(stops: [
                    .init(color: .clear, location: 0), .init(color: .white, location: 0.14),
                    .init(color: .white, location: 0.78), .init(color: .clear, location: 1),
                ], startPoint: .top, endPoint: .bottom))
                .onChange(of: active, initial: true) { before, after in
                    guard timed else { return }
                    withAnimation(playing && !reduceMotion && before != after ? .easeInOut(duration: 0.3) : nil) {
                        scroll.scrollTo(after ?? 0, anchor: UnitPoint(x: 0, y: 0.38))
                    }
                }
            }
        }
    }

    private func words(_ line: SongLyrics.Line, _ i: Int) -> some View {
        let lit = active == i
        let dim = i < (active ?? 0) ? Color(white: 0.38) : Palette.faint.color
        return VStack(alignment: .leading, spacing: 5) {
            Text(verbatim: line.text.isEmpty ? "♪" : line.text)
                .font(Typeface.ui(25, .semibold))
                .foregroundStyle(lit ? .white : (answer.status == .synced ? dim : Palette.secondary.color))
                .shadow(color: lit ? .white.opacity(0.27) : .clear, radius: 5)
                .multilineTextAlignment(.leading)
                .fixedSize(horizontal: false, vertical: true)
            // The PC's translation, half as big under the line, as String on the PC shows it: lighter while sung.
            if let translated = answer.translation(i) {
                Text(verbatim: translated)
                    .font(Typeface.ui(15))
                    .foregroundStyle((lit ? Palette.secondary : Palette.faint).color)
                    .multilineTextAlignment(.leading)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
