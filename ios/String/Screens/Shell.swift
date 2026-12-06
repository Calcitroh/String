import SwiftUI
import UIKit

/// A page opened on top of a tab: an album, a playlist, Settings.
enum Place: Hashable {
    case album(String)
    case artist(String)
    case playlist(String)
    case settings
    /// Pairing with String; with the link from String's QR code when the Camera opened one.
    case pair(PairLink?)
    /// Stats: the PC's count of your listening.
    case stats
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
///
/// Only the mini player and the screens over everything read the player's position, which moves four times a second;
/// the shell and its pages read just which song plays, so a page doesn't redraw while a song plays on.
struct Shell: View {
    let library: Library
    /// What the mockups show playing; with a player, what it plays.
    private let given: NowPlaying?
    /// The screenshot run's `week` route: Home opens scrolled down to last week's card.
    private let homeStart: String?
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    /// The mockups' albums played lately; with String on the PC, the phone keeps its own (`lately`).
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
    /// What Search holds, kept while a result is open.
    @State private var searchQuery: String
    @State private var lately: PlayedLately
    /// The keyboard is up: the mini player and the tab bar step aside rather than ride up over the page.
    @State private var typing = false
    /// The PC's listening Stats, kept on the phone; the mockups' made-up week.
    @State private var stats: StatsStore
    /// String's genre buttons, kept on the phone; the mockups' made-up ones.
    @State private var genres: GenreStore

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
        case .stats: stack = [.stats]
        case .week: break
        }
        homeStart = route == .week ? HomeScreen.weekCard : nil
        if hub != nil, let opening {
            (tab, stack, overlay) = (.home, [.pair(opening)], nil)
        }
        _tab = State(initialValue: tab)
        _section = State(initialValue: section)
        _stack = State(initialValue: stack)
        _overlay = State(initialValue: overlay)
        _naming = State(initialValue: naming)
        _searchQuery = State(initialValue: searchStart)
        _lately = State(initialValue: hub == nil ? PlayedLately() : PlayedLately.load())
        _stats = State(initialValue: hub == nil ? StatsStore(sample: .sample(library)) : .standard())
        _genres = State(initialValue: hub == nil ? GenreStore(sample: .sample(library)) : .standard())
    }

    /// The song playing once its sound is on: what Played lately counts.
    private var heard: String? {
        player?.soundOn == true ? playing : nil
    }

    /// The song playing, by id: changes when the song does, not as it plays on.
    private var playing: String? {
        player?.queue?.current ?? given?.song.id
    }

    private var playedLately: [String] {
        hub == nil ? recent : lately.albums(in: library)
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
                if !typing {
                    Playing(given: given) { now in
                        MiniPlayer(
                            now: now, liked: liked.contains(now.song.id), tint: library.tint, coverTint: coverTint,
                            open: { overlay = .nowPlaying })
                    }
                    TabBar(tab: $tab, tint: library.tint)
                }
            }
            if overlay != nil {
                Playing(given: given) { now in
                    over(now)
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
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillShowNotification)) { _ in
            typing = true
        }
        .onReceive(NotificationCenter.default.publisher(for: UIResponder.keyboardWillHideNotification)) { _ in
            typing = false
        }
        .onChange(of: heard) { _, id in
            // Counted once its sound has started: a song waiting for the PC that never plays isn't "played".
            guard hub != nil, let id, lately.songs.first != id else { return }
            lately.heard(id)
            lately.save()
        }
        .modifier(LockArt(album: playing.flatMap { library.song($0)?.albumKey }, tint: coverTint))
        .onOpenURL { url in
            guard hub != nil, let link = PairLink.parse(url) else {
                return
            }
            overlay = nil
            stack = [.pair(link)]
        }
    }

    /// Now Playing, the queue or Lyrics, over everything.
    @ViewBuilder private func over(_ now: NowPlaying) -> some View {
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
            QueueScreen(
                library: library, now: now, liked: liked,
                recent: lately.list(in: library, leaving: now.song.id), close: { overlay = nil })
        case .lyrics?:
            LyricsScreen(song: now.song, hub: hub, stillPosition: given?.position ?? 0, coverTint: coverTint,
                         close: { overlay = .nowPlaying })
                .id(now.song.id)
        case nil:
            EmptyView()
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
                AlbumScreen(library: library, album: album, playing: playing, liked: liked, back: back, open: open)
            } else {
                GonePage(what: "album", back: back)
            }
        case .artist(let key)?:
            if let artist = library.artists.first(where: { $0.key == key }) {
                ArtistScreen(library: library, artist: artist, playing: playing, liked: liked, back: back, open: open)
            } else {
                GonePage(what: "artist", back: back)
            }
        case .playlist(let id)?:
            if let playlist = library.playlists.first(where: { $0.id == id }) {
                PlaylistScreen(library: library, playlist: playlist, playing: playing, liked: liked, back: back)
            } else {
                GonePage(what: "playlist", back: back)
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
        case .stats?:
            StatsScreen(store: stats, library: library, hub: hub, back: back, open: open, covered: overlay != nil)
        case nil:
            switch tab {
            case .home:
                HomeScreen(
                    library: library, recent: playedLately, liked: liked, hub: hub, songs: songs, stats: stats,
                    genres: genres, open: open,
                    newPlaylist: { naming = true },
                    openLiked: {
                        section = .liked
                        tab = .library
                    },
                    playing: playing, start: homeStart)
            case .library:
                LibraryScreen(
                    library: library, section: $section, liked: liked, emptyLine: hub?.emptyLine, open: open,
                    playing: playing)
            case .search:
                SearchScreen(
                    library: library, liked: liked, query: $searchQuery, emptyLine: hub?.emptyLine, playing: playing,
                    open: open)
            }
        }
    }
}

/// Reads the player's position for what shows it: the mini player and the screens over everything. Nothing when no song
/// is loaded.
private struct Playing<Content: View>: View {
    let given: NowPlaying?
    @ViewBuilder let content: (NowPlaying) -> Content
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        if let now = player?.now ?? given {
            content(now)
        }
    }
}
