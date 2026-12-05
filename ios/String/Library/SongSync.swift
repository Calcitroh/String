import Foundation
import Observation

/// Keeps the phone's copy in step with each library String sends: removes what String no longer has (asking first
/// when it's more than 20), and fetches what's missing from Navidrome, over Wi-Fi only until the first fill is done.
@MainActor
@Observable
final class SongSync {
    let store: SongStore
    let downloader: Downloader
    /// Navidrome ids of files String no longer has, waiting for the person's yes.
    private(set) var askingToRemove: [String]?
    /// Songs the phone should fetch but can't: no Navidrome login yet.
    private(set) var waitingForLogin = false

    private let login: @MainActor () -> NavidromeLogin?
    private let session: @MainActor (_ wifiOnly: Bool) -> URLSession
    private let defaults: UserDefaults
    /// Files the person chose to keep after String stopped listing them: not asked about again.
    @ObservationIgnored private var keptAnyway: Set<String> = []

    private static let filledKey = "songs.filledOnce"

    init(
        store: SongStore, downloader: Downloader, login: @escaping @MainActor () -> NavidromeLogin?,
        session: @escaping @MainActor (_ wifiOnly: Bool) -> URLSession, defaults: UserDefaults
    ) {
        self.store = store
        self.downloader = downloader
        self.login = login
        self.session = session
        self.defaults = defaults
    }

    /// The app's own: the songs in Application Support, the login from the Keychain.
    static func standard() -> SongSync {
        let store = SongStore.standard()
        let logins = KeychainNavidromeLoginStore()
        return SongSync(
            store: store, downloader: Downloader(store: store), login: { logins.load() },
            session: { NavidromeClient.session(wifiOnly: $0) }, defaults: .standard)
    }

    /// Brings the copy in step with `songs`; returns once the downloads it started have finished or paused.
    func follow(songs: [(id: String, navidrome: String?)], complete: Bool) async {
        let plan = DownloadPlan(songs: songs, complete: complete, kept: store.kept)
        let gone = plan.remove.filter { !keptAnyway.contains($0) }
        if gone.count > DownloadPlan.askAbove {
            askingToRemove = gone
        } else {
            askingToRemove = nil
            store.remove(gone)
        }
        guard !plan.fetch.isEmpty else {
            waitingForLogin = false
            return
        }
        guard let login = login(), let client = try? NavidromeClient(login: login, session: session(!filledOnce))
        else {
            waitingForLogin = true
            return
        }
        waitingForLogin = false
        guard !downloader.isRunning else {
            return
        }
        await downloader.run(plan, client: client)
        if case .finished = downloader.state {
            defaults.set(true, forKey: Self.filledKey)
        }
    }

    /// Follows the library the hub holds, without waiting for the downloads (they run on while the app is open).
    func follow(_ hub: LibraryStore) {
        guard let library = hub.library else {
            return
        }
        let songs: [(id: String, navidrome: String?)] = library.songs.map { ($0.id, $0.navidrome) }
        let complete = hub.complete
        Task { await self.follow(songs: songs, complete: complete) }
    }

    private var filledOnce: Bool {
        defaults.bool(forKey: Self.filledKey)
    }

    /// Fetches one song now, whole, ahead of the rest, and says how it went: `.missing` is this song alone (Navidrome
    /// hasn't got it), the others (no login, the PC away, no room) hold for the rest of the list.
    func fetchNow(_ song: Song) async -> PlaybackFetchResult {
        guard let id = song.navidrome else {
            return .missing
        }
        if store.file(navidrome: id) != nil {
            return .ready
        }
        guard let login = login() else {
            return .noLogin
        }
        let client: NavidromeClient
        do {
            client = try NavidromeClient(login: login, session: session(false))
        } catch {
            return .failed(.badAddress)
        }
        let target = store.incoming(navidrome: id)
        do {
            try await client.download(id: id, to: target)
        } catch {
            return PlaybackFetchResult(error)
        }
        do {
            try store.keep(navidrome: id, from: target)
            return .ready
        } catch {
            return .failed(.couldNotSave)
        }
    }

    /// The question Home asks when String no longer has many songs that are on the phone.
    var question: String? {
        askingToRemove.map { "String on your PC no longer has \(songCount($0.count)). Remove them from this phone?" }
    }

    func removeAsked() {
        if let gone = askingToRemove {
            store.remove(gone)
        }
        askingToRemove = nil
    }

    func keepAsked() {
        keptAnyway.formUnion(askingToRemove ?? [])
        askingToRemove = nil
    }

    /// What Home says about the songs coming over, or nil when there's nothing to say.
    var line: String? {
        waitingForLogin ? "Add your Navidrome login in Settings to bring your songs over." : downloader.state.line
    }

    /// What Settings shows: how many of the library's songs are on the phone, and the space the files take.
    func storage(songs: [(id: String, navidrome: String?)]) -> Storage {
        let kept = store.kept
        let here = songs.filter { song in song.navidrome.map { kept.contains($0) } ?? false }.count
        return Storage(onPhone: here, total: songs.count, bytes: store.bytes)
    }
}
