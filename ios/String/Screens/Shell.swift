import SwiftUI

/// A page opened on top of a tab: an album, a playlist, Settings.
enum Place: Hashable {
    case album(String)
    case playlist(String)
    case settings
}

/// What covers the whole screen, tab bar and all.
enum Overlay {
    case nowPlaying, queue
}

/// The app around the pages: the current tab or page, the mini player and String's tab bar, with Now Playing and the
/// queue over everything when open.
struct Shell: View {
    let library: Library
    let now: NowPlaying
    let recent: [String]
    @State private var tab: Tab
    @State private var section: LibrarySection
    @State private var stack: [Place]
    @State private var overlay: Overlay?

    init(route: ScreenRoute, library: Library, now: NowPlaying, recent: [String]) {
        self.library = library
        self.now = now
        self.recent = recent
        var tab = Tab.home
        var section = LibrarySection.albums
        var stack: [Place] = []
        var overlay: Overlay?
        switch route {
        case .home, .fonts: break
        case .albums: (tab, section) = (.library, .albums)
        case .artists: (tab, section) = (.library, .artists)
        case .songs: (tab, section) = (.library, .songs)
        case .liked: (tab, section) = (.library, .liked)
        case .playlist:
            (tab, section) = (.library, .playlists)
            stack = library.playlists.first.map { [.playlist($0.id)] } ?? []
        case .album:
            tab = .library
            stack = library.albums.first.map { [.album($0.key)] } ?? []
        case .nowplaying: overlay = .nowPlaying
        case .queue: overlay = .queue
        case .search: tab = .search
        case .settings: stack = [.settings]
        }
        _tab = State(initialValue: tab)
        _section = State(initialValue: section)
        _stack = State(initialValue: stack)
        _overlay = State(initialValue: overlay)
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
                MiniPlayer(
                    now: now, liked: liked.contains(now.song.id), tint: library.tint, coverTint: coverTint,
                    open: { overlay = .nowPlaying })
                TabBar(tab: $tab, tint: library.tint)
            }
            switch overlay {
            case .nowPlaying?:
                NowPlayingScreen(
                    library: library, now: now, liked: liked.contains(now.song.id),
                    close: { overlay = nil }, queue: { overlay = .queue })
            case .queue?:
                QueueScreen(library: library, now: now, liked: liked, close: { overlay = nil })
            case nil:
                EmptyView()
            }
        }
        .onChange(of: tab) {
            stack.removeAll()
        }
    }

    private var coverTint: Tint? {
        library.art == .tinted ? library.tint : nil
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
            SettingsScreen(back: back)
        case nil:
            switch tab {
            case .home:
                HomeScreen(library: library, recent: recent, liked: liked, open: open)
            case .library:
                LibraryScreen(library: library, section: $section, liked: liked, open: open)
            case .search:
                SearchScreen(library: library, liked: liked, open: open)
            }
        }
    }
}
