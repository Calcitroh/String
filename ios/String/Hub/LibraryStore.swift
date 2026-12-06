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
    private(set) var library: Library?
    private(set) var pcName: String?
    private(set) var scope: String?
    @ObservationIgnored weak var songSync: SongSync?
    @ObservationIgnored private var generation = UUID()
    @ObservationIgnored private var pairAttempt = UUID()
    @ObservationIgnored private var mappings: [String: String] = [:]
    private(set) var status: SyncStatus
    private(set) var pairing: Pairing?
    /// When the phone's copy was last known to match String's.
    private(set) var syncedAt: Date?
    /// String had read its whole library when it sent this copy: only then may songs leave the phone.
    private(set) var complete = false

    /// The changes made on this phone that String hasn't had yet.
    private(set) var changes: ChangeLog
    private let legacyChanges: ChangeLog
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
    private let root: SnapshotCache
    private var cache: SnapshotCache
    private let session: URLSession
    private var lyrics: LyricsStore
    private var lyricsShifts: [String: Double] = [:]
    private let now: () -> Date
    @ObservationIgnored private var etag: String?
    @ObservationIgnored private var running = false
    @ObservationIgnored private var waiters: [CheckedContinuation<Void, Never>] = []
    /// A change came in while a sync ran: it goes round once more.
    @ObservationIgnored private var again = false

    init(
        pairings: PairingStore, cache: SnapshotCache, session: URLSession, changes: ChangeLog,
        now: @escaping () -> Date = Date.init
    ) {
        self.pairings = pairings
        self.legacyChanges = changes
        self.root = cache
        self.session = session
        self.now = now
        let pairing = pairings.load()
        let scope = pairing == nil ? cache.lastScope : pairing?.scope
        let active = cache.scoped(scope)
        self.scope = scope
        self.cache = active
        self.changes = scope == nil ? changes : ChangeLog(file: active.folder.appending(path: "changes.json"), now: now)
        lyrics = LyricsStore(folder: active.folder.appending(path: "lyrics"), now: now)
        self.pairing = pairing
        status = .notPaired
        restore()
        status = pairing == nil ? .notPaired : syncedAt.map { .synced($0) } ?? .syncing
    }

    private func restore() {
        if let kept = cache.load(), let snapshot = try? Snapshot.decode(kept.body) {
            mappings = kept.mappings
            install(snapshot, mappings: associations(for: snapshot), confirmed: false)
            etag = kept.etag
            syncedAt = kept.at
        }
    }

    private func associations(for snapshot: Snapshot) -> [String: String] {
        var next = snapshot.complete ? [:] : mappings
        for song in snapshot.songs {
            next[song.id] = song.navidrome.flatMap { $0.isEmpty ? nil : $0 } ?? mappings[song.id]
        }
        return next
    }

    private func install(_ snapshot: Snapshot, mappings: [String: String], confirmed: Bool) {
        self.mappings = mappings
        var incoming = Library(snapshot: snapshot, previousMappings: mappings)
        incoming.confirmedComplete = confirmed && snapshot.complete
        if confirmed, let profile = snapshot.profile { root.bind(profile: profile, to: scope) }
        base = incoming
        complete = snapshot.complete
        lyricsShifts = snapshot.lyricsShift
        pcName = snapshot.pcName.flatMap { $0.isEmpty ? nil : $0 }
        refreshLibrary()
    }

    private func refreshLibrary() {
        library = base?.applying(taken + changes.pending)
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
            await withCheckedContinuation { waiters.append($0) }
            return
        }
        running = true
        defer {
            running = false
            for waiter in waiters { waiter.resume() }
            waiters.removeAll()
        }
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
        let epoch = generation
        changes.retrySave()
        let before = status
        if base == nil {
            status = .syncing
        }
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        let fetched: SnapshotFetch
        do {
            try await send(client, token: pairing.token, epoch: epoch)
            guard generation == epoch else { return }
            fetched = try await client.snapshot(token: pairing.token, etag: base == nil ? nil : etag)
        } catch {
            guard generation == epoch else { return }
            switch error {
            case .unpaired: forget()
            case .cancelled: status = before
            default: status = .away(syncedAt, error)
            }
            return
        }
        guard generation == epoch else { return }
        switch fetched {
        case .unchanged:
            let at = now()
            if complete, base?.confirmedComplete == false {
                base?.confirmedComplete = true
                library?.confirmedComplete = true
            }
            if !taken.isEmpty {
                taken = []
                refreshLibrary()
            }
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
            let next = associations(for: snapshot)
            do {
                try cache.save(body: body, etag: tag, at: at, mappings: next)
            } catch {
                status = .away(syncedAt, .refused("This phone couldn't save the updated library. Check its free space."))
                return
            }
            taken = []
            install(snapshot, mappings: next, confirmed: true)
            etag = tag
            syncedAt = at
            status = .synced(at)
        }
        songSync?.submit(self)
    }

    func lyricsShift(_ song: String) -> Double {
        (min(30, max(-30, lyricsShifts[song] ?? 0)) * 10).rounded() / 10
    }

    func songLyrics(_ song: String, localOnly: Bool, recheckAfter: TimeInterval? = nil) async throws -> SongLyrics {
        return try await lyrics.load(song: song, pairing: pairing, session: session, localOnly: localOnly,
                                     snapshotShift: lyricsShift(song), snapshotDate: syncedAt,
                                     recheckAfter: recheckAfter)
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
    private func send(_ client: HubClient, token: String, epoch: UUID) async throws(HubError) {
        while !changes.pending.isEmpty {
            let part = Array(changes.pending.prefix(Self.part))
            let reply: ChangesReply
            do {
                reply = try await client.send(token: token, device: changes.device, changes: part)
            } catch {
                guard generation == epoch else { throw .cancelled }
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
            guard generation == epoch else { throw .cancelled }
            waiting = reply.waiting
            skipped += reply.skipped
            let applied = min(reply.applied, part.last?.seq ?? 0)
            let passed = Set(reply.skipped.map(\.seq))
            taken += part.filter { $0.seq <= applied && !passed.contains($0.seq) }
            let left = changes.pending.count
            changes.drop(through: applied)
            if !passed.isEmpty { refreshLibrary() }
            if reply.waiting || changes.pending.count == left {
                return
            }
        }
    }

    /// Notes a change made on the phone; String gets it at once when it can.
    private func record(_ kind: Change.Kind) {
        let edit = changes.record(kind)
        library = library?.applying([edit])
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
        changes.retrySave()
        guard !changes.unsaved else { return .refused("Free some space so this phone can save its waiting changes first.") }
        let attempt = UUID()
        pairAttempt = attempt
        let client = HubClient(host: link.host, port: link.port, session: session)
        let paired: Paired
        do {
            paired = try await client.pair(code: link.code, name: name)
        } catch {
            return error
        }
        guard pairAttempt == attempt else { return .cancelled }
        // An older PC gives each new pairing its own scope. Its address cannot identify a profile.
        let identity = paired.profile ?? "pair-\(SnapshotCache.folderName(for: paired.token))"
        let legacyProfile = root.load().flatMap { try? Snapshot.decode($0.body).profile }
        let destination: String?
        if let profile = paired.profile, let binding = root.binding(for: profile) {
            destination = binding.scope
        } else {
            destination = paired.profile != nil && paired.profile == legacyProfile ? nil : identity
        }
        let made = Pairing(host: link.host, port: link.port, token: paired.token, phone: paired.phone, scope: destination)
        changes.retrySave()
        guard !changes.unsaved else { return .refused("Free some space so this phone can save its waiting changes first.") }
        do {
            try pairings.save(made)
        } catch {
            return .refused("This phone couldn't save the pairing in Keychain. Make a new code on the PC and try again.")
        }
        generation = UUID()
        if destination != scope {
            scope = destination
            cache = root.scoped(destination)
            changes = destination == nil ? legacyChanges : ChangeLog(file: cache.folder.appending(path: "changes.json"), now: now)
            changes.acceptingPlaysSince = now()
            lyrics = LyricsStore(folder: cache.folder.appending(path: "lyrics"), now: now)
            base = nil
            library = nil
            pcName = nil
            complete = false
            syncedAt = nil
            lyricsShifts = [:]
            mappings = [:]
            taken = []
            skipped = []
            waiting = false
            restore()
        }
        pairing = made
        songSync?.select(destination)
        etag = nil
        status = .syncing
        await sync()
        return nil
    }

    /// Forgets the pairing on this phone. The copy of the library stays.
    func unpair() {
        try? root.remember(scope: scope)
        generation = UUID()
        pairAttempt = UUID()
        pairings.clear()
        pairing = nil
        status = .notPaired
    }

    private func forget() {
        try? root.remember(scope: scope)
        generation = UUID()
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
        if changes.unsaved { return "This phone couldn't save your changes. Keep String open while it tries again." }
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
