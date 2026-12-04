import SwiftUI

@main
struct StringPhoneApp: App {
    private let route: ScreenRoute
    private let source: LibrarySource
    private let opening: PairLink?
    @State private var store: LibraryStore

    init() {
        let arguments = ProcessInfo.processInfo.arguments
        route = ScreenRoute.from(arguments: arguments)
        source = LibrarySource.from(arguments: arguments)
        opening = PairLink.from(arguments: arguments)
        _store = State(
            initialValue: LibraryStore(
                pairings: KeychainPairingStore(), cache: SnapshotCache.standard(), session: HubClient.session()))
    }

    var body: some Scene {
        WindowGroup {
            Group {
                switch (route, source) {
                case (.fonts, _):
                    FontsScreen()
                case (_, .sample):
                    Shell(
                        route: route, library: SampleLibrary.library, now: SampleLibrary.nowPlaying,
                        recent: SampleLibrary.recent, searchStart: "harbour")
                case (_, .hub):
                    Shell(
                        route: route, library: store.library ?? .empty, now: nil, recent: [], hub: store,
                        opening: opening)
                        .modifier(KeepInStep(store: store))
                }
            }
            .preferredColorScheme(.dark)
        }
    }
}

/// Keeps the library in step with String on the PC while the app is open: a sync each time it comes to the front,
/// then every five minutes until it leaves.
private struct KeepInStep: ViewModifier {
    let store: LibraryStore
    @Environment(\.scenePhase) private var phase

    func body(content: Content) -> some View {
        content.task(id: phase) {
            guard phase == .active else {
                return
            }
            while !Task.isCancelled {
                await store.sync()
                try? await Task.sleep(for: .seconds(300))
            }
        }
    }
}
