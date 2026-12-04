import SwiftUI

@main
struct StringPhoneApp: App {
    private let route: ScreenRoute
    private let source: LibrarySource
    private let opening: PairLink?
    @State private var store: LibraryStore
    @State private var songs = SongSync.standard()

    init() {
        let arguments = ProcessInfo.processInfo.arguments
        route = ScreenRoute.from(arguments: arguments)
        source = LibrarySource.from(arguments: arguments)
        opening = PairLink.from(arguments: arguments)
        if let login = NavidromeLogin.from(arguments: arguments) {
            try? KeychainNavidromeLoginStore().save(login)
        }
        _store = State(
            initialValue: LibraryStore(
                pairings: KeychainPairingStore(), cache: SnapshotCache.standard(), session: HubClient.session()))
    }

    var body: some Scene {
        WindowGroup {
            Group {
                switch source {
                case .sample:
                    Shell(
                        route: route, library: SampleLibrary.library, now: SampleLibrary.nowPlaying,
                        recent: SampleLibrary.recent, searchStart: "harbour")
                case .hub:
                    Shell(
                        route: route, library: store.library ?? .empty, now: nil, recent: [], hub: store,
                        songs: songs, opening: opening)
                        .modifier(KeepInStep(store: store, songs: songs))
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}

/// Keeps the library in step with String on the PC while the app is open: a sync each time it comes to the front,
/// then every five minutes until it leaves. After each sync the phone's copy of the songs follows the library.
private struct KeepInStep: ViewModifier {
    let store: LibraryStore
    let songs: SongSync
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content.task(id: phase) {
            guard phase == .active else {
                return
            }
            while !Task.isCancelled {
                await store.sync()
                songs.follow(store)
                try? await Task.sleep(for: .seconds(300))
            }
        }
    }
}
