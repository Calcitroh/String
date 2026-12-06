import CryptoKit
import Foundation
import Observation

/// One song file on the phone: its name in the songs folder and its size.
struct SongFile: Codable, Equatable, Sendable {
    let file: String
    let bytes: Int64
    var revision: String? = nil
    var song: String? = nil
    var otherSongs: Set<String>? = nil
    /// Media IDs this file can still play after a rescan, including at launch before sync runs.
    var fallbackFor: Set<String>? = nil

    var owners: Set<String> { (otherSongs ?? []).union(song.map { [$0] } ?? []) }

    mutating func associate(_ ids: Set<String>) {
        if song == nil { song = ids.min() }
        var others = owners.union(ids)
        if let song { others.remove(song) }
        otherSongs = others.isEmpty ? nil : others
    }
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
    @ObservationIgnored private var songsByMedia: [String: Set<String>] = [:]
    @ObservationIgnored private var wantedRevisions: [String: String] = [:]
    private var fallbacks: [String: Set<String>] = [:]
    @ObservationIgnored private var replacements: [String: Set<String>] = [:]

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
        for (id, file) in files {
            for target in file.fallbackFor ?? [] { fallbacks[target, default: []].insert(id) }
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

    /// Match the inventory to saved files by String song ID, even when a rescan has changed the media ID.
    func match(_ songs: [(id: String, navidrome: String?)], complete: Bool, revisions: [String: String] = [:]) {
        var mediaBySong: [String: String] = [:]
        var byMedia: [String: Set<String>] = [:]
        var wanted: [String: String] = [:]
        var unmapped: Set<String> = []
        for song in songs {
            if let id = song.navidrome, !id.isEmpty {
                mediaBySong[song.id] = id
                byMedia[id, default: []].insert(song.id)
                if wanted[id] == nil { wanted[id] = revisions[song.id] }
            } else {
                unmapped.insert(song.id)
            }
        }
        songsByMedia = byMedia
        wantedRevisions = wanted
        // Older indexes recorded one owner, or none. Remember shared and renamed songs while their IDs still match.
        var updated = files
        var changed = false
        var fallback: [String: Set<String>] = [:]
        var replace: [String: Set<String>] = [:]
        for (id, original) in files {
            var file = original
            if let ids = byMedia[id], !ids.isSubset(of: file.owners) {
                file.associate(ids)
            }
            let owners = file.owners
            let targets = Set(owners.compactMap { mediaBySong[$0] }).subtracting([id])
            var remembered = targets
            if !complete, let previous = file.fallbackFor {
                remembered.formUnion(previous.filter { byMedia[$0] == nil })
            }
            file.fallbackFor = remembered.isEmpty ? nil : remembered
            for target in remembered { fallback[target, default: []].insert(id) }
            if file != original {
                updated[id] = file
                changed = true
            }
            if complete, byMedia[id] == nil, !targets.isEmpty, owners.isDisjoint(with: unmapped) {
                replace[id] = targets
            }
        }
        if changed { try? commit(updated) }
        fallbacks = fallback
        replacements = replace
        remove(replacedCopies(replace.keys))
    }

    /// The player knows the current media ID. A direct play can supply its String ID before the first inventory.
    func file(navidrome: String, song: String? = nil) -> URL? {
        let exact = downloadedFile(navidrome: navidrome)
        let wanted = wantedRevisions[navidrome]
        if let exact, wanted == nil || files[navidrome]?.revision == wanted { return exact }
        if let song, fallbacks[navidrome] == nil {
            let ids = files.compactMap { $0.key != navidrome && $0.value.owners.contains(song) ? $0.key : nil }
            if !ids.isEmpty { fallbacks[navidrome] = Set(ids) }
        }
        for id in fallbacks[navidrome] ?? [] {
            if let file = downloadedFile(navidrome: id) { return file }
        }
        return exact
    }

    func hasCopy(navidrome: String) -> Bool {
        files[navidrome] != nil || fallbacks[navidrome]?.contains(where: { files[$0] != nil }) == true
    }

    /// A download must check the requested media ID itself, even when playback has a fallback.
    func downloadedFile(navidrome: String) -> URL? {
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

    /// Songs kept before each profile had a folder of its own (`old`, the songs folder itself): those this copy lacks
    /// move in, a song it already has again is deleted there, and the old list goes, so the phone neither fetches them
    /// again nor keeps two copies. True when there was an old copy.
    @discardableResult
    func adopt(from old: URL) -> Bool {
        let fm = FileManager.default
        let index = old.appending(path: "songs.json")
        guard !indexProblem, old.standardizedFileURL != folder.standardizedFileURL,
              let data = try? Data(contentsOf: index),
              let listed = try? JSONDecoder().decode([String: SongFile].self, from: data) else { return false }
        do { try prepare() } catch { return true }
        var updated = files
        var moved: [(from: URL, to: URL)] = []
        var extra: [URL] = []
        for (id, song) in listed {
            guard song.file == URL(fileURLWithPath: song.file).lastPathComponent, !song.file.isEmpty else { continue }
            let from = old.appending(path: song.file)
            let size = (try? fm.attributesOfItem(atPath: from.path))?[.size] as? NSNumber
            guard updated[id] == nil, song.bytes > 0, size?.int64Value == song.bytes else {
                extra.append(from)
                continue
            }
            let to = folder.appending(path: song.file)
            guard !fm.fileExists(atPath: to.path), (try? fm.moveItem(at: from, to: to)) != nil else {
                extra.append(from)
                continue
            }
            moved.append((from, to))
            updated[id] = song
        }
        do {
            try commit(updated)
        } catch {
            // Nothing is lost: the old list still names every file where it was.
            for file in moved { try? fm.moveItem(at: file.to, to: file.from) }
            return true
        }
        try? fm.removeItem(at: index)
        for url in extra { try? fm.removeItem(at: url) }
        return true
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
        let superseded = replacedCopies(fallbacks[navidrome] ?? [], saving: navidrome, revision: revision)
        var updated = files
        let old = updated.removeValue(forKey: navidrome)
        var retired = superseded.compactMap { updated.removeValue(forKey: $0) }
        if let old { retired.append(old) }
        var saved = SongFile(file: name, bytes: Int64(bytes), revision: revision, song: song)
        saved.associate((songsByMedia[navidrome] ?? []).union(old?.owners ?? []))
        saved.fallbackFor = old?.fallbackFor
        updated[navidrome] = saved
        try fm.moveItem(at: file, to: target)
        do {
            try commit(updated)
        } catch {
            try? fm.removeItem(at: target)
            throw error
        }
        // The download client decoded the incoming audio before handing it to the store.
        verified.insert(name)
        discard(retired)
    }

    /// Only a confirmed inventory can retire an old ID. Every song sharing it needs a readable replacement first.
    private func replacedCopies(
        _ candidates: some Sequence<String>, saving: String? = nil, revision: String? = nil
    ) -> [String] {
        candidates.filter { id in
            guard files[id] != nil, let targets = replacements[id] else { return false }
            return targets.allSatisfy { target in
                let version = target == saving ? revision : files[target]?.revision
                if let wanted = wantedRevisions[target], wanted != version { return false }
                return target == saving || downloadedFile(navidrome: target) != nil
            }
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
        discard(gone)
        return true
    }

    private func discard(_ gone: [SongFile]) {
        for song in gone {
            verified.remove(song.file)
            try? FileManager.default.removeItem(at: folder.appending(path: song.file))
        }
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
