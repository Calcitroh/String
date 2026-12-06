import SwiftUI

/// Home: a greeting with the library's size, shortcuts in two columns, the albums played lately and the songs liked
/// lately, as the PC's Home lays them out. Before the first copy of the library arrives, it says what to do instead.
struct HomeScreen: View {
    let library: Library
    let recent: [String]
    let liked: Set<String>
    /// String on the PC; nil for the mockups.
    var hub: LibraryStore?
    var songs: SongSync?
    /// The PC's listening Stats, for the Your listening card.
    var stats: StatsStore?
    /// String's genre buttons.
    var genres: GenreStore?
    var open: (Place) -> Void = { _ in }
    /// Asks for a new playlist's name (the shell's prompt).
    var newPlaylist: () -> Void = {}
    /// Opens Library's Liked songs.
    var openLiked: () -> Void = {}
    /// The song playing, by id, marked in Liked lately.
    var playing: String?
    /// A part of Home to open scrolled to (the screenshot run's `week` route).
    var start: String?
    static let weekCard = "week"
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    /// The Monday of the week whose card was put away with ×.
    @AppStorage("weekPutAway") private var weekPutAway = ""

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

    /// Albums for the row under the shortcuts: those played lately, or, until the phone knows what was played, the
    /// albums of the songs liked lately.
    private var row: (title: String, keys: [String]) {
        if !recent.isEmpty {
            return ("Played lately", recent)
        }
        var seen = Set<String>()
        let keys = library.liked.compactMap { library.song($0.song)?.albumKey }.filter { seen.insert($0).inserted }
        return ("From your likes", Array(keys.prefix(8)))
    }

    /// A shortcut after Shuffle and Liked: a playlist, or an album played lately.
    private enum Tile: Identifiable {
        case playlist(Playlist)
        case album(Album)

        var id: String {
            switch self {
            case .playlist(let playlist): "p" + playlist.id
            case .album(let album): "a" + album.key
            }
        }
    }

    /// Up to three playlists and three albums played lately, five at most, and as many as keep the two columns even
    /// with Make a playlist at the end.
    private var tiles: [Tile] {
        let playlists = library.playlists.prefix(3).map(Tile.playlist)
        let albums = recent.compactMap { library.album($0) }.prefix(3).map(Tile.album)
        var tiles = Array((playlists + albums).prefix(5))
        if tiles.count.isMultiple(of: 2), !tiles.isEmpty {
            tiles.removeLast()
        }
        return tiles
    }

    var body: some View {
        if let hub, library.songs.isEmpty {
            EmptyHome(greeting: greeting, hub: hub, songs: songs, stats: stats, tint: library.tint, open: open)
        } else {
            full
        }
    }

