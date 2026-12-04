import Foundation

/// The list playing and where in it. Lists played one after another stay in the queue, so Previous can go back
/// across them; each keeps the place it started at and where it came from.
struct PlayQueue: Equatable, Sendable {
    /// Where a list came from, which decides what plays after it.
    enum Context: Equatable, Sendable {
        case album(String)
        case artist(String)
        case songs
        case liked
        case playlist(String)
        case search
    }

    /// What Previous did.
    enum Back: Equatable, Sendable {
        case previous
        case restart
    }

    private struct List: Equatable, Sendable {
        let start: Int
        let context: Context
    }

    private(set) var songs: [String]
    private(set) var index: Int
    private var lists: [List]

    init(songs: [String], from: Int, context: Context) {
        self.songs = songs
        index = min(max(0, from), max(0, songs.count - 1))
        lists = [List(start: 0, context: context)]
    }

    var current: String? {
        songs.indices.contains(index) ? songs[index] : nil
    }

    /// Where the list now playing came from.
    var context: Context {
        lists.last { $0.start <= index }?.context ?? lists[0].context
    }

    /// Previous at `position` seconds into the song: back a song within three seconds, else the song again.
    @discardableResult
    mutating func previous(at position: Double) -> Back {
        guard position < 3, index > 0 else {
            return .restart
        }
        index -= 1
        return .previous
    }

    /// Moves to the next song, going on past the end of the list as String does; false when nothing comes next.
    @discardableResult
    mutating func next(in library: Library) -> Bool {
        if index + 1 < songs.count {
            index += 1
            return true
        }
        guard extend(in: library) else {
            return false
        }
        index += 1
        return true
    }

    /// Adds what plays after the queue's last list to its end, without moving; false when nothing does. The player
    /// calls it to read on past the end before the last song finishes.
    @discardableResult
    mutating func extend(in library: Library) -> Bool {
        guard let more = continuation(in: library) else {
            return false
        }
        lists.append(List(start: songs.count, context: more.context))
        songs += more.songs
        return true
    }

    /// Goes to a place in the queue (the one after a song that couldn't play, say).
    mutating func move(to place: Int) {
        if songs.indices.contains(place) {
            index = place
        }
    }

    /// The song after the current one, the next list's first when this is the last: what the player readies before
    /// the current song ends.
    func upNext(in library: Library) -> String? {
        index + 1 < songs.count ? songs[index + 1] : continuation(in: library)?.songs.first
    }

    /// What plays after the queue's last list: the next album or artist in the library's order (back to the first
    /// after the last), Songs from the top, and after anything else the library's other songs, the same artist's
    /// first.
    func continuation(in library: Library) -> (songs: [String], context: Context)? {
        let last = lists[lists.count - 1]
        let current = songs.last ?? ""
        switch last.context {
        case .album(let key):
            if let album = Self.after(key, in: library.albums.map { ($0.key, $0.songs) }) {
                return (album.songs, .album(album.key))
            }
        case .artist(let key):
            if let artist = Self.after(key, in: library.artists.map { ($0.key, $0.songs) }) {
                return (artist.songs, .artist(artist.key))
            }
        case .songs:
            var all = library.songs.map(\.id)
            if all.first == current {
                all.removeFirst()
                all.append(current)
            }
            return all.contains { $0 != current } ? (all, .songs) : nil
        default:
            break
        }
        let played = Set(songs[min(last.start, songs.count)...]).union([current])
        let artist = library.song(current)?.artistKey ?? ""
        let rest = library.songs.filter { !played.contains($0.id) }
        let same = rest.filter { !artist.isEmpty && $0.artistKey == artist }.map(\.id)
        let others = rest.filter { artist.isEmpty || $0.artistKey != artist }.map(\.id)
        return same.isEmpty && others.isEmpty ? nil : (same + others, .songs)
    }

    /// The group after `key` with songs in it, back to the first after the last; nil when there's no other.
    private static func after(_ key: String, in groups: [(key: String, songs: [String])]) -> (
        key: String, songs: [String]
    )? {
        guard let at = groups.firstIndex(where: { $0.key == key }) else {
            return nil
        }
        for step in 1..<max(1, groups.count) {
            let group = groups[(at + step) % groups.count]
            if !group.songs.isEmpty {
                return group
            }
        }
        return nil
    }
}
