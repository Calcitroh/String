import SwiftUI

/// A playlist: its picture, name, songs and length, Play and Shuffle, then its songs with their covers. A song leaves
/// it with a swipe to the left or a long press. An empty one says so, and how to fill it.
struct PlaylistScreen: View {
    let library: Library
    let playlist: Playlist
    /// The song playing, by id: the page redraws only when the song changes, not as it plays on.
    let playing: String?
    let liked: Set<String>
    var back: () -> Void = {}

    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @Environment(LibraryStore.self) private var hub: LibraryStore?

    var body: some View {
        let songs = playlist.songs.compactMap { library.song($0) }
        let ids = songs.map(\.id)
        let total = songs.reduce(0) { $0 + $1.duration }
        let coverTint = library.art == .tinted ? library.tint : nil
        // A list rather than a stack, for the swipe; drawn as the other pages are, with no rows' own lines or fills.
        List {
            Group {
                VStack(alignment: .leading, spacing: 0) {
                    BackButton(action: back)
                    CollectionHeader(
                        kind: "Playlist", name: playlist.name,
                        facts: songs.isEmpty
                            ? "No songs yet"
                            : "\(songCount(songs.count)) · \(length(total, short: false))",
                        tint: library.tint, canPlay: !songs.isEmpty,
                        play: { player?.play(ids, from: 0, context: .playlist(playlist.id)) },
                        shuffled: player?.shuffled == true && player?.queue?.context == .playlist(playlist.id),
                        shuffle: { player?.playShuffled(ids, context: .playlist(playlist.id)) }
                    ) {
                        PlaylistCover(playlist: playlist, library: library)
                    }
                    if songs.isEmpty {
                        Text("Nothing in this playlist yet. Add songs from Now Playing, or from String on your PC.")
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.muted.color)
                            .padding(.top, 28)
                    } else {
                        Rule(color: Palette.hair)
                            .padding(.top, 22)
                            .padding(.bottom, 6)
                    }
                }
                .padding(.top, 6)
                ForEach(Array(songs.enumerated()), id: \.offset) { i, song in
                    SongRow(
                        song: song, lead: .cover, liked: liked.contains(song.id), current: song.id == playing,
                        tint: library.tint, coverTint: coverTint)
                    .plays(ids, from: i, context: .playlist(playlist.id))
                    .swipeActions(edge: .trailing, allowsFullSwipe: true) {
                        Button {
                            hub?.remove(song.id, from: playlist.id)
                        } label: {
                            Label("Remove", systemImage: "minus.circle")
                        }
                        .tint(Palette.ghost.color)
                    }
                    .contextMenu {
                        Button {
                            hub?.remove(song.id, from: playlist.id)
                        } label: {
                            Label("Remove from this playlist", systemImage: "minus.circle")
                        }
                    }
                }
            }
            .listRowInsets(EdgeInsets(top: 0, leading: 18, bottom: 0, trailing: 18))
            .listRowBackground(Color.clear)
            .listRowSeparator(.hidden)
        }
        .listStyle(.plain)
        .environment(\.defaultMinListRowHeight, 0)
        .scrollContentBackground(.hidden)
        .contentMargins(.bottom, 20, for: .scrollContent)
        .scrollIndicators(.hidden)
    }
}
