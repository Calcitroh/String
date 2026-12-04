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
        throw DecodingError.dataCorrupted(.init(codingPath: [], debugDescription: "placeholder"))
    }

    func encode(to encoder: Encoder) throws {
        var c = encoder.container(keyedBy: Key.self)
        try c.encode(seq, forKey: .seq)
    }
}
