import CryptoKit
import Foundation
import Observation

/// One song file on the phone: its name in the songs folder and its size.
struct SongFile: Codable, Equatable, Sendable {
    let file: String
    let bytes: Int64
}

/// The phone's own copy of the songs: Navidrome's original files, unchanged, in Application Support (iOS never clears
/// it for space), out of the iCloud backup. `songs.json` lists them by Navidrome id; a file that has gone from the
/// folder drops off the list when the store opens, so it is fetched again.
@MainActor
@Observable
final class SongStore {
    let folder: URL
    private(set) var files: [String: SongFile]

    init(folder: URL) {
        self.folder = folder
        let listed = (try? Data(contentsOf: folder.appending(path: "songs.json")))
            .flatMap { try? JSONDecoder().decode([String: SongFile].self, from: $0) } ?? [:]
        files = listed.filter { _, song in
            let size = (try? FileManager.default.attributesOfItem(atPath: folder.appending(path: song.file).path))?[
                .size] as? NSNumber
            return size?.int64Value == song.bytes
        }
        if files.count != listed.count {
            save()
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
        files[navidrome].map { folder.appending(path: $0.file) }
    }

    /// Where a download lands before it is kept.
    nonisolated func incoming(navidrome: String) -> URL {
        folder.appending(path: "incoming/\(Self.name(navidrome))")
    }

    /// Takes a whole downloaded file into the copy, named by what it holds.
    func keep(navidrome: String, from file: URL) throws {
        let files = FileManager.default
        try prepare()
        let reader = try FileHandle(forReadingFrom: file)
        let head = try reader.read(upToCount: 64) ?? Data()
        try? reader.close()
        let name = "\(Self.name(navidrome)).\(Self.kind(of: head))"
        let target = folder.appending(path: name)
        if let old = self.files[navidrome], old.file != name {
            try? files.removeItem(at: folder.appending(path: old.file))
        }
        if files.fileExists(atPath: target.path) {
            _ = try files.replaceItemAt(target, withItemAt: file)
        } else {
            try files.moveItem(at: file, to: target)
        }
        let bytes = (try files.attributesOfItem(atPath: target.path)[.size] as? NSNumber)?.int64Value ?? 0
        self.files[navidrome] = SongFile(file: name, bytes: bytes)
        save()
    }

    /// Removes these files from the phone.
    func remove(_ navidrome: [String]) {
        for id in navidrome {
            if let song = files.removeValue(forKey: id) {
                try? FileManager.default.removeItem(at: folder.appending(path: song.file))
            }
        }
        save()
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

    private func save() {
        try? prepare()
        try? JSONEncoder().encode(files).write(to: folder.appending(path: "songs.json"), options: .atomic)
    }
}
