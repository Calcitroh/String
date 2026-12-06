import Foundation
import Observation

/// Keeps the phone's copy in step with each library String sends: removes what String no longer has (asking first
/// when it's more than 20), and fetches what's missing from Navidrome, over Wi-Fi only until the first fill is done.
@MainActor
@Observable
final class SongSync {
    private(set) var store: SongStore
    private(set) var downloader: Downloader
    private let rootFolder: URL
    /// Navidrome ids of files String no longer has, waiting for the person's yes.
    private(set) var askingToRemove: [String]?
    /// Songs the phone should fetch but can't: no Navidrome login yet.
    private(set) var waitingForLogin = false

    private let login: @MainActor () -> NavidromeLogin?
    private let session: @MainActor (_ wifiOnly: Bool) -> URLSession
    private let defaults: UserDefaults
    /// Files the person chose to keep after String stopped listing them: not asked about again.
    @ObservationIgnored private var keptAnyway: Set<String> = []

    private var scope: String?
    private var scopeSuffix: String { scope.map { ".\(SnapshotCache.folderName(for: $0))" } ?? "" }
    private var filledKey: String { "songs.completeFill.v2" + scopeSuffix }
    private var keepKey: String { "songs.keep" + scopeSuffix }
    private var removalFailed = false

    private struct Inventory {
        let songs: [(id: String, navidrome: String?)]
        let complete: Bool
        let revisions: [String: String]
        let unmapped: Set<String>
    }
    @ObservationIgnored private var pending: Inventory?
    @ObservationIgnored private var working = false

    init(
        store: SongStore, downloader: Downloader, login: @escaping @MainActor () -> NavidromeLogin?,
        session: @escaping @MainActor (_ wifiOnly: Bool) -> URLSession, defaults: UserDefaults
    ) {
        rootFolder = store.folder
        self.store = store
        self.downloader = downloader
        self.login = login
        self.session = session
        self.defaults = defaults
        keptAnyway = Set(defaults.stringArray(forKey: "songs.keep") ?? [])
    }

    /// The app's own: the songs in Application Support, the login from the Keychain.
    static func standard() -> SongSync {
        let store = SongStore.standard()
        let logins = KeychainNavidromeLoginStore()
        let sync = SongSync(
            store: store, downloader: Downloader(store: store), login: { logins.load() },
            session: { NavidromeClient.session(wifiOnly: $0) }, defaults: .standard)
        let pairing = KeychainPairingStore().load()
        sync.select(pairing == nil ? SnapshotCache.standard().lastScope : pairing?.scope)
        return sync
    }

    func select(_ newScope: String?) {
        guard newScope != scope else { return }
        downloader.retire()
        scope = newScope
        let folder = newScope.map { rootFolder.appending(path: "profiles/\(SnapshotCache.folderName(for: $0))") } ?? rootFolder
        store = SongStore(folder: folder)
        // Before profiles, the songs lived in the songs folder itself: the first profile opened takes them in.
        if newScope != nil, store.adopt(from: rootFolder), let kept = defaults.stringArray(forKey: "songs.keep") {
            defaults.set(Array(Set(kept).union(defaults.stringArray(forKey: keepKey) ?? [])), forKey: keepKey)
            defaults.removeObject(forKey: "songs.keep")
        }
        downloader = Downloader(store: store)
        pending = nil
        askingToRemove = nil
        removalFailed = false
        waitingForLogin = false
        keptAnyway = Set(defaults.stringArray(forKey: keepKey) ?? [])
    }

    /// Brings the copy in step with `songs`; returns once the downloads it started have finished or paused.
    func follow(songs: [(id: String, navidrome: String?)], complete: Bool) async {
        queue(Inventory(songs: songs, complete: complete, revisions: [:], unmapped: []))
        await reconcile()
    }

    private func queue(_ inventory: Inventory) {
        pending = inventory
        askingToRemove = nil
        match(inventory)
    }

    private func match(_ inventory: Inventory) {
        store.match(inventory.songs, complete: inventory.complete, revisions: inventory.revisions)
    }

    private func reconcile() async {
        guard !working else { return }
        working = true
        defer { working = false }
        while let latest = pending {
            pending = nil
            await fill(latest)
            // The previous fill may have saved more files after the next inventory was queued.
            if let pending { match(pending) }
        }
    }

