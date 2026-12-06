import Foundation
import Observation

/// Home's Genres row, as String's Home on the PC has it: each genre with five songs or more, biggest first, with its
/// songs. String works the genres out (the songs' own tags, Edit info, Last.fm); the phone only shows them.
struct Genres: Codable, Equatable, Sendable {
    var v: Int
    var genres: [Genre]

    struct Genre: Codable, Equatable, Sendable, Identifiable {
        var name: String
        var songs: [String]

        var id: String { name }
    }

    /// The genres with the songs this phone's library has, biggest first; a genre left without songs is left out.
    func playable(in library: Library) -> [Genre] {
        genres
            .map { Genre(name: $0.name, songs: $0.songs.filter { library.song($0) != nil }) }
            .filter { !$0.songs.isEmpty }
    }

    /// Made-up genres over the mockup library's songs.
    static func sample(_ library: Library) -> Genres {
        let names = ["Ambient", "Synthwave", "Jazz", "Soundtrack", "Indie rock", "Lo-fi", "Electronic", "Classical",
                     "Dream pop", "Post-rock", "City pop", "Trip hop", "Folk", "Shoegaze"]
        let ids = library.songs.map(\.id)
        let genres = names.enumerated().map { i, name in
            Genre(name: name, songs: ids.enumerated().filter { ($0.offset + i) % (2 + i / 3) == 0 }.map(\.element))
        }
        return Genres(v: 1, genres: genres.sorted { $0.songs.count > $1.songs.count })
    }
}

extension HubClient {
    /// String's genre buttons (`/v1/genres`): nil when the phone's copy (`etag`) is still current.
    func genres(token: String, etag: String?) async throws(HubError) -> (Genres, etag: String?)? {
        guard let got = try await document("/v1/genres", token: token, etag: etag) else { return nil }
        guard let genres = try? JSONDecoder().decode(Genres.self, from: got.0) else { throw .unexpected(200) }
        guard genres.v == 1 else { throw .newerString }
        return (genres, got.etag)
    }
}

/// The genres kept on the phone, so Home shows them at once and with String closed; asked for again when Home shows,
/// at most every ten minutes, and answered "no change" while nothing changed.
@MainActor
@Observable
final class GenreStore {
    private(set) var genres: Genres?
    @ObservationIgnored private let file: URL?
    @ObservationIgnored private var saved: Saved?
    @ObservationIgnored private var asking = false
    @ObservationIgnored private let session = HubClient.session()

    private struct Saved: Codable {
        var at: Date
        var host: String
        var etag: String?
        var genres: Genres
    }

    init(file: URL?) {
        self.file = file
        guard let file, let data = try? Data(contentsOf: file),
            let saved = try? JSONDecoder().decode(Saved.self, from: data)
        else { return }
        self.saved = saved
        genres = saved.genres
    }

    /// The mockups' made-up genres, never saved or asked for.
    init(sample: Genres) {
        file = nil
        genres = sample
    }

    static func standard() -> GenreStore {
        GenreStore(file: URL.applicationSupportDirectory.appending(path: "String/genres.json"))
    }

    /// Asks String for the genres unless the copy kept is younger than `fresh` seconds. Another PC's genres go.
    func refresh(pairing: Pairing?, fresh: TimeInterval = 600) {
        guard file != nil, !asking, let pairing else { return }
        if let saved, saved.host != pairing.host {
            self.saved = nil
            genres = nil
        }
        if let saved, Date().timeIntervalSince(saved.at) < fresh {
            return
        }
        asking = true
        let client = HubClient(host: pairing.host, port: pairing.port, session: session)
        let etag = saved?.etag
        Task {
            defer { asking = false }
            let got: (Genres, etag: String?)?
            do {
                got = try await client.genres(token: pairing.token, etag: genres == nil ? nil : etag)
            } catch {
                // A failed ask keeps the copy as it is.
                return
            }
            if let got {
                genres = got.0
                saved = Saved(at: Date(), host: pairing.host, etag: got.etag, genres: got.0)
            } else if var kept = saved {
                // No change: the copy kept is fresh again.
                kept.at = Date()
                saved = kept
            }
            save()
        }
    }

    private func save() {
        guard let file, let saved else { return }
        Task.detached(priority: .utility) {
            guard let data = try? JSONEncoder().encode(saved) else { return }
            try? FileManager.default.createDirectory(
                at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            try? data.write(to: file, options: .atomic)
        }
    }
}
