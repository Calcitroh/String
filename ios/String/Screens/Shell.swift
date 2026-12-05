import SwiftUI

/// A page opened on top of a tab: an album, a playlist, Settings.
enum Place: Hashable {
    case album(String)
    case playlist(String)
    case settings
    /// Pairing with String; with the link from String's QR code when the Camera opened one.
    case pair(PairLink?)
}

/// What covers the whole screen, tab bar and all.
enum Overlay: Equatable {
    case nowPlaying, queue, lyrics
    /// Now Playing with Add to playlist open over it, for the song playing when it opened (it stays that song if the
    /// next one starts meanwhile).
    case addToPlaylist(Song)
}

/// The app around the pages: the current tab or page, the mini player (when something plays) and String's tab bar,
/// with Now Playing and the queue over everything when open.
struct Shell: View {
    let library: Library
    /// What the mockups show playing; with a player, what it plays.
    private let given: NowPlaying?
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    private var now: NowPlaying? { player?.now ?? given }
    let recent: [String]
    /// String on the PC, when the library comes from it; nil for the made-up sample.
    let hub: LibraryStore?
    /// The phone's own copy of the songs, beside the hub.
    let songs: SongSync?
    let searchStart: String
    @State private var tab: Tab
    @State private var section: LibrarySection
    @State private var stack: [Place]
    @State private var overlay: Overlay?
    /// Home's Make a playlist is asking for a name.
    @State private var naming: Bool
    @State private var newName = ""

    /// `opening`: String's link handed over at launch, opened as the Camera's would be. `playlist`: the playlist the
    /// `playlist` route opens, by name (the first one without it).
    init(
        route: ScreenRoute, library: Library, now: NowPlaying?, recent: [String], hub: LibraryStore? = nil,
        songs: SongSync? = nil, opening: PairLink? = nil, playlist: String? = nil, searchStart: String = "",
        lyricsOpen: Bool = false
    ) {
        self.library = library
        given = now
        self.recent = recent
        self.hub = hub
        self.songs = songs
        self.searchStart = searchStart
        var tab = Tab.home
        var section = LibrarySection.albums
        var stack: [Place] = []
        var overlay: Overlay?
        var naming = false
        switch route {
        case .home: break
        case .albums: (tab, section) = (.library, .albums)
        case .artists: (tab, section) = (.library, .artists)
        case .songs: (tab, section) = (.library, .songs)
        case .liked: (tab, section) = (.library, .liked)
        case .playlist:
            (tab, section) = (.library, .playlists)
            let named = library.playlists.first { $0.name == playlist }
            stack = (named ?? library.playlists.first).map { [.playlist($0.id)] } ?? []
        case .album:
            tab = .library
            stack = library.albums.first.map { [.album($0.key)] } ?? []
        case .nowplaying: overlay = lyricsOpen ? .lyrics : .nowPlaying
        case .queue: overlay = .queue
        case .addtoplaylist: overlay = now.map { Overlay.addToPlaylist($0.song) }
        case .newplaylist: naming = true
        case .search: tab = .search
        case .settings: stack = [.settings]
        case .pair: stack = [.pair(nil)]
        }
        if hub != nil, let opening {
            (tab, stack, overlay) = (.home, [.pair(opening)], nil)
        }
        _tab = State(initialValue: tab)
        _section = State(initialValue: section)
        _stack = State(initialValue: stack)
        _overlay = State(initialValue: overlay)
        _naming = State(initialValue: naming)
    }

    private var liked: Set<String> {
        Set(library.liked.map(\.song))
    }

    var body: some View {
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            VStack(spacing: 0) {
                page
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
                if let now {
                    MiniPlayer(
                        now: now, liked: liked.contains(now.song.id), tint: library.tint, coverTint: coverTint,
                        open: { overlay = .nowPlaying })
                }
                TabBar(tab: $tab, tint: library.tint)
            }
            if let now {
                switch overlay {
                case .nowPlaying?, .addToPlaylist?:
                    NowPlayingScreen(
                        library: library, now: now, liked: liked.contains(now.song.id),
                        close: { overlay = nil }, queue: { overlay = .queue },
                        addToPlaylist: { overlay = .addToPlaylist(now.song) },
                        goToAlbum: {
                            overlay = nil
                            if stack.last != .album(now.song.albumKey) {
                                stack.append(.album(now.song.albumKey))
                            }
                        })
                        .environment(\.openLyrics, { overlay = .lyrics })
                    if case .addToPlaylist(let song)? = overlay {
                        PlaylistPicker(library: library, song: song, close: { overlay = .nowPlaying })
                    }
                case .queue?:
                    QueueScreen(library: library, now: now, liked: liked, close: { overlay = nil })
                case .lyrics?:
                    LyricsScreen(song: now.song, hub: hub, stillPosition: given?.position ?? 0, coverTint: coverTint,
                                 close: { overlay = .nowPlaying })
                        .id(now.song.id)
                case nil:
                    EmptyView()
                }
            }
            if naming {
                NamePrompt(
                    name: $newName,
                    make: {
                        if let hub {
                            stack.append(.playlist(hub.newPlaylist(named: newName)))
                        }
                        naming = false
                        newName = ""
                    },
                    cancel: {
                        naming = false
                        newName = ""
                    })
            }
        }
        .onChange(of: tab) {
            stack.removeAll()
        }
        .onOpenURL { url in
            guard hub != nil, let link = PairLink.parse(url) else {
                return
            }
            overlay = nil
            stack = [.pair(link)]
        }
    }

    private var coverTint: Tint? {
        library.art == .tinted ? library.tint : nil
    }

    /// What Settings says is kept on the phone: the mockup's made-up numbers, or the phone's own copy.
    private var storage: Storage {
        guard hub != nil else {
            return Storage(onPhone: 38, total: 45, bytes: 312_000_000)
        }
        return songs?.storage(songs: library.songs.map { ($0.id, $0.navidrome) })
            ?? Storage(onPhone: 0, total: library.songs.count, bytes: 0)
    }

    @ViewBuilder private var page: some View {
        let back = { _ = stack.popLast() }
        let open = { (place: Place) in stack.append(place) }
        switch stack.last {
        case .album(let key)?:
            if let album = library.album(key) {
                AlbumScreen(library: library, album: album, now: now, liked: liked, back: back)
            }
        case .playlist(let id)?:
            if let playlist = library.playlists.first(where: { $0.id == id }) {
                PlaylistScreen(library: library, playlist: playlist, now: now, liked: liked, back: back)
            }
        case .settings?:
            SettingsScreen(
                hub: hub, storage: storage, back: back, pair: { open(.pair(nil)) },
                navidromeSaved: {
                    if let hub {
                        songs?.follow(hub)
                    }
                })
        case .pair(let link)?:
            PairScreen(
                hub: hub, link: link, back: back,
                done: {
                    stack.removeAll()
                    tab = .home
                }
            )
            .id(link)
        case nil:
            switch tab {
            case .home:
                HomeScreen(
                    library: library, recent: recent, liked: liked, hub: hub, songs: songs, open: open,
                    newPlaylist: { naming = true })
            case .library:
                LibraryScreen(library: library, section: $section, liked: liked, emptyLine: hub?.emptyLine, open: open)
            case .search:
                SearchScreen(
                    library: library, liked: liked, start: searchStart, emptyLine: hub?.emptyLine, open: open)
            }
        }
    }
}
