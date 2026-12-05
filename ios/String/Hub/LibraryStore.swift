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
/// each `sync()` hands String the changes made on the phone and asks for the library only when it changed (its
/// ETag), and says plainly why it couldn't.
@MainActor
@Observable
final class LibraryStore {
    /// What the phone shows: String's last library with the phone's changes on top.
    var library: Library? { base?.applying(taken + changes.pending) }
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

    /// String's last library, as it sent it.
    private var base: Library?
    /// Changes String has taken that its copy on the phone doesn't show yet: shown until its next copy comes. String
    /// answers them only once its own copy has them, so an unchanged copy has the last word too.
    private var taken: [Change] = []
    /// String's last answer: it isn't taking this phone's changes yet (its switch is off, or it's older).
    private var waiting = false
    /// The changes String passed over in the last sync, with why.
    private var skipped: [ChangesReply.Skipped] = []
    /// How many changes go in one call: well under the 1 MiB String takes, even with long names.
    static let part = 500

    private let pairings: PairingStore
    private let cache: SnapshotCache
    private let session: URLSession
    private let lyrics: LyricsStore
    private var lyricsShifts: [String: Double] = [:]
    private let now: () -> Date
    @ObservationIgnored private var etag: String?
    @ObservationIgnored private var running = false
    /// A change came in while a sync ran: it goes round once more.
    @ObservationIgnored private var again = false

    init(
        pairings: PairingStore, cache: SnapshotCache, session: URLSession, changes: ChangeLog,
        now: @escaping () -> Date = Date.init
    ) {
        self.pairings = pairings
        self.changes = changes
        self.cache = cache
        self.session = session
        lyrics = LyricsStore(folder: cache.folder.appending(path: "lyrics"), now: now)
        self.now = now
        let pairing = pairings.load()
        var library: Library?
        var etag: String?
        var syncedAt: Date?
        var complete = false
        var shifts: [String: Double] = [:]
        if let kept = cache.load(), let snapshot = try? Snapshot.decode(kept.body) {
            library = Library(snapshot: snapshot)
            etag = kept.etag
            syncedAt = kept.at
            complete = snapshot.complete
            shifts = snapshot.lyricsShift
        }
        lyricsShifts = shifts
        self.complete = complete
        self.pairing = pairing
        base = library
        self.etag = etag
        self.syncedAt = syncedAt
        status = pairing == nil ? .notPaired : syncedAt.map { .synced($0) } ?? .syncing
    }

    /// Hands String the phone's changes, then brings the copy up to date, if the phone is paired and String answers.
    func sync() async {
        guard pairing != nil else {
            if status != .forgotten {
                status = .notPaired
            }
            return
        }
        guard !running else {
            again = true
            return
        }
        running = true
        defer { running = false }
        skipped = []
        repeat {
            again = false
            await syncOnce()
        } while again && pairing != nil
    }

    private func syncOnce() async {
        guard let pairing else {
            return
        }
        let before = status
        if base == nil {
            status = .syncing
        }
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        let fetched: SnapshotFetch
        do {
            try await send(client, token: pairing.token)
            fetched = try await client.snapshot(token: pairing.token, etag: base == nil ? nil : etag)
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
            taken = []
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
            base = Library(snapshot: snapshot)
            lyricsShifts = snapshot.lyricsShift
            taken = []
            complete = snapshot.complete
            etag = tag
            syncedAt = at
            status = .synced(at)
            try? cache.save(body: body, etag: tag, at: at)
        }
    }

    func lyricsShift(_ song: String) -> Double {
        (min(30, max(-30, lyricsShifts[song] ?? 0)) * 10).rounded() / 10
    }

    func songLyrics(_ song: String, localOnly: Bool) async throws -> SongLyrics {
        return try await lyrics.load(song: song, pairing: pairing, session: session, localOnly: localOnly,
                                     snapshotShift: lyricsShift(song), snapshotDate: syncedAt)
    }

    func fillLyrics(kept: Set<String>) async {
        guard case .synced = status, let pairing, let base, !kept.isEmpty else { return }
        let ids = base.songs.compactMap { song in
            song.navidrome.map { kept.contains($0) } == true ? song.id : nil
        }
        await lyrics.fill(songs: ids, pairing: pairing, session: session)
    }

    /// Hands String the waiting changes, oldest first, in parts. Throws only when String can't be reached or forgot
    /// this phone: a String that isn't taking changes (switch off, older, or troubled) never holds the library up.
    private func send(_ client: HubClient, token: String) async throws(HubError) {
        while !changes.pending.isEmpty {
            let part = Array(changes.pending.prefix(Self.part))
            let reply: ChangesReply
            do {
                reply = try await client.send(token: token, device: changes.device, changes: part)
            } catch {
                switch error {
                case .unexpected, .newerString:
                    waiting = true
                    return
                case .notReady:
                    return
                case .unpaired, .refused, .stringClosed, .unreachable, .cancelled:
                    throw error
                }
            }
            waiting = reply.waiting
            skipped += reply.skipped
            let passed = Set(reply.skipped.map(\.seq))
            taken += part.filter { $0.seq <= reply.applied && !passed.contains($0.seq) }
            let left = changes.pending.count
            changes.drop(through: reply.applied)
            if reply.waiting || changes.pending.count == left {
                return
            }
        }
    }

    /// Notes a change made on the phone; String gets it at once when it can.
    private func record(_ kind: Change.Kind) {
        changes.record(kind)
        guard pairing != nil else {
            return
        }
        if running {
            again = true
        } else if changeSync == nil {
            changeSync = Task { [weak self] in
                await self?.sync()
                self?.changeSync = nil
            }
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

    func like(_ song: String) {
        record(.like(song: song))
    }

    func unlike(_ song: String) {
        record(.unlike(song: song))
    }

    /// Makes a playlist named `name` and returns its id: 16 hex digits, as String makes them.
    func newPlaylist(named name: String) -> String {
        let hex = String(UInt64.random(in: .min ... .max), radix: 16)
        let id = String(repeating: "0", count: 16 - hex.count) + hex
        let name = name.trimmingCharacters(in: .whitespacesAndNewlines)
        record(.newPlaylist(id: id, name: name.isEmpty ? "New playlist" : name))
        return id
    }

    func add(_ song: String, to playlist: String) {
        record(.add(playlist: playlist, song: song))
    }

    func remove(_ song: String, from playlist: String) {
        record(.remove(playlist: playlist, song: song))
    }

    /// What Home says about the phone's changes, or nil when there's nothing to say.
    var changesLine: String? {
        func count(_ n: Int) -> String { n == 1 ? "1 change" : "\(n) changes" }
        if let first = skipped.first {
            return "String skipped \(count(skipped.count)): \(first.why)"
        }
        let left = changes.pending.count
        guard left > 0 else {
            return nil
        }
        if case .away = status {
            return "\(count(left)) will reach String when it's open on your PC."
        }
        return waiting ? "String on your PC isn't taking changes from this phone yet." : nil
    }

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
