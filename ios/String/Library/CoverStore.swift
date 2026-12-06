import CryptoKit
import Foundation
import Observation

/// The covers the library can show right now. Publishing a file wakes the rows and record already showing that album.
@MainActor
@Observable
final class CoverStore {
    private let files: CoverFiles
    private var saved: [String: URL] = [:]
    @ObservationIgnored private var generation: UInt64 = 0
    private var artistAlbums: [String: [String]] = [:]

    init(folder: URL = URL.applicationSupportDirectory.appending(path: "String/covers")) {
        files = CoverFiles(folder: folder)
    }

    func file(seed: String) -> URL? {
        if let album = saved[seed] { return album }
        for key in artistAlbums[seed] ?? [] {
            if let album = saved[key] { return album }
        }
        return nil
    }

    /// Each foreground sync also opens the local covers, even offline or before the Navidrome login is available.
    func follow(_ library: Library, active: Bool, wifi: Bool, client: NavidromeClient?, now: Date = .now) async {
        guard active, !Task.isCancelled else { return }
        generation += 1
        let pass = generation
        let catalog = await files.catalog(library, generation: pass)
        guard generation == pass, !Task.isCancelled else { return }
        if saved != catalog.saved { saved = catalog.saved }
        if artistAlbums != catalog.artists { artistAlbums = catalog.artists }
        guard wifi, let client else { return }
        for album in catalog.pending {
            guard generation == pass, !Task.isCancelled else { return }
            do {
                if let url = try await files.fetch(album, with: client, now: now) {
                    guard generation == pass, !Task.isCancelled else { return }
                    saved[album.key] = url
                }
            } catch {
                switch error {
                case .failed, .unexpected: continue
                default: return   // Offline, cancelled, refused login or out of space. Retry on the next pass.
                }
            }
        }
    }
}

private actor CoverFiles {
    struct Pending: Sendable {
        let key: String
        let file: URL
        let songIDs: [String]
    }

    struct Catalog: Sendable {
        var saved: [String: URL] = [:]
        var artists: [String: [String]] = [:]
        var pending: [Pending] = []
    }

    let folder: URL
    private var latestGeneration: UInt64 = 0
    private var allowed: Set<String>?
    private var lastPruned: Set<String>?

    init(folder: URL) {
        self.folder = folder
    }

    func catalog(_ library: Library, generation: UInt64) -> Catalog {
        guard generation > latestGeneration, !Task.isCancelled else { return Catalog() }
        latestGeneration = generation
        let keys = Set(library.albums.map(\.key))
        allowed = keys
        let names = Set((try? FileManager.default.contentsOfDirectory(atPath: folder.path)) ?? [])
        var result = Catalog()
        var wanted: Set<String> = []
        for album in library.albums {
            let name = SHA256.hash(data: Data(album.key.utf8)).map { String(format: "%02x", $0) }.joined()
            wanted.insert(name)
            let url = folder.appending(path: name)
            if names.contains(name) {
                result.saved[album.key] = url
            } else {
                let ids = album.songs.compactMap { library.song($0)?.navidrome }.filter { !$0.isEmpty }
                if !ids.isEmpty {
                    result.pending.append(Pending(key: album.key, file: url, songIDs: ids))
                }
            }
        }
        if library.confirmedComplete, lastPruned != keys {
            var failed = false
            for name in names {
                let stem = name.hasSuffix(".missing") ? String(name.dropLast(8)) : name
                guard stem.utf8.count == 64, stem.allSatisfy({ $0.isASCII && $0.isHexDigit }),
                      !wanted.contains(stem) else { continue }
                do { try FileManager.default.removeItem(at: folder.appending(path: name)) }
                catch { failed = true }
            }
            lastPruned = failed ? nil : keys
        } else if !library.confirmedComplete {
            // Partial snapshots may introduce covers absent from the last complete catalog.
            lastPruned = nil
        }
        for artist in library.artists {
            var seen: Set<String> = []
            result.artists[artist.key] = artist.songs.compactMap {
                guard let key = library.song($0)?.albumKey, seen.insert(key).inserted else { return nil }
                return key
            }
        }
        return result
    }

    /// Only an explicit absence for every mapped song counts as a miss. Another track on a compilation can have art.
    func fetch(_ album: Pending, with client: NavidromeClient, now: Date) async throws(NavidromeError) -> URL? {
        let fm = FileManager.default
        let missing = album.file.appendingPathExtension("missing")
        if fm.fileExists(atPath: album.file.path) { return album.file }
        if let data = try? Data(contentsOf: missing), let retry = try? JSONDecoder().decode(Date.self, from: data),
            retry > now
        {
            return nil
        }
        var allAbsent = true
        var attempted: Set<String> = []
        for song in album.songIDs {
            guard !Task.isCancelled else { throw .cancelled }
            do throws(NavidromeError) {
                guard let id = try await client.coverID(song: song) else { continue }
                allAbsent = false
                guard attempted.insert(id).inserted else { continue }
                guard !Task.isCancelled else { throw NavidromeError.cancelled }
                let incoming = fm.temporaryDirectory.appending(path: UUID().uuidString)
                defer { try? fm.removeItem(at: incoming) }
                // The metadata can advertise a picture before Navidrome has resolved it.
                guard try await client.coverArt(id: id, size: Covers.coverPixels, to: incoming) else { continue }
                guard !Task.isCancelled else { throw NavidromeError.cancelled }
                guard Covers.thumbnail(file: incoming, pixels: 1) != nil else { continue }
                guard allowed?.contains(album.key) == true else { return nil }
                return try keep(incoming, for: album)
            } catch {
                // Navidrome doesn't know this song (yet): not a sign the album has no picture.
                guard case .failed(let code, _) = error, code == 70 else { throw error }
                allAbsent = false
            }
        }
        if allAbsent && !Task.isCancelled && allowed?.contains(album.key) == true {
            do {
                try prepare()
                let retry = now.addingTimeInterval(30 * 24 * 60 * 60)
                try JSONEncoder().encode(retry).write(to: missing, options: .atomic)
            } catch {
                throw .couldNotSave
            }
        }
        return nil
    }

    private func keep(_ incoming: URL, for album: Pending) throws(NavidromeError) -> URL {
        let fm = FileManager.default
        do {
            try prepare()
            if !fm.fileExists(atPath: album.file.path) {
                try fm.moveItem(at: incoming, to: album.file)
            }
            try? fm.removeItem(at: album.file.appendingPathExtension("missing"))
            return album.file
        } catch {
            throw .couldNotSave
        }
    }

    private func prepare() throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var url = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try url.setResourceValues(values)
    }
}
