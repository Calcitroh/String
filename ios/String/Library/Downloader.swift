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
        wakeTheFill()
        for flight in transfers.values {
            flight.task.cancel()
            for waiter in flight.waiters.values { waiter.reply.resume(returning: .finished(.cancelled)) }
        }
        transfers.removeAll()
    }

    private enum Outcome: Sendable {
        case finished(NavidromeError?), retry
    }

    private struct Transfer {
        let revision: String?
        let task: Task<Void, Never>
        // A different revision waits for the writer, but doesn't need its bytes. `asked`: a song someone is waiting
        // to hear.
        var waiters: [UUID: (sharesRevision: Bool, asked: Bool, reply: CheckedContinuation<Outcome, Never>)] = [:]
    }
    @ObservationIgnored private var transfers: [String: Transfer] = [:]
    /// Songs someone is waiting to hear: while any is coming, the fill makes way and starts nothing new.
    @ObservationIgnored private var askedFor = 0
    @ObservationIgnored private var heldFill: [CheckedContinuation<Void, Never>] = []

    /// Playback and the bulk fill await the same transfer. A newer revision waits for the older write to finish.
    /// `asked`: someone is waiting to hear this song, so the fill's other songs stop and wait until it has come (they
    /// would share the connection with it four to one).
    func fetch(_ item: DownloadPlan.Fetch, with client: NavidromeClient, asked: Bool = false) async -> NavidromeError? {
        if asked {
            askedFor += 1
            makeWay(for: item.navidrome)
        }
        defer {
            if asked {
                askedFor -= 1
                if askedFor == 0 { wakeTheFill() }
            }
        }
        while !Task.isCancelled && !retired {
            if !asked { await whileSongsAreAskedFor() }
            guard !Task.isCancelled && !retired else { break }
            let waiter = UUID()
            let outcome = await withTaskCancellationHandler {
                await withCheckedContinuation { reply in
                    join(item, client: client, waiter: waiter, asked: asked, reply: reply)
                }
            } onCancel: {
                Task { @MainActor in self.cancel(waiter, for: item.navidrome) }
            }
            if case .finished(let result) = outcome { return Task.isCancelled ? .cancelled : result }
        }
        return .cancelled
    }

    /// Stops the fill's transfers that nobody is waiting to hear; their callers fetch them again afterwards.
    private func makeWay(for id: String) {
        for (other, flight) in transfers where other != id && !flight.waiters.values.contains(where: { $0.asked }) {
            transfers[other] = nil
            flight.task.cancel()
            for waiting in flight.waiters.values { waiting.reply.resume(returning: .retry) }
        }
    }

    private func whileSongsAreAskedFor() async {
        while askedFor > 0 && !retired && !Task.isCancelled {
            await withTaskCancellationHandler {
                await withCheckedContinuation { heldFill.append($0) }
            } onCancel: {
                Task { @MainActor in self.wakeTheFill() }
            }
        }
    }

    private func wakeTheFill() {
        let held = heldFill
        heldFill = []
        for waiting in held { waiting.resume() }
    }

    private func join(_ item: DownloadPlan.Fetch, client: NavidromeClient, waiter: UUID, asked: Bool,
                      reply: CheckedContinuation<Outcome, Never>) {
        guard !retired, !Task.isCancelled else { reply.resume(returning: .finished(.cancelled)); return }
        let id = item.navidrome
        if let flight = transfers[id] {
            transfers[id]?.waiters[waiter] = (flight.revision == item.revision, asked, reply)
            return
        }
        if let file = store.files[id], item.revision == nil || item.revision == file.revision {
            if store.downloadedFile(navidrome: id) != nil { reply.resume(returning: .finished(nil)); return }
            // File protection or a failed index change can leave an inaccessible entry in place.
            if store.files[id] != nil { reply.resume(returning: .finished(.couldNotSave)); return }
        }
        let task = Task {
            let result = await download(item, with: client)
            // A cancelled writer may finish after a new request for this ID has started.
            guard !Task.isCancelled, let flight = transfers.removeValue(forKey: id) else { return }
            for waiter in flight.waiters.values {
                waiter.reply.resume(returning: waiter.sharesRevision ? .finished(result) : .retry)
            }
        }
        transfers[id] = Transfer(revision: item.revision, task: task, waiters: [waiter: (true, asked, reply)])
    }

    private func cancel(_ waiter: UUID, for id: String) {
        guard let departed = transfers[id]?.waiters.removeValue(forKey: waiter) else { return }
        departed.reply.resume(returning: .finished(.cancelled))
        guard let flight = transfers[id], !flight.waiters.values.contains(where: { $0.sharesRevision }) else { return }
        transfers[id] = nil
        flight.task.cancel()
        for waiting in flight.waiters.values { waiting.reply.resume(returning: .retry) }
    }

    private func download(_ item: DownloadPlan.Fetch, with client: NavidromeClient) async -> NavidromeError? {
        guard !Task.isCancelled else { return .cancelled }
        let target = store.folder.appending(path: "incoming/\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: target) }
        do throws(NavidromeError) { try await client.download(id: item.navidrome, to: target) }
        catch { return error }
        guard !Task.isCancelled, !retired else { return .cancelled }
        do { try store.keep(navidrome: item.navidrome, from: target, revision: item.revision, song: item.song) }
        catch { return .couldNotSave }
        return nil
    }
}
