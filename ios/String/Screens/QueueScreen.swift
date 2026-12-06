import SwiftUI

/// The queue: what plays now, then Up next (what the player will really play, as the PC's queue drawer lists it) or
/// Recent (what this phone played lately; a tap plays from there).
struct QueueScreen: View {
    let library: Library
    let now: NowPlaying
    let liked: Set<String>
    /// What this phone played lately, newest first.
    var recent: [Song] = []
    var close: () -> Void = {}
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @State private var showing = Tab.next

    private enum Tab {
        case next, recent
    }

    /// The most Up next shows: a shuffled library can queue thousands.
    private static let most = 200

    /// The songs after the one playing, as the player will play them; for the mockup, the rest of its album.
    private var upNext: [(destination: PlayQueue.Destination, song: Song)] {
        guard let player else {
            let album = library.album(now.song.albumKey)?.songs ?? []
            return album.drop(while: { $0 != now.song.id }).dropFirst().enumerated().compactMap {
                index, id -> (destination: PlayQueue.Destination, song: Song)? in
                library.song(id).map { (destination: PlayQueue.Destination.index(index), song: $0) }
            }
        }
        return player.queue?.upcoming(in: library, limit: Self.most).compactMap {
            entry -> (destination: PlayQueue.Destination, song: Song)? in
            library.song(entry.song).map { (destination: entry.destination, song: $0) }
        } ?? []
    }

    var body: some View {
        let coverTint = library.art == .tinted ? library.tint : nil
        let next = upNext
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            VStack(alignment: .leading, spacing: 0) {
                HStack {
                    GlyphButton(symbol: "chevron.down", size: 17, color: Palette.secondary, label: "Close", action: close)
                        .offset(x: -10)
                    Spacer()
                }
                HeadingText("Queue", size: 22)
                    .padding(.bottom, 12)
                HStack(spacing: 20) {
                    tab("Up next", .next)
                    tab("Recent", .recent)
                }
                Rule(color: Palette.hair)
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        HeadingText("Now playing", size: 11, color: Palette.faint)
                            .padding(.top, 16)
                            .padding(.bottom, 4)
                        SongRow(
                            song: now.song, lead: .cover, liked: liked.contains(now.song.id), current: true,
                            tint: library.tint, coverTint: coverTint)
                        switch showing {
                        case .next:
                            if player?.repeatMode == .one {
                                Words("Repeat One is on: this song plays again when it ends.")
                            }
                            HeadingText("Then", size: 11, color: Palette.faint)
                                .padding(.top, 18)
                                .padding(.bottom, 4)
                            if next.isEmpty {
                                Words("Nothing after this song.")
                            }
                            ForEach(next, id: \.destination) { entry in
                                let song = entry.song
                                SongRow(
                                    song: song, lead: .cover, liked: liked.contains(song.id), tint: library.tint,
                                    coverTint: coverTint)
                                .onTapGesture { player?.jump(to: entry.destination, song: song.id) }
                                .accessibilityAddTraits(.isButton)
                            }
                        case .recent:
                            HeadingText("Played lately", size: 11, color: Palette.faint)
                                .padding(.top, 18)
                                .padding(.bottom, 4)
                            if recent.isEmpty {
                                Words("Songs you play on this phone show here.")
                            }
                            let ids = recent.map(\.id)
                            ForEach(Array(recent.enumerated()), id: \.element.id) { i, song in
                                SongRow(
                                    song: song, lead: .cover, liked: liked.contains(song.id), tint: library.tint,
                                    coverTint: coverTint)
                                .plays(ids, from: i, context: .songs)
                            }
                        }
                    }
                    .padding(.bottom, 20)
                }
                .scrollIndicators(.hidden)
            }
            .padding(.horizontal, 18)
        }
    }

    private func tab(_ title: String, _ which: Tab) -> some View {
        let on = showing == which
        return Button {
            showing = which
        } label: {
            HeadingText(title, size: 12, color: on ? Palette.text : Palette.muted)
                .padding(.vertical, 10)
                .overlay(alignment: .bottom) {
                    if on {
                        Rectangle()
                            .fill(library.tint.rgba.color)
                            .frame(height: 1.5)
                            .shadow(color: library.tint.rgba.color.opacity(0.6), radius: 4)
                    }
                }
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
    }
}

/// A quiet sentence in the queue.
private struct Words: View {
    let text: String

    init(_ text: String) {
        self.text = text
    }

    var body: some View {
        Text(text)
            .font(Typeface.ui(14))
            .foregroundStyle(Palette.muted.color)
            .padding(.vertical, 8)
    }
}
