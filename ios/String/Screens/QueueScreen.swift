import SwiftUI

/// The queue: what plays now, then what comes up next (the rest of the album, then a playlist), as the PC's queue
/// drawer lists it.
struct QueueScreen: View {
    let library: Library
    let now: NowPlaying
    let liked: Set<String>
    var close: () -> Void = {}

    private var upNext: [Song] {
        let album = library.album(now.song.albumKey)?.songs ?? []
        let after = album.drop(while: { $0 != now.song.id }).dropFirst()
        let more = library.playlists.first?.songs ?? []
        return (Array(after) + more).compactMap { library.song($0) }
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
                    HeadingText("Up next", size: 12)
                        .padding(.vertical, 10)
                        .overlay(alignment: .bottom) {
                            Rectangle()
                                .fill(library.tint.rgba.color)
                                .frame(height: 1.5)
                                .shadow(color: library.tint.rgba.color.opacity(0.6), radius: 4)
                        }
                    HeadingText("Recent", size: 12, color: Palette.muted)
                        .padding(.vertical, 10)
                }
                Rule(color: Palette.hair)
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        HeadingText("Now playing", size: 11, color: Palette.faint)
                            .padding(.top, 16)
                            .padding(.bottom, 4)
                        SongRow(
                            song: now.song, lead: .cover, liked: liked.contains(now.song.id), current: true,
                            tint: library.tint, coverTint: coverTint)
                        SectionHeading("Up next", count: "\(next.count)")
                            .padding(.top, 18)
                            .padding(.bottom, 4)
                        ForEach(Array(next.enumerated()), id: \.offset) { _, song in
                            SongRow(
                                song: song, lead: .cover, liked: liked.contains(song.id), tint: library.tint,
                                coverTint: coverTint)
                        }
                    }
                    .padding(.bottom, 20)
                }
                .scrollIndicators(.hidden)
            }
            .padding(.horizontal, 18)
        }
    }
}
