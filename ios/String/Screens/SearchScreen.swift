import SwiftUI

/// Search: one field, then what matches in groups (albums, artists, songs), each headed with its count.
struct SearchScreen: View {
    let library: Library
    let liked: Set<String>
    /// Why there's nothing to search yet, while the library is empty.
    let emptyLine: String?
    var open: (Place) -> Void = { _ in }
    /// What's typed, kept by the shell: opening a result and coming Back finds it still there.
    @Binding var query: String
    /// The song playing, by id, marked in the results.
    var playing: String?

    init(
        library: Library, liked: Set<String>, query: Binding<String>, emptyLine: String? = nil, playing: String? = nil,
        open: @escaping (Place) -> Void = { _ in }
    ) {
        self.playing = playing
        self.library = library
        self.liked = liked
        self.emptyLine = emptyLine
        self.open = open
        _query = query
    }

    var body: some View {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        let albums = q.isEmpty ? [] : library.albums.filter { $0.name.lowercased().contains(q) }
        let artists = q.isEmpty ? [] : library.artists.filter { $0.name.lowercased().contains(q) }
        let songs = q.isEmpty ? [] : library.songs.filter { $0.title.lowercased().contains(q) }
        // Made once for every row's play list, not once per row.
        let songIDs = songs.map(\.id)
        let coverTint = library.art == .tinted ? library.tint : nil
        VStack(alignment: .leading, spacing: 0) {
            HeadingText("Search", size: 22)
                .padding(.top, 14)
                .padding(.bottom, 14)
            HStack(spacing: 10) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 15))
                    .foregroundStyle(Palette.faint.color)
                TextField(
                    "", text: $query,
                    prompt: Text("Search songs, albums, artists").foregroundStyle(Palette.faint.color)
                )
                .font(Typeface.ui(15))
                .foregroundStyle(Palette.text.color)
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
                .tint(library.tint.rgba.color)
                if !query.isEmpty {
                    Button {
                        query = ""
                    } label: {
                        Image(systemName: "xmark.circle.fill")
                            .font(.system(size: 15))
                            .foregroundStyle(Palette.faint.color)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Clear")
                }
            }
            .padding(.horizontal, 16)
            .frame(height: 46)
            .background(Palette.bg2.color, in: Capsule())
            .overlay(Capsule().strokeBorder(Palette.hair2.color, lineWidth: 1))
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 22) {
                    if library.songs.isEmpty, let emptyLine {
                        Text(emptyLine)
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.muted.color)
                    } else if q.isEmpty {
                        Text("Type a song, an album or an artist.")
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.muted.color)
                    } else if albums.isEmpty && artists.isEmpty && songs.isEmpty {
                        Text("Nothing in your library matches “\(query)”.")
                            .font(Typeface.ui(14))
                            .foregroundStyle(Palette.muted.color)
                    }
                    if !albums.isEmpty {
                        VStack(alignment: .leading, spacing: 10) {
                            SectionHeading("Albums", count: "\(albums.count)")
                            ForEach(albums) { album in
                                Button {
                                    open(.album(album.key))
                                } label: {
                                    HStack(spacing: 12) {
                                        CoverView(seed: album.key, tint: coverTint)
                                            .frame(width: 42, height: 42)
                                        VStack(alignment: .leading, spacing: 3) {
                                            Text(album.name)
                                                .font(Typeface.ui(15, .medium))
                                                .foregroundStyle(Palette.text.color)
                                                .lineLimit(1)
                                            Text(verbatim: "\(album.artist) · \(album.year)")
                                                .font(Typeface.mono(11))
                                                .foregroundStyle(Palette.faint.color)
                                                .lineLimit(1)
                                        }
                                        Spacer()
                                    }
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    if !artists.isEmpty {
                        VStack(alignment: .leading, spacing: 10) {
                            SectionHeading("Artists", count: "\(artists.count)")
                            ForEach(artists, id: \.key) { artist in
                                Button {
                                    open(.artist(artist.key))
                                } label: {
                                    HStack(spacing: 12) {
                                        CoverView(seed: artist.key, tint: coverTint)
                                            .frame(width: 42, height: 42)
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
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }
                    if !songs.isEmpty {
                        // Lazy: a one-letter search can match thousands of songs, and only the rows on screen are made.
                        LazyVStack(alignment: .leading, spacing: 4) {
                            SectionHeading("Songs", count: "\(songs.count)")
                            ForEach(Array(songs.enumerated()), id: \.element.id) { i, song in
                                SongRow(
                                    song: song, lead: .cover, liked: liked.contains(song.id),
                                    current: song.id == playing, tint: library.tint, coverTint: coverTint)
                                .plays(songIDs, from: i, context: .search)
                            }
                        }
                    }
                }
                .padding(.top, 20)
                .padding(.bottom, 20)
            }
            .scrollIndicators(.hidden)
            .scrollDismissesKeyboard(.immediately)
        }
        .padding(.horizontal, 18)
    }
}
