import Foundation

/// The library as String on the PC sends it (wire format version 1, made by `phone_link/snapshot.rs`): the songs,
/// albums and artists as String shows them, likes newest first, playlists, the tint, how covers show, and each song's
/// lyrics timing shift. Hidden songs are never in it.
struct Snapshot: Decodable, Sendable {
    struct SongDoc: Decodable, Sendable {
        let id, title, artist, album, albumKey, artistKey: String
        let duration: Double
        let number, disc, year: Int
        /// The song's id in Navidrome, where the phone downloads it from; nil when Navidrome doesn't have it.
        let navidrome: String?
        let revision: String?
    }

    struct AlbumDoc: Decodable, Sendable {
        let key, name, artist: String
        let year: Int
        let songs: [String]
    }

    struct ArtistDoc: Decodable, Sendable {
        let key, name: String
        let songs: [String]
    }

    struct LikeDoc: Decodable, Sendable {
        let song: String
        /// When it was liked, in milliseconds since 1970.
        let at: Int64
    }

    struct PlaylistDoc: Decodable, Sendable {
        let id, name: String
        let songs: [String]
    }

    let api: Int
    let pcName: String?
    let profile: String?
    /// True when String had finished reading the whole library: only then may the phone drop songs missing from it.
    let complete: Bool
    let tint: String
    let art: String
    let songs: [SongDoc]
    let albums: [AlbumDoc]
    let artists: [ArtistDoc]
    let liked: [LikeDoc]
    let playlists: [PlaylistDoc]
    let lyricsShift: [String: Double]
    /// Each song's loop set on the PC; nil from a PC that doesn't send them.
    let loops: [String: SongLoop]?

    /// The newest wire format this app reads.
    static let readable = 1

    static func decode(_ data: Data) throws(SnapshotError) -> Snapshot {
        struct Head: Decodable {
            let api: Int
        }
        let decoder = JSONDecoder()
        guard let head = try? decoder.decode(Head.self, from: data) else {
            throw .unreadable
        }
        guard head.api <= readable else {
            throw .newerString
        }
        guard let snapshot = try? decoder.decode(Snapshot.self, from: data) else {
            throw .unreadable
        }
        return snapshot
    }
}

enum SnapshotError: Error, Equatable {
    /// String on the PC speaks a newer wire format than this app.
    case newerString
    case unreadable
}

extension Library {
    init(snapshot s: Snapshot, previousMappings: [String: String] = [:]) {
        self.init(
            songs: s.songs.map {
                Song(
                    id: $0.id, title: $0.title, artist: $0.artist, album: $0.album, albumKey: $0.albumKey,
                    artistKey: $0.artistKey, duration: $0.duration, number: $0.number, disc: $0.disc, year: $0.year,
                    navidrome: $0.navidrome.flatMap { $0.isEmpty ? nil : $0 } ?? previousMappings[$0.id],
                    revision: $0.revision, mappingMissing: $0.navidrome?.isEmpty != false)
            },
            albums: s.albums.map { Album(key: $0.key, name: $0.name, artist: $0.artist, year: $0.year, songs: $0.songs) },
            artists: s.artists.map { Artist(key: $0.key, name: $0.name, songs: $0.songs) },
            liked: s.liked.map { Like(song: $0.song, at: Date(timeIntervalSince1970: Double($0.at) / 1000)) },
            playlists: s.playlists.map { Playlist(id: $0.id, name: $0.name, songs: $0.songs) },
            tint: Tint(setting: s.tint),
            art: s.art == "colour" ? .colour : .tinted)
        loops = s.loops ?? [:]
    }
}
