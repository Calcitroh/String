import CryptoKit
import Foundation
import Observation

/// One song file on the phone: its name in the songs folder and its size.
struct SongFile: Codable, Equatable, Sendable {
    let file: String
    let bytes: Int64
    var revision: String? = nil
    var song: String? = nil
}

/// The phone's own copy of the songs: Navidrome's original files, unchanged, in Application Support (iOS never clears
/// it for space), out of the iCloud backup. `songs.json` lists them by Navidrome id; a file that has gone from the
/// folder drops off the list when the store opens, so it is fetched again.
@MainActor
@Observable
final class SongStore {
    let folder: URL
    private(set) var files: [String: SongFile]
    private(set) var indexProblem = false
    @ObservationIgnored private var verified: Set<String> = []

    init(folder: URL) {
        self.folder = folder
        let fm = FileManager.default
        let index = folder.appending(path: "songs.json")
        var listed: [String: SongFile] = [:]
        do {
            listed = try JSONDecoder().decode([String: SongFile].self, from: Data(contentsOf: index))
        } catch let error as CocoaError where error.code == .fileReadNoSuchFile {
            // A first download may have been interrupted before the first index commit.
        } catch {
            files = [:]
            indexProblem = true
            return
        }
        files = listed.filter { _, song in
            guard song.file == URL(fileURLWithPath: song.file).lastPathComponent else { return false }
            let size = (try? fm.attributesOfItem(atPath: folder.appending(path: song.file).path))?[.size] as? NSNumber
            return song.bytes > 0 && size?.int64Value == song.bytes
        }
        let live = Set(files.values.map(\.file))
        for (directory, staging) in [(folder, false), (folder.appending(path: "incoming"), true)] {
            let urls = (try? fm.contentsOfDirectory(at: directory, includingPropertiesForKeys: [.isRegularFileKey])) ?? []
            for url in urls where !live.contains(url.lastPathComponent) {
                let stem = url.deletingPathExtension().lastPathComponent
                let legacy = stem.utf8.count == 32 && stem.allSatisfy { $0.isASCII && $0.isHexDigit }
                guard UUID(uuidString: stem) != nil || (staging && legacy),
                      (try? url.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile) == true else { continue }
                try? fm.removeItem(at: url)
            }
        }
    }

    /// Where the app keeps them.
    static func standard() -> SongStore {
        SongStore(folder: URL.applicationSupportDirectory.appending(path: "String/songs"))
    }

    /// Navidrome ids of the files on the phone.
    var kept: Set<String> { Set(files.keys) }

    /// All the songs' files together.
    var bytes: Int64 { files.values.reduce(0) { $0 + $1.bytes } }

    /// The song's file on the phone, or nil when it isn't here yet.
    func file(navidrome: String) -> URL? {
        guard let song = files[navidrome] else { return nil }
        let url = folder.appending(path: song.file)
        // Verify a reopened file once, when wanted. Old indexes can contain a proxy page or damaged audio.
        if !verified.contains(song.file) {
            // File protection can temporarily prevent reads. Only discard a file the decoder could examine.
            guard let handle = try? FileHandle(forReadingFrom: url) else { return nil }
            try? handle.close()
            guard NavidromeClient.containsAudio(url) else {
                remove([navidrome])
                return nil
            }
            verified.insert(song.file)
        }
        return url
    }

    /// Where a download lands before it is kept.
    nonisolated func incoming(navidrome: String) -> URL {
        folder.appending(path: "incoming/\(Self.name(navidrome))")
    }

    /// Takes a whole downloaded file into the copy, named by what it holds.
    func keep(navidrome: String, from file: URL, revision: String? = nil, song: String? = nil) throws {
        guard !indexProblem else { throw CocoaError(.fileReadCorruptFile) }
        try prepare()
        let reader = try FileHandle(forReadingFrom: file)
        defer { try? reader.close() }
        let head = try reader.read(upToCount: 64) ?? Data()
        guard !head.isEmpty else { throw CocoaError(.fileReadCorruptFile) }
        let name = "\(UUID().uuidString).\(Self.kind(of: head))"
        let target = folder.appending(path: name)
        let fm = FileManager.default
        let bytes = try file.resourceValues(forKeys: [.fileSizeKey]).fileSize ?? 0
        let old = files[navidrome]
        var updated = files
        updated[navidrome] = SongFile(file: name, bytes: Int64(bytes), revision: revision, song: song)
        try fm.moveItem(at: file, to: target)
        do {
            try commit(updated)
        } catch {
            try? fm.removeItem(at: target)
            throw error
        }
        // The download client decoded the incoming audio before handing it to the store.
        verified.insert(name)
        if let old {
            verified.remove(old.file)
            try? fm.removeItem(at: folder.appending(path: old.file))
        }
    }

    /// Commit the new index first. A failed commit leaves every old song playable.
    @discardableResult
    func remove(_ navidrome: [String]) -> Bool {
        guard !navidrome.isEmpty else { return true }
        guard !indexProblem else { return false }
        var updated = files
        let gone = navidrome.compactMap { updated.removeValue(forKey: $0) }
        do {
            try commit(updated)
        } catch { return false }
        for song in gone {
            verified.remove(song.file)
            try? FileManager.default.removeItem(at: folder.appending(path: song.file))
        }
        return true
    }

    private func commit(_ updated: [String: SongFile]) throws {
        try JSONEncoder().encode(updated).write(to: folder.appending(path: "songs.json"), options: .atomic)
        files = updated
    }

    /// The kind of sound a file holds, from its first bytes: the decoder takes it as a hint.
    nonisolated static func kind(of header: Data) -> String {
        let b = [UInt8](header.prefix(64))
        func text(_ at: Int, _ s: String) -> Bool {
            let want = Array(s.utf8)
            return b.count >= at + want.count && Array(b[at..<at + want.count]) == want
        }
        if text(0, "OggS") {
            return text(28, "OpusHead") ? "opus" : "ogg"
        }
        if text(0, "fLaC") { return "flac" }
        if text(4, "ftyp") { return "m4a" }
        if text(0, "RIFF"), text(8, "WAVE") { return "wav" }
        if text(0, "ID3") || (b.count >= 2 && b[0] == 0xFF && b[1] & 0xE0 == 0xE0) { return "mp3" }
        return "audio"
    }

    /// A file name for a Navidrome id that is always safe on disk.
    nonisolated private static func name(_ navidrome: String) -> String {
        SHA256.hash(data: Data(navidrome.utf8)).prefix(16).map { String(format: "%02x", $0) }.joined()
    }

    private func prepare() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var marked = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try marked.setResourceValues(values)
    }
}
