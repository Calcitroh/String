import Foundation
import Observation

enum SyncStatus: Equatable, Sendable {
    case notPaired
    /// Paired, fetching the library for the first time.
    case syncing
    /// The phone's copy matched String's at this time.
    case synced(Date)
    /// The last sync didn't work; the phone shows its copy from the date given (nil: it has none).
    case away(Date?, HubError)
    /// String on the PC no longer knows this phone (removed there); the copy stays until a new pairing.
    case forgotten
}

/// The library the phone shows and how it keeps it in step with String on the PC: the kept copy loads at start, then
/// each `sync()` asks String for the library only when it changed (its ETag), and says plainly why it couldn't.
@MainActor
@Observable
final class LibraryStore {
    private(set) var library: Library?
    private(set) var status: SyncStatus
    private(set) var pairing: Pairing?
    /// When the phone's copy was last known to match String's.
    private(set) var syncedAt: Date?
    /// String had read its whole library when it sent this copy: only then may songs leave the phone.
    private(set) var complete = false

    /// The changes made on this phone that String hasn't had yet.
    let changes: ChangeLog
    /// The sync a change started, for the tests to wait on.
    @ObservationIgnored private(set) var changeSync: Task<Void, Never>?

    private let pairings: PairingStore
    private let cache: SnapshotCache
    private let session: URLSession
    private let now: () -> Date
    @ObservationIgnored private var etag: String?
    @ObservationIgnored private var running = false

    init(
        pairings: PairingStore, cache: SnapshotCache, session: URLSession, changes: ChangeLog,
        now: @escaping () -> Date = Date.init
    ) {
        self.pairings = pairings
        self.changes = changes
        self.cache = cache
        self.session = session
        self.now = now
        let pairing = pairings.load()
        var library: Library?
        var etag: String?
        var syncedAt: Date?
        var complete = false
        if let kept = cache.load(), let snapshot = try? Snapshot.decode(kept.body) {
            library = Library(snapshot: snapshot)
            etag = kept.etag
            syncedAt = kept.at
            complete = snapshot.complete
        }
        self.complete = complete
        self.pairing = pairing
        self.library = library
        self.etag = etag
        self.syncedAt = syncedAt
        status = pairing == nil ? .notPaired : syncedAt.map { .synced($0) } ?? .syncing
    }

    /// Brings the copy up to date with String, if the phone is paired and String answers.
    func sync() async {
        guard let pairing else {
            if status != .forgotten {
                status = .notPaired
            }
            return
        }
        guard !running else {
            return
        }
        running = true
        defer { running = false }
        let before = status
        if library == nil {
            status = .syncing
        }
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        let fetched: SnapshotFetch
        do {
            fetched = try await client.snapshot(token: pairing.token, etag: library == nil ? nil : etag)
        } catch {
            switch error {
            case .unpaired: forget()
            case .cancelled: status = before
            default: status = .away(syncedAt, error)
            }
            return
        }
        switch fetched {
        case .unchanged:
            let at = now()
            syncedAt = at
            status = .synced(at)
        case .new(let body, let tag):
            let snapshot: Snapshot
            do {
                snapshot = try Snapshot.decode(body)
            } catch {
                status = .away(syncedAt, error == .newerString ? .newerString : .unexpected(200))
                return
            }
            let at = now()
            library = Library(snapshot: snapshot)
            complete = snapshot.complete
            etag = tag
            syncedAt = at
            status = .synced(at)
            try? cache.save(body: body, etag: tag, at: at)
        }
    }

    /// Pairs with String at `link` and fetches the library; returns why it didn't work, or nil.
    func pair(_ link: PairLink, name: String) async -> HubError? {
        let client = HubClient(host: link.host, port: link.port, session: session)
        let paired: Paired
        do {
            paired = try await client.pair(code: link.code, name: name)
        } catch {
            return error
        }
        let made = Pairing(host: link.host, port: link.port, token: paired.token, phone: paired.phone)
        try? pairings.save(made)
        pairing = made
        etag = nil
        status = .syncing
        await sync()
        return nil
    }

    /// Forgets the pairing on this phone. The copy of the library stays.
    func unpair() {
        pairings.clear()
        pairing = nil
        status = .notPaired
    }

    private func forget() {
        pairings.clear()
        pairing = nil
        status = .forgotten
    }

    func like(_ song: String) {}

    func unlike(_ song: String) {}

    /// Makes a playlist named `name` and returns its id.
    func newPlaylist(named name: String) -> String { "" }

    func add(_ song: String, to playlist: String) {}

    func remove(_ song: String, from playlist: String) {}

    /// What Home says about the phone's changes, or nil when there's nothing to say.
    var changesLine: String? { nil }

    /// The quiet sentence Home shows when the phone can't sync, or nil when all is well.
    var awayLine: String? {
        switch status {
        case .forgotten:
            return "String on your PC forgot this phone. Pair again in Settings."
        case .away(let at, let error):
            let copy = at.map { " This is your copy from \(Self.when($0, now: now()))." } ?? ""
            switch error {
            case .stringClosed:
                return "String isn't open on your PC." + copy
            case .unreachable:
                return "Can't reach your PC. Is Tailscale on?" + copy
            case .notReady:
                return "String on your PC is still reading your library." + copy
            case .newerString:
                return "String on your PC is newer than this app. Update String for iPhone to sync again."
            case .unpaired:
                return "String on your PC forgot this phone. Pair again in Settings."
            case .refused(let words):
                return words + copy
            case .unexpected:
                return "Couldn't sync with String on your PC." + copy
            case .cancelled:
                return nil
            }
        default:
            return nil
        }
    }

    /// What Library and Search say while there's no library to show, or nil when there is one.
    var emptyLine: String? {
        if let library, !library.songs.isEmpty {
            return nil
        }
        switch status {
        case .notPaired, .forgotten:
            return library == nil
                ? "Pair with String on your PC to see your library here."
                : "Your library in String on your PC has no songs yet."
        case .syncing:
            return "Getting your library from String on your PC…"
        case .synced:
            return "Your library in String on your PC has no songs yet."
        case .away:
            return awayLine
        }
    }

    /// Why pairing didn't work, in plain words; nil when there's nothing to say.
    static func pairingProblem(_ error: HubError) -> String? {
        switch error {
        case .refused(let words):
            words
        case .stringClosed:
            "Nothing answered there. Is String open on your PC, with Let my phone connect on in Settings → Phone?"
        case .unreachable:
            "Can't reach your PC. Check the address, and that Tailscale is on here and on the PC."
        case .notReady:
            "String on your PC is still reading your library. Try again in a moment."
        case .unpaired:
            "String on your PC didn't take this phone. Make a new code there and try again."
        case .newerString:
            "String on your PC is newer than this app. Update String for iPhone first."
        case .unexpected:
            "Pairing didn't work. Make a new code in String on your PC and try again."
        case .cancelled:
            nil
        }
    }

    /// "9:40" for today, "Dec 3" for another day.
    static func when(_ date: Date, now: Date) -> String {
        Calendar.current.isDate(date, inSameDayAs: now)
            ? date.formatted(date: .omitted, time: .shortened)
            : date.formatted(.dateTime.month(.abbreviated).day())
    }
}
