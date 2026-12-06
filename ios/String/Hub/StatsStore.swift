import Foundation
import Observation

extension HubClient {
    /// The listening String on the PC counts (`/v1/stats`), as its Stats page shows it.
    func stats(token: String) async throws(HubError) -> ListeningStats {
        let host = host.contains(":") ? "[\(host)]" : host
        var request = URLRequest(url: URL(string: "http://\(host):\(port)/v1/stats")!, timeoutInterval: 15)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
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
        guard http.statusCode == 200 else { throw Self.error(http.statusCode, data) }
        guard let stats = try? JSONDecoder().decode(ListeningStats.self, from: data) else {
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
    @ObservationIgnored private var host: String?
    @ObservationIgnored private var asking: Task<Void, Never>?
    @ObservationIgnored private let session = HubClient.session()

    private struct Saved: Codable {
        var at: Date
        var host: String
        var stats: ListeningStats
    }

    /// A copy kept in `file`.
    init(file: URL?) {
        self.file = file
        guard let file, let data = try? Data(contentsOf: file),
            let saved = try? JSONDecoder().decode(Saved.self, from: data)
        else { return }
        stats = saved.stats
        at = saved.at
        host = saved.host
    }

    /// The mockups' made-up listening, never saved or asked for.
    init(sample: ListeningStats) {
        file = nil
        stats = sample
        at = Date()
        host = nil
    }

    static func standard() -> StatsStore {
        StatsStore(file: URL.applicationSupportDirectory.appending(path: "String/stats.json"))
    }

    /// Asks String on the PC for a new copy, unless the one kept is younger than `fresh` seconds or an ask is already
    /// on its way.
    func refresh(pairing: Pairing?, fresh: TimeInterval = 30) {
        guard file != nil, asking == nil else { return }
        guard let pairing else {
            if stats == nil {
                state = .away("Pair with String on your PC to see your listening here.")
            }
            return
        }
        if host != pairing.host {
            // Another PC: its listening isn't this one's.
            stats = nil
            at = nil
        }
        if let at, Date().timeIntervalSince(at) < fresh, host == pairing.host {
            return
        }
        state = .loading
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        asking = Task {
            defer { asking = nil }
            do {
                let got = try await client.stats(token: pairing.token)
                stats = got
                at = Date()
                host = pairing.host
                state = .idle
                save()
            } catch {
                state = Self.words(error).map(State.away) ?? .idle
            }
        }
    }

    private func save() {
        guard let file, let stats, let at, let host else { return }
        let saved = Saved(at: at, host: host, stats: stats)
        Task.detached(priority: .utility) {
            guard let data = try? JSONEncoder().encode(saved) else { return }
            try? FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? data.write(to: file, options: .atomic)
        }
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
