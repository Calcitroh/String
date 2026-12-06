import Foundation
import Observation

extension HubClient {
    /// A GET of one of String's read-only documents (`/v1/stats`, `/v1/genres`) with the phone's token: nil when the
    /// phone's copy (`etag`) is still current.
    func document(_ path: String, token: String, etag: String? = nil) async throws(HubError) -> (Data, etag: String?)? {
        let shown = host.contains(":") ? "[\(host)]" : host
        guard PairLink.validHost(host), (1...65535).contains(port),
            let url = URL(string: "http://\(shown):\(port)\(path)")
        else { throw .refused("Check the PC address and port.") }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 15)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let etag {
            request.setValue(etag, forHTTPHeaderField: "If-None-Match")
        }
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch let error as URLError {
            switch error.code {
            case .cannotConnectToHost: throw .stringClosed
            case .cancelled: throw .cancelled
            default: throw .unreachable
            }
        } catch is CancellationError {
            throw .cancelled
        } catch {
            throw .unreachable
        }
        guard let http = response as? HTTPURLResponse else { throw .unexpected(0) }
        if http.statusCode == 304, etag != nil { return nil }
        guard http.statusCode == 200 else { throw Self.error(http.statusCode, data) }
        return (data, http.value(forHTTPHeaderField: "ETag"))
    }

    /// The listening String on the PC counts (`/v1/stats`), as its Stats page shows it.
    func stats(token: String) async throws(HubError) -> ListeningStats {
        guard let got = try await document("/v1/stats", token: token) else { throw .unexpected(304) }
        guard let stats = try? JSONDecoder().decode(ListeningStats.self, from: got.0) else {
            throw .unexpected(200)
        }
        guard stats.v == 1 else { throw .newerString }
        return stats
    }
}

/// The PC's listening Stats on the phone: the last copy fetched, kept on the phone so the page opens at once, and asked
/// for again when the page or Home's card shows. Read only: nothing here writes to the person's listening.
@MainActor
@Observable
final class StatsStore {
    enum State: Equatable {
        /// Nothing asked yet, or the copy is new enough.
        case idle
        case loading
        /// The last ask didn't work: why, in plain words.
        case away(String)
    }

    private(set) var stats: ListeningStats?
    /// When `stats` came from the PC.
    private(set) var at: Date?
    private(set) var state = State.idle
    @ObservationIgnored private let file: URL?
    /// Whose listening `stats` is: the PC's address and the profile (`Pairing.place`).
    @ObservationIgnored private var place: String?
    @ObservationIgnored private var asking: Task<Void, Never>?
    /// Counts asks, so an answer for one replaced or stopped since is dropped.
    @ObservationIgnored private var round = 0
    /// The last ask that didn't work: the next one waits (an hour for a String too old to answer).
    @ObservationIgnored private var failed: (at: Date, place: String, wait: TimeInterval)?
    @ObservationIgnored private let session: URLSession

    private struct Saved: Codable {
        var at: Date
        var place: String
        var stats: ListeningStats
    }

    /// A copy kept in `file`.
    init(file: URL?, session: URLSession = HubClient.session()) {
        self.file = file
        self.session = session
        guard let file else { return }
        // Marked before it's read: a copy this version can't read stays out of the backup too.
        Self.keepOutOfBackups(file)
        guard let data = try? Data(contentsOf: file) else { return }
        guard let saved = try? JSONDecoder().decode(Saved.self, from: data) else {
            // An older copy, kept by the PC's address alone, can't say whose listening it is: it goes, and a new
            // one comes from the PC.
            try? FileManager.default.removeItem(at: file)
            return
        }
        stats = saved.stats
        at = saved.at
        place = saved.place
    }

    /// The mockups' made-up listening, never saved or asked for.
    init(sample: ListeningStats) {
        file = nil
        session = HubClient.session()
        stats = sample
        at = Date()
        place = nil
    }

    static func standard() -> StatsStore {
        StatsStore(file: URL.applicationSupportDirectory.appending(path: "String/stats.json"))
    }

    /// Asks String on the PC for a new copy, unless the one kept is younger than `fresh` seconds, an ask for the same
    /// pairing is already on its way, or the last one failed a moment ago. `fresh` 0 (Try again) asks regardless.
    func refresh(pairing: Pairing?, fresh: TimeInterval = 30) {
        guard file != nil else { return }
        guard let pairing else {
            if stats == nil {
                state = .away("Pair with String on your PC to see your listening here.")
            }
            return
        }
        let here = pairing.place
        if place != here {
            // Another PC or profile: its listening isn't this one's.
            stats = nil
            at = nil
            place = here
            failed = nil
            cancel()
        }
        if asking != nil { return }
        if let at, Date().timeIntervalSince(at) < fresh {
            return
        }
        if fresh > 0, let failed, failed.place == here, Date().timeIntervalSince(failed.at) < failed.wait {
            return
        }
        state = .loading
        round += 1
        let mine = round
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        asking = Task {
            defer { if round == mine { asking = nil } }
            do throws(HubError) {
                let got = try await client.stats(token: pairing.token)
                guard round == mine else { return }
                stats = got
                at = Date()
                failed = nil
                state = .idle
                save()
            } catch {
                guard round == mine else { return }
                if case .cancelled = error {
                    state = .idle
                    return
                }
                let old = error == .newerString || error == .unexpected(404)
                failed = (Date(), here, old ? 3600 : 120)
                state = Self.words(error).map(State.away) ?? .idle
            }
        }
    }

    /// The mockups' made-up listening.
    var isSample: Bool { file == nil }

    /// Whether the copy was counted today (the mockups' always is): an older one is named by its dates, not "Today".
    var upToDate: Bool {
        file == nil || stats?.isCurrent(on: Date()) == true
    }

    /// Stops an ask on its way (the page went out of sight); the copy kept stays.
    func cancel() {
        guard let asking else { return }
        round += 1
        asking.cancel()
        self.asking = nil
        if state == .loading { state = .idle }
    }

    private func save() {
        guard let file, let stats, let at, let place else { return }
        let saved = Saved(at: at, place: place, stats: stats)
        Task.detached(priority: .utility) {
            guard let data = try? JSONEncoder().encode(saved) else { return }
            try? FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? data.write(to: file, options: .atomic)
            Self.keepOutOfBackups(file)
        }
    }

    /// The copy holds the PC's address and the person's listening: it can always be fetched again, so it stays out of
    /// the phone's iCloud backup.
    nonisolated static func keepOutOfBackups(_ file: URL) {
        var marked = file
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try? marked.setResourceValues(values)
    }

    /// Why Stats couldn't be fetched, in plain words; nil when there's nothing to say.
    nonisolated static func words(_ error: HubError) -> String? {
        switch error {
        case .unexpected(404):
            "String on your PC is older than this app: update it there to see your listening here."
        case .stringClosed:
            "String on your PC isn't answering. Is it open, with Let my phone connect on?"
        case .unreachable:
            "Can't reach your PC. Is Tailscale on here and on the PC?"
        case .notReady:
            "String on your PC is still starting. Try again in a moment."
        case .unpaired:
            "String on your PC no longer knows this phone. Pair again in Settings."
        case .refused(let words):
            words
        case .newerString:
            "String on your PC is newer than this app. Update String for iPhone first."
        case .unexpected:
            "String on your PC didn't send your listening. Try again in a moment."
        case .cancelled:
            nil
        }
    }
}
