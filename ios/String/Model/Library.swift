import Foundation

/// One song, as String on the PC knows it. `id` is String's song id; `albumKey` and `artistKey` name its album and
/// artist the way the PC's library does.
struct Song: Identifiable, Hashable, Sendable {
    let id: String
    let title, artist, album, albumKey, artistKey: String
    let duration: Double
    let number, disc, year: Int
    /// Navidrome's id for the song's file, where the phone gets its copy; nil when Navidrome doesn't have it.
    var navidrome: String? = nil
    var revision: String? = nil
    var mappingMissing = false
}

struct Album: Identifiable, Sendable {
    var id: String { key }
    let key, name, artist: String
    let year: Int
    /// Song ids, in the album's order.
    let songs: [String]
}

struct Artist: Sendable {
    let key, name: String
    let songs: [String]
}

struct Playlist: Identifiable, Sendable {
    let id, name: String
    let songs: [String]
}

struct Like: Sendable {
    let song: String
    let at: Date
}

/// How covers show: in the tint (String's default, `set.artMono`) or in their own colours.
enum CoverArt: Sendable {
    case tinted, colour
}

/// The whole library the phone shows: filled from String on the PC, or from `SampleLibrary` for the mockups.
struct Library: Sendable {
    let songs: [Song]
    var confirmedComplete = false
    let albums: [Album]
    let artists: [Artist]
    /// Newest first, as String sends them.
    private(set) var liked: [Like]
    private(set) var playlists: [Playlist]
    let tint: Tint
    let art: CoverArt
    private let songIndex: [String: Song]
    /// The songs' loops, as String on the PC plays them.
    var loops: [String: SongLoop] = [:]
    private let albumIndex: [String: Album]

    init(
        songs: [Song], albums: [Album], artists: [Artist], liked: [Like], playlists: [Playlist], tint: Tint,
        art: CoverArt
    ) {
        self.songs = songs
        self.albums = albums
        self.artists = artists
        self.liked = liked
        self.playlists = playlists
        self.tint = tint
        self.art = art
        songIndex = Dictionary(songs.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })
        albumIndex = Dictionary(albums.map { ($0.key, $0) }, uniquingKeysWith: { first, _ in first })
    }

    /// No songs yet: what the screens show before the first copy arrives from String.
    static let empty = Library(songs: [], albums: [], artists: [], liked: [], playlists: [], tint: .mono, art: .tinted)

    func song(_ id: String) -> Song? {
        songIndex[id]
    }

    func album(_ key: String) -> Album? {
        albumIndex[key]
    }

    /// The song's loop, when String on the PC has one for it.
    func loop(_ id: String) -> SongLoop? {
        loops[id]
    }

    /// This library with the phone's waiting changes on top: a like first in Liked, an unlike gone, a new playlist
    /// last, a song added at a playlist's end (once) or taken out. Changes to a playlist it doesn't have, and
    /// listening, change nothing shown.
    func applying(_ changes: [Change]) -> Library {
        guard !changes.isEmpty else {
            return self
        }
        var liked = self.liked
        var playlists = self.playlists
        func edit(_ id: String, _ songs: ([String]) -> [String]) {
            if let i = playlists.firstIndex(where: { $0.id == id }) {
                let list = playlists[i]
                playlists[i] = Playlist(id: list.id, name: list.name, songs: songs(list.songs))
            }
        }
        for change in changes {
            switch change.kind {
            case .like(let song):
                if !liked.contains(where: { $0.song == song }) {
                    liked.insert(Like(song: song, at: Date(timeIntervalSince1970: Double(change.at) / 1000)), at: 0)
                }
            case .unlike(let song):
                liked.removeAll { $0.song == song }
            case .newPlaylist(let id, let name):
                if !playlists.contains(where: { $0.id == id }) {
                    playlists.append(Playlist(id: id, name: name, songs: []))
                }
            case .add(let playlist, let song):
                edit(playlist) { $0.contains(song) ? $0 : $0 + [song] }
            case .remove(let playlist, let song):
                edit(playlist) { $0.filter { $0 != song } }
            case .heard:
                break
            }
        }
        var shown = self
        shown.liked = liked
        shown.playlists = playlists
        return shown
    }
}

/// What plays: the song, how far in (seconds), and whether it's playing or paused.
struct NowPlaying: Sendable {
    let song: Song
    let position: Double
    let playing: Bool
}
