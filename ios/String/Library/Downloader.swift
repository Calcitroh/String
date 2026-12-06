import Foundation
import Observation

/// How the songs are coming onto the phone.
enum FillState: Equatable, Sendable {
    /// Nothing asked yet.
    case idle
    case fetching(done: Int, of: Int)
    /// Stopped for a reason the person can see; what arrived stays.
    case paused(NavidromeError, done: Int, of: Int)
    /// Every song asked for was fetched, but for those Navidrome couldn't send.
    case finished(skipped: Int)

    /// What Home and Settings say, or nil when there's nothing to say.
    var line: String? {
        switch self {
        case .idle:
            return nil
        case .fetching(let done, let of):
            return "Getting your songs onto this phone: \(done) of \(of)."
        case .paused(let why, let done, let of):
            guard let words = why.words else {
                return nil
            }
            return "\(words) \(done) of \(songCount(of)) on this phone."
        case .finished(let skipped):
            return skipped == 0 ? nil : "Navidrome couldn't send \(songCount(skipped))."
        }
    }
}

/// Brings songs down from Navidrome a few at a time, keeping each one as it lands. A refusal, a silent PC, mobile data
/// during the first fill or a full phone stop the rest and say why; a song Navidrome can't send is skipped.
@MainActor
@Observable
final class Downloader {
    private(set) var state: FillState = .idle

    private let store: SongStore
    private let window: Int
    @ObservationIgnored private var running = false

    init(store: SongStore, window: Int = 4) {
        self.store = store
        self.window = max(1, window)
    }

    func run(_ plan: DownloadPlan, client: NavidromeClient) async {
        guard !running else {
            return
        }
        let todo = plan.fetch
        running = true
        defer { running = false }
        var done = 0
        var skipped = 0
        var stop: NavidromeError?
        var next = todo.makeIterator()
        state = .fetching(done: 0, of: todo.count)
        await withTaskGroup(of: NavidromeError?.self) { group in
            for _ in 0..<min(window, todo.count) {
                if let item = next.next() {
                    group.addTask { await self.fetch(item, with: client) }
                }
            }
            for await failure in group {
                switch failure {
                case nil: done += 1
                case .failed?, .unexpected?: skipped += 1
                case let why?: stop = stop ?? why
                }
                if stop == nil && !Task.isCancelled {
                    state = .fetching(done: done, of: todo.count)
                    if let item = next.next() { group.addTask { await self.fetch(item, with: client) } }
                }
            }
        }
        switch stop {
        case nil: state = .finished(skipped: skipped)
        case .cancelled?: state = .idle
        case let why?: state = .paused(why, done: done, of: todo.count)
        }
    }

    /// A profile switch retires this writer before another store can open the same folder.
    @ObservationIgnored private var retired = false
    func retire() {
        retired = true
        for flight in transfers.values { flight.task.cancel() }
    }

    @ObservationIgnored private var transfers: [String: (revision: String?, task: Task<NavidromeError?, Never>)] = [:]

    /// Playback and the bulk fill await the same transfer. A newer revision waits for the older write to finish.
    func fetch(_ item: DownloadPlan.Fetch, with client: NavidromeClient) async -> NavidromeError? {
        guard !retired else { return .cancelled }
        let id = item.navidrome
        if let flight = transfers[id] {
            let result = await flight.task.value
            if flight.revision == item.revision { return result }
            return await fetch(item, with: client)
        }
        if let file = store.files[id], item.revision == nil || item.revision == file.revision {
            if store.file(navidrome: id) != nil { return nil }
            // File protection or a failed index change can leave an inaccessible entry in place.
            if store.files[id] != nil { return .couldNotSave }
        }
        let task = Task<NavidromeError?, Never> {
            defer { self.transfers[id] = nil }
            let target = store.folder.appending(path: "incoming/\(UUID().uuidString)")
            defer { try? FileManager.default.removeItem(at: target) }
            do throws(NavidromeError) { try await client.download(id: id, to: target) }
            catch { return error }
            guard !retired else { return .cancelled }
            do { try store.keep(navidrome: id, from: target, revision: item.revision, song: item.song) }
            catch { return .couldNotSave }
            return nil
        }
        transfers[id] = (item.revision, task)
        return await task.value
    }
}
