import Foundation

/// What the phone does to its copy after a library arrives from String: the songs to fetch from Navidrome, the files
/// to remove, and the songs Navidrome doesn't have.
struct DownloadPlan: Equatable, Sendable {
    struct Fetch: Equatable, Sendable {
        let song: String
        let navidrome: String
    }

    let fetch: [Fetch]
    let remove: [String]
    let notInNavidrome: [String]
    var needsAsking: Bool { false }

    init(songs: [(id: String, navidrome: String?)], complete: Bool, kept: Set<String>) {
        fetch = []
        remove = []
        notInNavidrome = []
    }
}
