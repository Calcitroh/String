import SwiftUI

/// Home: a greeting with the library's size, shortcuts in two columns, the albums played lately and the songs liked
/// lately, as the PC's Home lays them out.
struct HomeScreen: View {
    let library: Library
    let recent: [String]
    let liked: Set<String>
    var open: (Place) -> Void = { _ in }

    private var coverTint: Tint? {
        library.art == .tinted ? library.tint : nil
    }

    private var greeting: String {
        switch Calendar.current.component(.hour, from: Date()) {
        case 5..<12: "Good morning"
        case 12..<18: "Good afternoon"
        default: "Good evening"
        }
    }

    var body: some View {
        let total = library.songs.reduce(0) { $0 + $1.duration }
        ScrollView {
            VStack(alignment: .leading, spacing: 24) {
                HStack(alignment: .top) {
                    VStack(alignment: .leading, spacing: 6) {
                        HeadingText(greeting, size: 22)
                        Text(verbatim: "\(library.songs.count) SONGS ·\(length(total, short: false).uppercased())")
                            .font(Typeface.mono(11))
                            .foregroundStyle(Palette.faint.color)
                    }
                    Spacer()
                    GlyphButton(symbol: "gearshape", size: 18, color: Palette.muted, label: "Settings") {
                        open(.settings)
                    }
                    .offset(x: 8, y: -6)
                }
                LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                    Shortcut(title: "Shuffle everything") {
                        Image(systemName: "shuffle")
                            .font(.system(size: 17, weight: .medium))
                            .foregroundStyle(Palette.secondary.color)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .background(Palette.raised.color)
                    }
                    Shortcut(title: "Liked songs") {
                        Image(systemName: "heart.fill")
                            .font(.system(size: 16))
                            .foregroundStyle(Palette.text.color)
                            .shadow(color: .white.opacity(0.35), radius: 6)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .background(Palette.panel2.color)
                    }
                    ForEach(library.playlists.prefix(2)) { playlist in
                        Button {
                            open(.playlist(playlist.id))
                        } label: {
                            Shortcut(title: playlist.name) {
                                PlaylistCover(playlist: playlist, library: library)
                            }
                        }
                        .buttonStyle(.plain)
                    }
                    ForEach(recent.prefix(2), id: \.self) { key in
                        if let album = library.album(key) {
                            Button {
                                open(.album(key))
                            } label: {
                                Shortcut(title: album.name) {
                                    CoverView(seed: key, tint: coverTint)
                                }
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                VStack(alignment: .leading, spacing: 14) {
                    SectionHeading("Played lately")
                    ScrollView(.horizontal) {
                        HStack(alignment: .top, spacing: 14) {
                            ForEach(recent, id: \.self) { key in
                                if let album = library.album(key) {
                                    Button {
                                        open(.album(key))
                                    } label: {
                                        AlbumCard(album: album, tint: coverTint, side: 136)
                                    }
                                    .buttonStyle(.plain)
                                }
                            }
                        }
                    }
                    .scrollIndicators(.hidden)
                }
                VStack(alignment: .leading, spacing: 8) {
                    SectionHeading("Liked lately")
                    ForEach(library.liked.suffix(4).reversed(), id: \.song) { like in
                        if let song = library.song(like.song) {
                            SongRow(song: song, lead: .cover, liked: true, tint: library.tint, coverTint: coverTint)
                        }
                    }
                }
            }
            .padding(.horizontal, 18)
            .padding(.top, 14)
            .padding(.bottom, 20)
        }
        .scrollIndicators(.hidden)
    }
}

/// A shortcut tile: a square picture on the left, the name beside it, in a hairline panel.
private struct Shortcut<Picture: View>: View {
    let title: String
    @ViewBuilder var picture: () -> Picture

    var body: some View {
        HStack(spacing: 12) {
            picture()
                .frame(width: 54, height: 54)
                .clipped()
            Text(title)
                .font(Typeface.ui(13.5, .semibold))
                .foregroundStyle(Palette.text.color)
                .lineLimit(2)
                .multilineTextAlignment(.leading)
            Spacer(minLength: 4)
        }
        .frame(height: 54)
        .background(Palette.panel.color)
        .overlay(Rectangle().strokeBorder(Palette.hair.color, lineWidth: 1))
        .contentShape(Rectangle())
    }
}

/// An album as a card: its cover, its name, and its artist in mono.
struct AlbumCard: View {
    let album: Album
    var tint: Tint?
    var side: CGFloat?

    var body: some View {
        VStack(alignment: .leading, spacing: 7) {
            CoverView(seed: album.key, tint: tint)
                .frame(width: side, height: side)
            Text(album.name)
                .font(Typeface.ui(13.5, .semibold))
                .foregroundStyle(Palette.text.color)
                .lineLimit(1)
            Text(album.artist)
                .font(Typeface.mono(11))
                .foregroundStyle(Palette.faint.color)
                .lineLimit(1)
        }
        .frame(width: side, alignment: .leading)
        .contentShape(Rectangle())
    }
}
