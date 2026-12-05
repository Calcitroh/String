import SwiftUI

/// An artist: the picture of their first album, their name, how many songs and how long, Play and Shuffle, then their
/// albums in a row and every song of theirs with its cover.
struct ArtistScreen: View {
    let library: Library
    let artist: Artist
    /// The song playing, by id.
    let playing: String?
    let liked: Set<String>
    var back: () -> Void = {}
    var open: (Place) -> Void = { _ in }
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        let songs = artist.songs.compactMap { library.song($0) }
        let ids = songs.map(\.id)
        let total = songs.reduce(0) { $0 + $1.duration }
        let coverTint = library.art == .tinted ? library.tint : nil
        var seen = Set<String>()
        let albums = songs.compactMap { song in seen.insert(song.albumKey).inserted ? library.album(song.albumKey) : nil }
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                BackButton(action: back)
                CollectionHeader(
                    kind: "Artist", name: artist.name,
                    facts: "\(songCount(songs.count)) · \(length(total, short: false))",
                    tint: library.tint, canPlay: !songs.isEmpty,
                    play: { player?.play(ids, from: 0, context: .artist(artist.key)) },
                    shuffled: player?.shuffled == true && player?.queue?.context == .artist(artist.key),
                    shuffle: { player?.playShuffled(ids, context: .artist(artist.key)) }
                ) {
                    CoverView(seed: artist.key, tint: coverTint)
                }
                if albums.count > 1 {
                    SectionHeading("Albums", count: "\(albums.count)")
                        .padding(.top, 28)
                        .padding(.bottom, 12)
                    ScrollView(.horizontal) {
                        HStack(alignment: .top, spacing: 14) {
                            ForEach(albums) { album in
                                Button {
                                    open(.album(album.key))
                                } label: {
                                    AlbumCard(album: album, tint: coverTint, side: 120)
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    .contentMargins(.horizontal, 18, for: .scrollContent)
                    .padding(.horizontal, -18)
                    .scrollIndicators(.hidden)
                }
                SectionHeading("Songs", count: "\(songs.count)")
                    .padding(.top, 26)
                    .padding(.bottom, 4)
                LazyVStack(spacing: 0) {
                    ForEach(Array(songs.enumerated()), id: \.element.id) { i, song in
                        SongRow(
                            song: song, lead: .cover, liked: liked.contains(song.id), current: song.id == playing,
                            showArtist: song.artist != artist.name, tint: library.tint, coverTint: coverTint)
                        .plays(ids, from: i, context: .artist(artist.key))
                    }
                }
            }
            .padding(.horizontal, 18)
            .padding(.top, 6)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
    }
}

/// What a page shows when the album, artist or playlist it was opened on is no longer in the library (a sync took it
/// away while it was open).
struct GonePage: View {
    let what: String
    var back: () -> Void = {}

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            BackButton(action: back)
            Text("This \(what) isn't in your library any more.")
                .font(Typeface.ui(15))
                .foregroundStyle(Palette.muted.color)
            Spacer()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.horizontal, 18)
        .padding(.top, 6)
    }
}
