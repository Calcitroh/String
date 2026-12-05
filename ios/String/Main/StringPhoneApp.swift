import Network
import SwiftUI

@main
struct StringPhoneApp: App {
    private let route: ScreenRoute
    private let lyricsOpen: Bool
    private let source: LibrarySource
    private let opening: PairLink?
    /// `-play`: the screenshot run starts the library playing, Songs from the top, once songs are on the phone.
    private let playAtStart: Bool
    /// `-try-changes`: the screenshot run likes the library's second song and makes "Road trip" with its first two,
    /// once the library is in.
    private let tryChanges: Bool
    /// `-playlist <name>`: the playlist `-screen playlist` opens.
    private let playlist: String?
    @State private var store: LibraryStore
    @State private var songs: SongSync
    @State private var covers = CoverStore()
    @State private var player: PlayerEngine

    init() {
        let arguments = ProcessInfo.processInfo.arguments
        let launch = ScreenRoute.launch(arguments: arguments)
        route = launch.screen
        lyricsOpen = launch.lyricsOpen
        source = LibrarySource.from(arguments: arguments)
        opening = PairLink.from(arguments: arguments)
        playAtStart = arguments.contains("-play")
        tryChanges = arguments.contains("-try-changes")
        playlist = ScreenRoute.playlist(arguments: arguments)
        if let login = NavidromeLogin.from(arguments: arguments) {
            try? KeychainNavidromeLoginStore().save(login)
        }
        let store = LibraryStore(
            pairings: KeychainPairingStore(), cache: SnapshotCache.standard(), session: HubClient.session(),
            changes: ChangeLog.standard())
        let songs = SongSync.standard()
        _store = State(initialValue: store)
        _songs = State(initialValue: songs)
        _player = State(
            initialValue: PlayerEngine(
                library: { store.library ?? .empty },
                file: { song in song.navidrome.flatMap { songs.store.file(navidrome: $0) } },
                fetch: { song in await songs.fetchNow(song) },
                // What was heard goes to String's Stats with the phone's other changes.
                heard: { kind, started, ended in store.changes.play(kind, started: started, ended: ended) }))
    }

    var body: some Scene {
        WindowGroup {
            Group {
                switch source {
                case .sample:
                    Shell(
                        route: route, library: SampleLibrary.library, now: SampleLibrary.nowPlaying,
                        recent: SampleLibrary.recent, searchStart: "harbour", lyricsOpen: lyricsOpen)
                case .hub:
                    Shell(
                        route: route, library: store.library ?? .empty, now: lyricsScreenshot, recent: [], hub: store,
                        songs: songs, opening: opening, playlist: playlist, lyricsOpen: lyricsOpen)
                        .modifier(KeepInStep(store: store, songs: songs, covers: covers))
                        .environment(covers)
                        .environment(player)
                        .environment(store)
                        .task {
                            guard playAtStart else {
                                return
                            }
                            while !Task.isCancelled, store.library == nil || songs.store.kept.isEmpty {
                                try? await Task.sleep(for: .milliseconds(200))
                            }
                            if let library = store.library {
                                player.play(library.songs.map(\.id), from: 0, context: .songs)
                            }
                        }
                        .task {
                            guard tryChanges else {
                                return
                            }
                            while !Task.isCancelled, (store.library?.songs.count ?? 0) < 2 {
                                try? await Task.sleep(for: .milliseconds(200))
                            }
                            guard let list = store.library?.songs, list.count >= 2 else {
                                return
                            }
                            store.like(list[1].id)
                            let trip = store.newPlaylist(named: "Road trip")
                            store.add(list[0].id, to: trip)
                            store.add(list[1].id, to: trip)
                        }
                }
            }
            .preferredColorScheme(.dark)
        }
    }

    /// The simulator's short test tones finish before it can take a picture. Show a paused position on this route.
    private var lyricsScreenshot: NowPlaying? {
        guard lyricsOpen, let song = store.library?.songs.first(where: { $0.navidrome != nil }) else { return nil }
        return NowPlaying(song: song, position: 12, playing: false)
    }
}

/// Keeps the library in step with String on the PC while the app is open: a sync each time it comes to the front,
/// then every five minutes until it leaves. After each sync the phone's copy of the songs follows the library.
private struct KeepInStep: ViewModifier {
    private static let coverSession = NavidromeClient.session(wifiOnly: true)
    let store: LibraryStore
    let songs: SongSync
    let covers: CoverStore
    @Environment(\.scenePhase) private var phase
    @State private var wifi = false
    @State private var loginRevision = 0

    private struct CoverPass: Equatable {
        let active, wifi, paired: Bool
        let synced: Date?
        let loginRevision: Int
    }

    func body(content: Content) -> some View {
        let pass = CoverPass(active: phase == .active, wifi: wifi, paired: store.pairing != nil,
                             synced: store.syncedAt, loginRevision: loginRevision)
        content
            .task(id: phase) {
                guard phase == .active else { return }
                while !Task.isCancelled {
                    await store.sync()
                    guard !Task.isCancelled else { return }
                    songs.follow(store)
                    await store.fillLyrics(kept: songs.store.kept)
                    try? await Task.sleep(for: .seconds(300))
                }
            }
            .task(id: phase) {
                guard phase == .active else {
                    wifi = false
                    return
                }
                #if targetEnvironment(simulator)
                // The screenshot stand-ins run on the Mac's loopback, sometimes reached over its virtual Ethernet.
                let monitor = NWPathMonitor(prohibitedInterfaceTypes: [.cellular])
                #else
                let monitor = NWPathMonitor(requiredInterfaceType: .wifi)
                #endif
                defer { monitor.cancel() }
                for await path in monitor {
                    guard !Task.isCancelled else { return }
                    wifi = path.status == .satisfied && !path.isExpensive && !path.isConstrained
                }
            }
            .onReceive(NotificationCenter.default.publisher(for: KeychainNavidromeLoginStore.didSave)) { _ in
                loginRevision += 1
            }
            .task(id: pass) {
                guard pass.active, let library = store.library else { return }
                let login = pass.wifi && pass.paired ? KeychainNavidromeLoginStore().load() : nil
                let client = login.flatMap { try? NavidromeClient(login: $0, session: Self.coverSession) }
                await covers.follow(library, active: pass.active, wifi: pass.wifi, client: client)
            }
    }
}
