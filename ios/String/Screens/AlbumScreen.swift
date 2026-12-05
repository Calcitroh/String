import SwiftUI

/// A back arrow in the top corner, for pages opened over a tab.
struct BackButton: View {
    var action: () -> Void

    var body: some View {
        GlyphButton(symbol: "chevron.left", size: 17, color: Palette.secondary, label: "Back", action: action)
            .offset(x: -10)
    }
}

/// One choice in a page's More menu.
struct MoreItem {
    let title: String
    let symbol: String
    let action: () -> Void
}

/// The top of an album, artist or playlist page: the picture large, what it is, its name in the heading face, a line of
/// facts in mono, and Play with Shuffle, and More when the page has something in it.
struct CollectionHeader<Picture: View>: View {
    let kind: String
    let name: String
    let facts: String
    var tint: Tint = .mono
    var canPlay = true
    var play: () -> Void = {}
    var shuffled = false
    var shuffle: () -> Void
    var more: [MoreItem] = []
    @ViewBuilder var picture: () -> Picture

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            picture()
                .frame(width: 232, height: 232)
                .shadow(color: .black.opacity(0.6), radius: 18, y: 8)
                .frame(maxWidth: .infinity)
                .padding(.bottom, 22)
            HeadingText(kind, size: 11, color: Palette.muted)
                .padding(.bottom, 6)
            Text(name)
                .font(Typeface.heading(30))
                .foregroundStyle(Palette.text.color)
                .lineLimit(3)
                .minimumScaleFactor(0.8)
                .padding(.bottom, 8)
            Text(facts)
                .font(Typeface.mono(12))
                .foregroundStyle(Palette.secondary.color)
                .lineLimit(2)
            if canPlay {
                HStack(spacing: 14) {
                    PlayButton(playing: false, size: 56, tint: tint, action: play)
                    GlyphButton(
                        symbol: "shuffle", size: 17, color: shuffled ? Palette.text : Palette.muted,
                        label: "Shuffle", action: shuffle)
                    if !more.isEmpty {
                        Menu {
                            ForEach(more.indices, id: \.self) { i in
                                Button(more[i].title, systemImage: more[i].symbol, action: more[i].action)
                            }
                        } label: {
                            Image(systemName: "ellipsis")
                                .font(.system(size: 17, weight: .regular))
                                .foregroundStyle(Palette.muted.color)
                                .frame(width: 17 * 2.2, height: 17 * 2.2)
                                .contentShape(Rectangle())
                        }
                        .accessibilityLabel("More")
                    }
                }
                .padding(.top, 18)
            }
        }
    }
}

/// An album: its cover large, the title, artist · year · length, Play and Shuffle, then its songs with mono numbers
/// and times.
struct AlbumScreen: View {
    let library: Library
    let album: Album
    /// The song playing, by id: the page redraws only when the song changes, not as it plays on.
    let playing: String?
    let liked: Set<String>
    var back: () -> Void = {}
    var open: (Place) -> Void = { _ in }
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        let songs = album.songs.compactMap { library.song($0) }
        let ids = songs.map(\.id)
        // The album's artist page: its first song's lead artist, when the library has one.
        let artist = songs.first.map(\.artistKey).flatMap { key in
            library.artists.contains { $0.key == key } ? key : nil
        }
        let total = songs.reduce(0) { $0 + $1.duration }
        let coverTint = library.art == .tinted ? library.tint : nil
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                BackButton(action: back)
                CollectionHeader(
                    kind: songs.count == 1 ? "Single" : "Album", name: album.name,
                    facts: "\(album.artist) · \(album.year) · \(songCount(songs.count)) · \(length(total, short: false))",
                    tint: library.tint, play: { player?.play(ids, from: 0, context: .album(album.key)) },
                    shuffled: player?.shuffled == true && player?.queue?.context == .album(album.key),
                    shuffle: { player?.playShuffled(ids, context: .album(album.key)) },
                    more: artist.map { key in [MoreItem(title: "Go to artist", symbol: "person") { open(.artist(key)) }] }
                        ?? []
                ) {
                    CoverView(seed: album.key, tint: coverTint)
                }
                HStack {
                    HeadingText("#", size: 10.5, color: Palette.faint)
                        .frame(width: 22)
                    HeadingText("Title", size: 10.5, color: Palette.faint)
                        .padding(.leading, 12)
                    Spacer()
                    HeadingText("Time", size: 10.5, color: Palette.faint)
                }
                .padding(.top, 24)
                .padding(.bottom, 8)
                Rule(color: Palette.hair)
                LazyVStack(spacing: 0) {
                    ForEach(Array(songs.enumerated()), id: \.element.id) { i, song in
                        SongRow(
                            song: song, lead: .number, liked: liked.contains(song.id), current: song.id == playing,
                            showArtist: song.artist != album.artist, tint: library.tint)
                        .plays(ids, from: i, context: .album(album.key))
                    }
                }
                .padding(.top, 4)
            }
            .padding(.horizontal, 18)
            .padding(.top, 6)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
    }
}
