import CryptoKit
import Foundation

actor LyricsCache {
    struct Entry: Codable, Sendable {
        let answer: SongLyrics
        let at: Date
        let host: String
        let port: Int

        func isFresh(at now: Date) -> Bool {
            switch answer.status {
            case .synced, .plain: true
            case .none, .unsearched: now.timeIntervalSince(at) < 30 * 86_400
            case .looking: false
            }
        }
    }

    private let folder: URL

    init(folder: URL) {
        self.folder = folder
    }

    private func file(_ song: String) -> URL {
        let name = SHA256.hash(data: Data(song.utf8)).map { String(format: "%02x", $0) }.joined()
        return folder.appending(path: name + ".json")
    }

    func read(_ song: String) -> Entry? {
        guard let data = try? Data(contentsOf: file(song)) else { return nil }
        return try? JSONDecoder().decode(Entry.self, from: data)
    }

    func save(_ entry: Entry, for song: String) throws {
        guard entry.answer.status != .looking else { return }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var marked = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try marked.setResourceValues(values)
        try JSONEncoder().encode(entry).write(to: file(song), options: .atomic)
    }
}