    private var full: some View {
        let total = library.songs.reduce(0) { $0 + $1.duration }
        let shelf = self.row
        return ScrollViewReader { scroll in
            ScrollView {
                VStack(alignment: .leading, spacing: 24) {
                    HStack(alignment: .top) {
                        VStack(alignment: .leading, spacing: 6) {
                            HeadingText(greeting, size: 22)
                            Text(verbatim: "\(library.songs.count) SONGS · \(length(total, short: false).uppercased())")
                                .font(Typeface.mono(11))
                                .foregroundStyle(Palette.faint.color)
                            if let line = BuildLife.current?.warning(now: Date()) {
                                AwayLine(text: line)
                            }
                            if let line = hub?.awayLine {
                                AwayLine(text: line)
                            }
                            if let line = hub?.changesLine {
                                AwayLine(text: line)
                            }
                            if let line = songs?.line {
                                AwayLine(text: line)
                            }
                            if let song = player?.fetching {
                                AwayLine(text: "Getting \(song.title) from your PC…")
                            } else if let note = player?.note {
                                AwayLine(text: note)
                            }
                            if let songs, let question = songs.question {
                                AwayLine(text: question)
                                HStack(spacing: 10) {
                                    OutlineButton(title: "Remove") { songs.removeAsked() }
                                    OutlineButton(title: "Keep them") { songs.keepAsked() }
                                }
                                .padding(.top, 4)
                            }
                        }
                        Spacer()
                        GlyphButton(symbol: "gearshape", size: 18, color: Palette.muted, label: "Settings") {
                            open(.settings)
                        }
                        .offset(x: 8, y: -6)
                    }
                    LazyVGrid(columns: [GridItem(.flexible(), spacing: 10), GridItem(.flexible(), spacing: 10)], spacing: 10) {
                        Button {
                            player?.playShuffled(library.songs.map(\.id), context: .songs)
                        } label: {
                            Shortcut(title: "Shuffle everything") {
                                Image(systemName: "shuffle")
                                    .font(.system(size: 17, weight: .medium))
                                    .foregroundStyle(Palette.secondary.color)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .background(Palette.raised.color)
                            }
                        }
                        .buttonStyle(.plain)
                        Button(action: openLiked) {
                            Shortcut(title: "Liked songs") {
                                Image(systemName: "heart.fill")
                                    .font(.system(size: 16))
                                    .foregroundStyle(Palette.text.color)
                                    .shadow(color: .white.opacity(0.35), radius: 6)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .background(Palette.panel2.color)
                            }
                        }
                        .buttonStyle(.plain)
                        ForEach(tiles) { tile in
                            switch tile {
                            case .playlist(let playlist):
                                Button {
                                    open(.playlist(playlist.id))
                                } label: {
                                    Shortcut(title: playlist.name) {
                                        PlaylistCover(playlist: playlist, library: library)
                                    }
                                }
                                .buttonStyle(.plain)
                            case .album(let album):
                                Button {
                                    open(.album(album.key))
                                } label: {
                                    Shortcut(title: album.name) {
                                        CoverView(seed: album.key, tint: coverTint)
                                    }
                                }
                                .buttonStyle(.plain)
                            }
                        }
                        Button(action: newPlaylist) {
                            Shortcut(title: "Make a playlist") {
                                Image(systemName: "plus")
                                    .font(.system(size: 17, weight: .medium))
                                    .foregroundStyle(Palette.muted.color)
                                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                                    .overlay(Rectangle().strokeBorder(Palette.hair2.color, lineWidth: 1))
                            }
                        }
                        .buttonStyle(.plain)
                    }
                    if let genres, let playable = genres.genres?.playable(in: library), !playable.isEmpty {
                        GenreRow(genres: playable, tint: library.tint)
                    }
                    if let stats, hub?.pairing != nil || stats.stats != nil {
                        ListeningCard(store: stats, tint: library.tint) {
                            open(.stats)
                        }
                        .task {
                            stats.refresh(pairing: hub?.pairing, fresh: 300)
                        }
                    }
                    if let stats, let week = stats.stats?.lastWeek, !week.seen, week.from != weekPutAway,
                        stats.isSample || week.from == ListeningStats.lastFullWeek(Date())
                    {
                        YourWeekCard(
                            week: week, library: library, tint: library.tint,
                            play: { ids in player?.play(ids, from: 0, context: .week) },
                            dismiss: { weekPutAway = week.from })
                        .id(Self.weekCard)
                    }
                    if !shelf.keys.isEmpty {
                        VStack(alignment: .leading, spacing: 14) {
                            SectionHeading(shelf.title)
                            // The row runs to the screen's edges, so a card scrolls out of sight there instead of being
                            // cut 18 points short; the first card still lines up with the heading.
                            ScrollView(.horizontal) {
                                HStack(alignment: .top, spacing: 14) {
                                    ForEach(shelf.keys, id: \.self) { key in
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
                            .contentMargins(.horizontal, 18, for: .scrollContent)
                            .padding(.horizontal, -18)
                            .scrollIndicators(.hidden)
                        }
                    }
                    if !library.liked.isEmpty {
                        VStack(alignment: .leading, spacing: 8) {
                            SectionHeading("Liked lately")
                            let ids = library.liked.map(\.song)
                            ForEach(Array(library.liked.prefix(4).enumerated()), id: \.element.song) { i, like in
                                if let song = library.song(like.song) {
                                    SongRow(
                                        song: song, lead: .cover, liked: true, current: song.id == playing,
                                        tint: library.tint, coverTint: coverTint)
                                    .plays(ids, from: i, context: .liked)
                                }
                            }
                        }
                    }
                }
                .padding(.horizontal, 18)
                .padding(.top, 14)
                .padding(.bottom, 20)
            }
            .scrollIndicators(.hidden)
            .task {
                genres?.refresh(pairing: hub?.pairing)
            }
            .task {
                // Once Home has drawn: the card comes in with the first copy of Stats.
                guard let start else { return }
                try? await Task.sleep(for: .milliseconds(400))
                scroll.scrollTo(start, anchor: .center)
            }
        }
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

/// Home before the first copy of the library arrives: an empty record where the library will be, what's happening in
/// plain words, and the one thing to do about it.
private struct EmptyHome: View {
    let greeting: String
    let hub: LibraryStore
    /// The phone's copy of the songs: its question (remove the songs String no longer has?) shows here too.
    var songs: SongSync?
    /// The listening String counted: it can be there with no songs to show (a Spotify history, songs since moved).
    var stats: StatsStore?
    var tint: Tint = .mono
    var open: (Place) -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            HStack(alignment: .top) {
                HeadingText(greeting, size: 22)
                Spacer()
                GlyphButton(symbol: "gearshape", size: 18, color: Palette.muted, label: "Settings") {
                    open(.settings)
                }
                .offset(x: 8, y: -6)
            }
            Spacer(minLength: 24)
            Record(seed: "string", tint: .mono)
                .frame(width: 220, height: 220)
                .opacity(0.45)
                .frame(maxWidth: .infinity)
                .accessibilityHidden(true)
            Spacer(minLength: 28)
            Text(hub.emptyLine ?? "")
                .font(Typeface.ui(15))
                .foregroundStyle(Palette.secondary.color)
                .fixedSize(horizontal: false, vertical: true)
                .padding(.bottom, 14)
            switch hub.status {
            case .notPaired, .forgotten:
                OutlineButton(title: "Pair") {
                    open(.pair(nil))
                }
            case .syncing:
                ProgressView()
                    .tint(Palette.muted.color)
            case .away:
                OutlineButton(title: "Try again") {
                    Task { await hub.sync() }
                }
            case .synced:
                EmptyView()
            }
            if let songs, let question = songs.question {
                AwayLine(text: question)
                    .padding(.top, 18)
                HStack(spacing: 10) {
                    OutlineButton(title: "Remove") { songs.removeAsked() }
                    OutlineButton(title: "Keep them") { songs.keepAsked() }
                }
                .padding(.top, 8)
            }
            if let stats, hub.pairing != nil {
                ListeningCard(store: stats, tint: tint) {
                    open(.stats)
                }
                .padding(.top, 22)
                .task {
                    stats.refresh(pairing: hub.pairing, fresh: 300)
                }
            }
            Spacer(minLength: 40)
        }
        .padding(.horizontal, 18)
        .padding(.top, 14)
        .padding(.bottom, 20)
    }
}
