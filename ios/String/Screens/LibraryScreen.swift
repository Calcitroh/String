import SwiftUI

enum LibrarySection: CaseIterable {
    case albums, artists, songs, liked, playlists

    var title: String {
        switch self {
        case .albums: "Albums"
        case .artists: "Artists"
        case .songs: "Songs"
        case .liked: "Liked"
        case .playlists: "Playlists"
        }
    }
}

/// The library on one page: a switch along the top for Albums, Artists, Songs, Liked and Playlists, each with its
/// count, and the chosen list below.
struct LibraryScreen: View {
    let library: Library
    @Binding var section: LibrarySection
    let liked: Set<String>
    /// Why there's nothing to show yet, while the library is empty.
    var emptyLine: String?
    var open: (Place) -> Void = { _ in }
    /// The song playing, by id, marked in the lists.
    var playing: String?

    private var coverTint: Tint? {
        library.art == .tinted ? library.tint : nil
    }

    private func count(_ s: LibrarySection) -> Int {
        switch s {
        case .albums: library.albums.count
        case .artists: library.artists.count
        case .songs: library.songs.count
        case .liked: library.liked.count
        case .playlists: library.playlists.count
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HeadingText("Library", size: 22)
                .padding(.horizontal, 18)
                .padding(.top, 14)
                .padding(.bottom, 12)
            ScrollView(.horizontal) {
                HStack(spacing: 20) {
                    ForEach(LibrarySection.allCases, id: \.self) { s in
                        let lit = s == section
                        Button {
                            section = s
                        } label: {
                            HStack(alignment: .firstTextBaseline, spacing: 5) {
                                HeadingText(s.title, size: 12, color: lit ? Palette.text : Palette.muted)
                                Text(verbatim: "\(count(s))")
                                    .font(Typeface.mono(10.5))
                                    .foregroundStyle(Palette.faint.color)
                            }
                            .padding(.vertical, 10)
                            .overlay(alignment: .bottom) {
                                Rectangle()
                                    .fill(lit ? library.tint.rgba.color : .clear)
                                    .frame(height: 1.5)
                                    .shadow(color: lit ? library.tint.rgba.color.opacity(0.6) : .clear, radius: 4)
                            }
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(.horizontal, 18)
            }
            .scrollIndicators(.hidden)
            // The tabs run past the edge on a phone: the last one fades out, so it reads as a row that scrolls rather
            // than a word cut off.
            .mask {
                HStack(spacing: 0) {
                    Color.black
                    LinearGradient(colors: [.black, .clear], startPoint: .leading, endPoint: .trailing)
                        .frame(width: 44)
                }
            }
            Rule(color: Palette.hair)
            ScrollView {
                Group {
                    if library.songs.isEmpty, let emptyLine {
                        Text(emptyLine)
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.muted.color)
                            .frame(maxWidth: .infinity, alignment: .leading)
                    } else {
                        list
                    }
                }
                .padding(.horizontal, 18)
                .padding(.top, 14)
                .padding(.bottom, 20)
            }
            .scrollIndicators(.hidden)
        }
    }

    @ViewBuilder private var list: some View {
        switch section {
        case .albums:
            LazyVGrid(columns: [GridItem(.flexible(), spacing: 14), GridItem(.flexible(), spacing: 14)], spacing: 20) {
                ForEach(library.albums) { album in
                    Button {
                        open(.album(album.key))
                    } label: {
                        AlbumCard(album: album, tint: coverTint)
                    }
                    .buttonStyle(.plain)
                }
            }
        case .artists:
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(library.artists, id: \.key) { artist in
                    Button {
                        open(.artist(artist.key))
                    } label: {
                        HStack(spacing: 14) {
                            CoverView(seed: artist.key, tint: coverTint)
                                .frame(width: 48, height: 48)
                                .clipShape(Circle())
                            VStack(alignment: .leading, spacing: 3) {
                                Text(artist.name)
                                    .font(Typeface.ui(15, .medium))
                                    .foregroundStyle(Palette.text.color)
                                    .lineLimit(1)
                                Text(songCount(artist.songs.count))
                                    .font(Typeface.mono(11))
                                    .foregroundStyle(Palette.faint.color)
                            }
                            Spacer()
                        }
                        .padding(.vertical, 5)
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                }
            }
        case .songs:
            LazyVStack(spacing: 0) {
                let sorted = library.songs.sorted { $0.title.localizedCompare($1.title) == .orderedAscending }
                let ids = sorted.map(\.id)
                ForEach(Array(sorted.enumerated()), id: \.element.id) { i, song in
                    SongRow(
                        song: song, lead: .cover, liked: liked.contains(song.id), current: song.id == playing,
                        tint: library.tint, coverTint: coverTint)
                    .plays(ids, from: i, context: .songs)
                }
            }
        case .liked:
            LazyVStack(spacing: 0) {
                let ids = library.liked.map(\.song)
                ForEach(Array(library.liked.enumerated()), id: \.element.song) { i, like in
                    if let song = library.song(like.song) {
                        SongRow(
                            song: song, lead: .cover, liked: true, current: song.id == playing, tint: library.tint,
                            coverTint: coverTint)
                        .plays(ids, from: i, context: .liked)
                    }
                }
            }
        case .playlists:
            LazyVStack(alignment: .leading, spacing: 6) {
                ForEach(library.playlists) { playlist in
                    Button {
                        open(.playlist(playlist.id))
                    } label: {
                        PlaylistRow(playlist: playlist, library: library)
                    }
                    .buttonStyle(.plain)
                }
            }
        }
    }
}

/// A playlist in a list: its picture, its name, and how many songs and how long, or that it's empty.
struct PlaylistRow: View {
    let playlist: Playlist
    let library: Library

    var body: some View {
        let total = playlist.songs.compactMap { library.song($0)?.duration }.reduce(0, +)
        HStack(spacing: 14) {
            PlaylistCover(playlist: playlist, library: library)
                .frame(width: 54, height: 54)
            VStack(alignment: .leading, spacing: 3) {
                Text(playlist.name)
                    .font(Typeface.ui(15, .medium))
                    .foregroundStyle(Palette.text.color)
                    .lineLimit(1)
                Text(
                    playlist.songs.isEmpty
                        ? "Empty"
                        : "\(songCount(playlist.songs.count)) · \(length(total, short: false))"
                )
                .font(Typeface.mono(11))
                .foregroundStyle(Palette.faint.color)
            }
            Spacer()
            Image(systemName: "chevron.right")
                .font(.system(size: 12, weight: .semibold))
                .foregroundStyle(Palette.faint.color)
        }
        .padding(.vertical, 5)
        .contentShape(Rectangle())
    }
}
