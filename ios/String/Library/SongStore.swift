import Foundation
import Observation

/// One song file on the phone.
struct SongFile: Codable, Equatable, Sendable {
    let file: String
    let bytes: Int64
}

/// The phone's own copy of the songs.
@MainActor
@Observable
final class SongStore {
    let folder: URL
    private(set) var files: [String: SongFile] = [:]

    init(folder: URL) {
        self.folder = folder
    }

    var kept: Set<String> { [] }
    var bytes: Int64 { 0 }

    func file(navidrome: String) -> URL? { nil }

    nonisolated func incoming(navidrome: String) -> URL {
        folder.appending(path: "incoming/\(navidrome)")
    }

    func keep(navidrome: String, from file: URL) throws {}

    func remove(_ navidrome: [String]) {}

    nonisolated static func kind(of header: Data) -> String { "" }
}
