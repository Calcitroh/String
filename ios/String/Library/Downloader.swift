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

    var isRunning: Bool { running }

    func run(_ plan: DownloadPlan, client: NavidromeClient) async {
        guard !running else {
            return
        }
        let todo = plan.fetch.filter { store.file(navidrome: $0.navidrome) == nil }
        guard !todo.isEmpty else {
            state = .finished(skipped: 0)
            return
        }
        running = true
        defer { running = false }
        var done = 0
        var skipped = 0
        var stop: NavidromeError?
        var next = 0
        state = .fetching(done: 0, of: todo.count)
        await withTaskGroup(of: (String, URL, NavidromeError?).self) { group in
            while next < min(window, todo.count) {
                let id = todo[next].navidrome
                let target = store.incoming(navidrome: id)
                group.addTask { await Self.fetch(id, to: target, with: client) }
                next += 1
            }
            for await (id, file, failure) in group {
                if let failure {
                    switch failure {
                    case .failed, .unexpected: skipped += 1
                    default: stop = stop ?? failure
                    }
                } else {
                    do {
                        try store.keep(navidrome: id, from: file)
                        done += 1
                    } catch {
                        stop = stop ?? .couldNotSave
                    }
                }
                if stop != nil {
                    group.cancelAll()
                    continue
                }
                state = .fetching(done: done, of: todo.count)
                if next < todo.count {
                    let id = todo[next].navidrome
                    let target = store.incoming(navidrome: id)
                    group.addTask { await Self.fetch(id, to: target, with: client) }
                    next += 1
                }
            }
        }
        switch stop {
        case nil: state = .finished(skipped: skipped)
        case .cancelled?: state = .idle
        case let why?: state = .paused(why, done: done, of: todo.count)
        }
    }

    nonisolated private static func fetch(_ id: String, to target: URL, with client: NavidromeClient) async -> (
        String, URL, NavidromeError?
    ) {
        do {
            try await client.download(id: id, to: target)
            return (id, target, nil)
        } catch {
            return (id, target, error)
        }
    }
}
