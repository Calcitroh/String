import Foundation

/// One change made on the phone for String on the PC: numbered in the order it was made (`seq`), with the phone's
/// time in milliseconds (`at`; for a play, when it started). Sent as String's phone link reads it: flat, with `kind`.
struct Change: Codable, Equatable, Sendable {
    enum Kind: Equatable, Sendable {
        case like(song: String)
        case unlike(song: String)
        /// The phone makes the playlist's id (16 hex digits, as String does), so later changes can name it.
        case newPlaylist(id: String, name: String)
        case add(playlist: String, song: String)
        case remove(playlist: String, song: String)
        /// One play of a song: the seconds heard, and whether it counts as a play by String's rule. The names are
        /// used only when String no longer knows the song.
        case heard(song: String, title: String, artist: String, seconds: Double, counted: Bool)
    }

    let seq: Int
    let at: Int64
    let kind: Kind

    private enum Key: String, CodingKey {
        case seq, at, kind, song, playlist, name, title, artist, seconds, counted
    }

    init(seq: Int, at: Int64, kind: Kind) {
        self.seq = seq
        self.at = at
        self.kind = kind
    }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: Key.self)
        seq = try c.decode(Int.self, forKey: .seq)
        at = try c.decode(Int64.self, forKey: .at)
        func text(_ key: Key) throws -> String {
            try c.decode(String.self, forKey: key)
        }
        switch try text(.kind) {
        case "like": kind = .like(song: try text(.song))
        case "unlike": kind = .unlike(song: try text(.song))
        case "newPlaylist": kind = .newPlaylist(id: try text(.playlist), name: try text(.name))
        case "add": kind = .add(playlist: try text(.playlist), song: try text(.song))
        case "remove": kind = .remove(playlist: try text(.playlist), song: try text(.song))
        case "heard":
            kind = .heard(
                song: try text(.song), title: try text(.title), artist: try text(.artist),
                seconds: try c.decode(Double.self, forKey: .seconds),
                counted: try c.decode(Bool.self, forKey: .counted))
        case let other:
            throw DecodingError.dataCorruptedError(forKey: .kind, in: c, debugDescription: "No change called \(other)")
        }
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        try c.encode(seq, forKey: .seq)
        try c.encode(at, forKey: .at)
        switch kind {
        case .like(let song):
            try c.encode("like", forKey: .kind)
            try c.encode(song, forKey: .song)
        case .unlike(let song):
            try c.encode("unlike", forKey: .kind)
            try c.encode(song, forKey: .song)
        case .newPlaylist(let id, let name):
            try c.encode("newPlaylist", forKey: .kind)
            try c.encode(id, forKey: .playlist)
            try c.encode(name, forKey: .name)
        case .add(let playlist, let song):
            try c.encode("add", forKey: .kind)
            try c.encode(playlist, forKey: .playlist)
            try c.encode(song, forKey: .song)
        case .remove(let playlist, let song):
            try c.encode("remove", forKey: .kind)
            try c.encode(playlist, forKey: .playlist)
            try c.encode(song, forKey: .song)
        case .heard(let song, let title, let artist, let seconds, let counted):
            try c.encode("heard", forKey: .kind)
            try c.encode(song, forKey: .song)
            try c.encode(title, forKey: .title)
            try c.encode(artist, forKey: .artist)
            try c.encode(seconds, forKey: .seconds)
            try c.encode(counted, forKey: .counted)
        }
    }
}
