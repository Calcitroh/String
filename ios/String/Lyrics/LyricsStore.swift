import Foundation
import Network

/// All lyrics requests share this lane. A visible song takes priority over the Wi-Fi fill.
@MainActor
final class LyricsStore {
    private let cache: LyricsCache
    private let now: () -> Date
    private let onWifi: @Sendable () async -> Bool
    private var active: Task<SongLyrics, Error>?
    private var generation = 0
    private var fillIndex = 0

    init(folder: URL, now: @escaping () -> Date, onWifi: @escaping @Sendable () async -> Bool = LyricsStore.onWifiNow) {
        cache = LyricsCache(folder: folder)
        self.now = now
        self.onWifi = onWifi
    }

    func load(
        song: String, pairing: Pairing?, session: URLSession, localOnly: Bool, filling: Bool = false,
        snapshotShift: Double? = nil, snapshotDate: Date? = nil, recheckAfter: TimeInterval? = nil
    ) async throws -> SongLyrics {
        var entry = await cache.read(song)
        if let pairing, let saved = entry, pairing.host != saved.host || pairing.port != saved.port {
            entry = nil
        }
        try Task.checkCancellation()
        var kept = entry?.answer
        if let entry, let snapshotDate, snapshotDate >= entry.at, let snapshotShift {
            kept?.shift = snapshotShift
        }
        // `recheckAfter`: words kept longer than that are asked for again while String is reachable (the PC may have
        // translated them since); they still show if it can't answer.
        let recheck = pairing != nil && recheckAfter.map { now().timeIntervalSince(entry?.at ?? now()) >= $0 } == true
        if let entry, entry.isFresh(at: now()), let kept, localOnly || kept.status != .unsearched, !recheck {
            return kept
        }
        guard let pairing else {
            if let kept { return kept }
            throw HubError.unreachable
        }
        if filling, active != nil { throw CancellationError() }
        let previous = active
        previous?.cancel()
        generation += 1
        let attempt = generation
        // Words kept here, when this is only a recheck: an answer without words (the PC lost its copy) never
        // replaces them.
        let keptWords = recheck ? kept.flatMap { $0.lines.isEmpty ? nil : $0 } : nil
        let task = Task {
            // URLSession cancellation is asynchronous. Let the previous call unwind before starting the next.
            _ = await previous?.result
            try Task.checkCancellation()
            let client = HubClient(host: pairing.host, port: pairing.port, session: session)
            let answer = try await client.lyrics(song: song, token: pairing.token, localOnly: localOnly, wifiOnly: filling)
            try Task.checkCancellation()
            if let keptWords, answer.lines.isEmpty, answer.status != .looking {
                return keptWords
            }
            if answer.status != .looking {
                try? await cache.save(.init(answer: answer, at: now(), host: pairing.host, port: pairing.port), for: song)
            }
            return answer
        }
        active = task
        defer { if generation == attempt { active = nil } }
        do {
            return try await withTaskCancellationHandler {
                try await task.value
            } onCancel: {
                task.cancel()
            }
        } catch {
            if let kept, !Task.isCancelled, !task.isCancelled, !filling,
                kept.status == .none || !kept.lines.isEmpty {
                return kept
            }
            throw error
        }
    }

    nonisolated static func onWifiNow() async -> Bool {
        let monitor = NWPathMonitor()
        defer { monitor.cancel() }
        for await path in monitor {
            return path.status == .satisfied && path.usesInterfaceType(.wifi)
        }
        return false
    }

    /// Round-robin, bounded even when every song is already cached. The request itself also forbids cellular.
    func fill(songs: [String], pairing: Pairing, session: URLSession) async {
        guard !songs.isEmpty, !Task.isCancelled, active == nil, await onWifi() else { return }
        for _ in 0..<min(4, songs.count) {
            guard !Task.isCancelled, active == nil else { return }
            fillIndex %= songs.count
            let song = songs[fillIndex]
            fillIndex += 1
            do {
                let answer = try await load(song: song, pairing: pairing, session: session, localOnly: true, filling: true)
                if answer.status == .looking { return }
            } catch {
                return
            }
        }
    }
}
