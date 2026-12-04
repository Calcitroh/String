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

    private struct Meta: Codable {
        let etag: String
        let at: Date
    }

    private var bodyFile: URL { folder.appending(path: "snapshot.json") }
    private var metaFile: URL { folder.appending(path: "snapshot-meta.json") }

    func save(body: Data, etag: String, at: Date) throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var marked = folder
        var values = URLResourceValues()
        values.isExcludedFromBackup = true
        try marked.setResourceValues(values)
        try body.write(to: bodyFile, options: .atomic)
        try JSONEncoder().encode(Meta(etag: etag, at: at)).write(to: metaFile, options: .atomic)
    }

    /// The kept copy, or nil when there is none or it can't be read.
    func load() -> (body: Data, etag: String, at: Date)? {
        guard let metaData = try? Data(contentsOf: metaFile),
            let meta = try? JSONDecoder().decode(Meta.self, from: metaData),
            let body = try? Data(contentsOf: bodyFile)
        else {
            return nil
        }
        return (body, meta.etag, meta.at)
    }
}