    private func fill(_ inventory: Inventory) async {
        let plan = DownloadPlan(songs: inventory.songs, complete: inventory.complete, kept: store.kept,
                                revisions: inventory.revisions, storedRevisions: store.files.compactMapValues(\.revision),
                                unmapped: inventory.unmapped)
        if inventory.complete {
            let live = Set(inventory.songs.compactMap { $0.navidrome })
            let stillKept = keptAnyway.subtracting(live)
            if stillKept != keptAnyway {
                keptAnyway = stillKept
                defaults.set(Array(stillKept), forKey: keepKey)
            }
            let listed = Set(inventory.songs.map { $0.id })
            // Without an owner in a legacy index, a missing song could be any one of those files.
            let allAccountedFor = inventory.songs.allSatisfy { song in
                song.navidrome.map { store.hasCopy(navidrome: $0) } ?? false
            }
            let gone = plan.remove.filter { id in
                guard !keptAnyway.contains(id) else { return false }
                guard let file = store.files[id] else { return false }
                return file.owners.isEmpty ? allAccountedFor : file.owners.isDisjoint(with: listed)
            }
            if gone.count > DownloadPlan.askAbove {
                askingToRemove = gone
            } else {
                removalFailed = !store.remove(gone)
            }
        }
        waitingForLogin = false
        if !plan.fetch.isEmpty {
            guard let login = login(), let client = try? NavidromeClient(login: login, session: session(!filledOnce)) else {
                waitingForLogin = true
                return
            }
            let activeStore = store
            await downloader.run(plan, client: client)
            guard store === activeStore, pending == nil, case .finished(skipped: 0) = downloader.state else { return }
        }
        guard !filledOnce, inventory.complete, !inventory.songs.isEmpty, plan.notInNavidrome.isEmpty else { return }
        let upToDate = inventory.songs.allSatisfy { song in
            guard let id = song.navidrome, let file = store.files[id] else { return false }
            return inventory.revisions[song.id].map { $0 == file.revision } ?? true
        }
        if upToDate { defaults.set(true, forKey: filledKey) }
    }

    /// The foreground loop connects the two stores even before pairing. Subsequent manual syncs use the same reconciler.
    func follow(_ hub: LibraryStore) {
        hub.songSync = self
        submit(hub)
    }

    func submit(_ hub: LibraryStore) {
        select(hub.scope)
        guard let library = hub.library else { return }
        let inventory = Inventory(
            songs: library.songs.map { ($0.id, $0.navidrome) }, complete: library.confirmedComplete,
            revisions: Dictionary(library.songs.compactMap { song in song.revision.map { (song.id, $0) } },
                                  uniquingKeysWith: { first, _ in first }),
            unmapped: Set(library.songs.filter(\.mappingMissing).map(\.id)))
        queue(inventory)
        Task { await reconcile() }
    }

    private var filledOnce: Bool { defaults.bool(forKey: filledKey) }

    /// Fetches one song now, whole, ahead of the rest, and says how it went: `.missing` is this song alone (Navidrome
    /// hasn't got it), the others (no login, the PC away, no room) hold for the rest of the list.
    func fetchNow(_ song: Song) async -> PlaybackFetchResult {
        guard let id = song.navidrome else {
            return .missing
        }
        if store.file(navidrome: id, song: song.id) != nil {
            return .ready
        }
        guard !song.mappingMissing else { return .missing }
        guard let login = login() else {
            return .noLogin
        }
        let client: NavidromeClient
        do {
            client = try NavidromeClient(login: login, session: session(false))
        } catch {
            return .failed(.badAddress)
        }
        let item = DownloadPlan.Fetch(song: song.id, navidrome: id, revision: song.revision)
        if let error = await downloader.fetch(item, with: client, asked: true) { return PlaybackFetchResult(error) }
        return .ready
    }

    /// The question Home asks when String no longer has many songs that are on the phone.
    var question: String? {
        askingToRemove.map { "String on your PC no longer has \(songCount($0.count)). Remove them from this phone?" }
    }

    func removeAsked() {
        if let gone = askingToRemove {
            guard store.remove(gone) else { removalFailed = true; return }
            removalFailed = false
        }
        askingToRemove = nil
    }

    func keepAsked() {
        keptAnyway.formUnion(askingToRemove ?? [])
        defaults.set(Array(keptAnyway), forKey: keepKey)
        askingToRemove = nil
    }

    /// What Home says about the songs coming over, or nil when there's nothing to say.
    var line: String? {
        if removalFailed || store.indexProblem { return "This phone couldn't update its offline song list." }
        return waitingForLogin ? "Add your Navidrome login in Settings to bring your songs over." : downloader.state.line
    }

    /// What Settings shows: how many of the library's songs are on the phone, and the space the files take.
    func storage(songs: [(id: String, navidrome: String?)]) -> Storage {
        let here = songs.filter { song in song.navidrome.map { store.hasCopy(navidrome: $0) } ?? false }.count
        return Storage(onPhone: here, total: songs.count, bytes: store.bytes)
    }
}
