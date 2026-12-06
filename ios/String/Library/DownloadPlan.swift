import Foundation

/// What the phone does to its copy after a library arrives from String: the songs to fetch from Navidrome, the files
/// to remove, and the songs Navidrome doesn't have. Files are known by Navidrome's id, so a song renamed on the PC
/// (a new song id, the same file) keeps its copy, and two songs on one file share it.
struct DownloadPlan: Equatable, Sendable {
    struct Fetch: Equatable, Sendable {
        /// The first song in the library that plays this file.
        let song: String
        let navidrome: String
        var revision: String? = nil
    }

    /// Files to download, in the library's order, each once.
    let fetch: [Fetch]
    /// Navidrome ids of the files to remove, sorted. Empty unless String had read the whole library.
    let remove: [String]
    /// Song ids Navidrome doesn't have: they stay on the PC only.
    let notInNavidrome: [String]

    /// More than this many files going at once asks the person first.
    static let askAbove = 20

    var needsAsking: Bool { remove.count > Self.askAbove }

    init(songs: [(id: String, navidrome: String?)], complete: Bool, kept: Set<String>,
         revisions: [String: String] = [:], storedRevisions: [String: String] = [:], unmapped: Set<String> = []) {
        var fetch: [Fetch] = []
        var wanted: Set<String> = []
        var requested: Set<String> = []
        var missing: [String] = []
        for song in songs {
            guard let navidrome = song.navidrome, !navidrome.isEmpty else {
                missing.append(song.id)
                continue
            }
            wanted.insert(navidrome)
            if unmapped.contains(song.id) {
                if !kept.contains(navidrome) { missing.append(song.id) }
                continue
            }
            let revision = revisions[song.id]
            if !kept.contains(navidrome) || (revision != nil && revision != storedRevisions[navidrome]),
               requested.insert(navidrome).inserted {
                fetch.append(Fetch(song: song.id, navidrome: navidrome, revision: revision))
            }
        }
        self.fetch = fetch
        notInNavidrome = missing
        remove = complete ? kept.subtracting(wanted).sorted() : []
    }
}
