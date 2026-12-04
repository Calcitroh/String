import SwiftUI

/// A playlist: its picture, name, songs and length, Play and Shuffle, then its songs with their covers. An empty one
/// says so, and how to fill it.
struct PlaylistScreen: View {
    let library: Library
    let playlist: Playlist
    let now: NowPlaying?
    let liked: Set<String>
    var back: () -> Void = {}

    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        let songs = playlist.songs.compactMap { library.song($0) }
        let total = songs.reduce(0) { $0 + $1.duration }
        let coverTint = library.art == .tinted ? library.tint : nil
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                BackButton(action: back)
                CollectionHeader(
                    kind: "Playlist", name: playlist.name,
                    facts: songs.isEmpty
                        ? "No songs yet"
                        : "\(songCount(songs.count)) · \(length(total, short: false))",
                    tint: library.tint, canPlay: !songs.isEmpty,
                    play: { player?.play(songs.map(\.id), from: 0, context: .playlist(playlist.id)) }
                ) {
                    PlaylistCover(playlist: playlist, library: library)
                }
                if songs.isEmpty {
                    Text("Nothing in this playlist yet. Add songs from an album, or from a song's menu.")
                        .font(Typeface.ui(14))
                        .foregroundStyle(Palette.muted.color)
                        .padding(.top, 28)
                } else {
                    Rule(color: Palette.hair)
                        .padding(.top, 22)
                    LazyVStack(spacing: 0) {
                        ForEach(Array(songs.enumerated()), id: \.offset) { i, song in
                            SongRow(
                                song: song, lead: .cover, liked: liked.contains(song.id), current: song == now?.song,
                                tint: library.tint, coverTint: coverTint)
                            .plays(songs.map(\.id), from: i, context: .playlist(playlist.id))
                        }
                    }
                    .padding(.top, 6)
                }
            }
            .padding(.horizontal, 18)
            .padding(.top, 6)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
    }
}
