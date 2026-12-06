import CryptoKit
import Foundation

/// The last library String sent, kept on the phone so the app opens at once and works with the PC off. It lives in
/// Application Support (iOS never clears it for space) and stays out of the iCloud backup.
struct SnapshotCache: Sendable {
    let folder: URL

    init(folder: URL) {
        self.folder = folder
    }

    /// Where the app keeps it.
    static func standard() -> SnapshotCache {
        SnapshotCache(folder: URL.applicationSupportDirectory.appending(path: "String/hub"))
    }

    static func folderName(for scope: String) -> String {
        SHA256.hash(data: Data(scope.utf8)).map { String(format: "%02x", $0) }.joined()
    }

    func scoped(_ scope: String?) -> SnapshotCache {
        guard let scope else { return self }
        return SnapshotCache(folder: folder.appending(path: "profiles/\(Self.folderName(for: scope))"))
    }

    struct Binding: Codable {
        let scope: String?
    }

    private func bindingFile(_ profile: String) -> URL {
        folder.appending(path: "bindings/\(Self.folderName(for: profile)).json")
    }

    func bind(profile: String, to scope: String?) {
        if let existing = binding(for: profile), existing.scope == scope { return }
        let file = bindingFile(profile)
        do {
            try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try JSONEncoder().encode(Binding(scope: scope)).write(to: file, options: .atomic)
        } catch {
            // Existing pairings continue to use their Keychain scope if a future re-pair cannot be linked.
        }
    }

    func binding(for profile: String) -> Binding? {
        (try? Data(contentsOf: bindingFile(profile))).flatMap { try? JSONDecoder().decode(Binding.self, from: $0) }
    }

    private var lastScopeFile: URL { folder.appending(path: "last-profile") }

    var lastScope: String? { try? String(contentsOf: lastScopeFile, encoding: .utf8) }

    func remember(scope: String?) throws {
        let fm = FileManager.default
        if let scope {
            try fm.createDirectory(at: folder, withIntermediateDirectories: true)
            try Data(scope.utf8).write(to: lastScopeFile, options: .atomic)
        } else if fm.fileExists(atPath: lastScopeFile.path) {
            try fm.removeItem(at: lastScopeFile)
        }
    }

    struct Saved: Codable {
        let body: Data
        let etag: String
        let at: Date
        let mappings: [String: String]
    }

    private struct Meta: Codable {
        let etag: String
        let at: Date
    }

    private var bodyFile: URL { folder.appending(path: "snapshot.json") }
    private var metaFile: URL { folder.appending(path: "snapshot-meta.json") }

    func save(body: Data, etag: String, at: Date, mappings: [String: String] = [:]) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var marked = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try marked.setResourceValues(values)
        let saved = Saved(body: body, etag: etag, at: at, mappings: mappings)
        try PropertyListEncoder().encode(saved).write(to: folder.appending(path: "snapshot.plist"), options: .atomic)
        for legacy in [bodyFile, metaFile] where FileManager.default.fileExists(atPath: legacy.path) {
            try? FileManager.default.removeItem(at: legacy)
        }
    }

    /// The kept copy, or nil when there is none or it can't be read.
    func load() -> Saved? {
        let archive = folder.appending(path: "snapshot.plist")
        if FileManager.default.fileExists(atPath: archive.path) {
            return (try? Data(contentsOf: archive)).flatMap { try? PropertyListDecoder().decode(Saved.self, from: $0) }
        }
        guard let metaData = try? Data(contentsOf: metaFile),
            let meta = try? JSONDecoder().decode(Meta.self, from: metaData),
            let body = try? Data(contentsOf: bodyFile)
        else {
            return nil
        }
        return Saved(body: body, etag: meta.etag, at: meta.at, mappings: [:])
    }
}
