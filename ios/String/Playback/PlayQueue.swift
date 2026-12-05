import Foundation

/// Playback order and list boundaries. A copy can plan ahead without publishing a continuation before it is heard.
struct PlayQueue: Equatable, Sendable {
    enum Context: Equatable, Sendable {
        case album(String)
        case artist(String)
        case songs
        case liked
        case playlist(String)
        case search
    }

    enum Repeat: String, Sendable {
        case off, all, one

        var next: Self {
            switch self {
            case .off: .all
            case .all: .one
            case .one: .off
            }
        }
    }

    enum Back: Equatable, Sendable {
        case previous
        case restart
    }

    private struct List: Equatable, Sendable {
        var start: Int
        let context: Context
    }

    private(set) var songs: [String]
    private(set) var index: Int
    private(set) var shuffled: Bool
    var repeatMode: Repeat
    private var lists: [List]
    private var original: [String]
    // Copies of a queue must choose the same random continuation for read-ahead and for Next.
    private var random: ShuffleRandom

    init(
        songs: [String], from: Int, context: Context, shuffled: Bool = false, repeatMode: Repeat = .off,
        seed: UInt64 = .random(in: .min ... .max)
    ) {
        self.songs = songs
        original = songs
        index = min(max(0, from), max(0, songs.count - 1))
        lists = [List(start: 0, context: context)]
        self.shuffled = shuffled
        self.repeatMode = repeatMode
        random = ShuffleRandom(state: seed)
        if shuffled, !songs.isEmpty {
            self.songs.swapAt(0, index)
            self.songs[1...].shuffle(using: &random)
            index = 0
        }
    }

    var current: String? { songs.indices.contains(index) ? songs[index] : nil }

    private var listIndex: Int { lists.lastIndex { $0.start <= index } ?? 0 }

    private func end(of list: Int) -> Int {
        list + 1 < lists.count ? lists[list + 1].start : songs.count
    }

    var context: Context { lists[listIndex].context }

    mutating func setShuffle(_ on: Bool) {
        guard shuffled != on else { return }
        shuffled = on
        guard let current else { return }
        let list = listIndex
        let end = self.end(of: list)
        let order = list == lists.count - 1 ? original : Array(songs[lists[list].start..<end])
        guard let anchor = order.firstIndex(of: current) else { return }
        var rest: [String]
        if on {
            rest = order
            rest.remove(at: anchor)
            rest.shuffle(using: &random)
        } else {
            rest = Array(order[(anchor + 1)...])
        }
        let delta = rest.count - (end - index - 1)
        songs.replaceSubrange((index + 1)..<end, with: rest)
        for i in (list + 1)..<lists.count {
            lists[i].start += delta
        }
    }

    @discardableResult
    mutating func previous(at position: Double, playable: (String) -> Bool = { _ in true }) -> Back {
        guard position <= 3.5 else { return .restart }
        if let previous = (0..<index).reversed().first(where: { playable(songs[$0]) }) {
            index = previous
            return .previous
        }
        if repeatMode == .all,
            let wrap = (index..<end(of: listIndex)).reversed().first(where: { playable(songs[$0]) }) {
            index = wrap
            return .previous
        }
        return .restart
    }

    @discardableResult
    mutating func next(in library: Library, userSkip: Bool = false) -> Bool {
        guard current != nil else { return false }
        if repeatMode == .one, !userSkip { return true }
        if repeatMode == .all {
            let list = listIndex
            index = index + 1 < end(of: list) ? index + 1 : lists[list].start
        } else if index + 1 < songs.count {
            index += 1
        } else {
            guard let more = continuation(in: library) else {
                return userSkip && current.flatMap(library.song) != nil
            }
            // The PC keeps up to 200 places of history across lists.
            let drop = max(0, songs.count - 200)
            if drop > 0 {
                let first = lists.lastIndex { $0.start <= drop } ?? 0
                lists.removeFirst(first)
                for i in lists.indices { lists[i].start = max(0, lists[i].start - drop) }
                songs.removeFirst(drop)
            }
            index = songs.count
            lists.append(List(start: index, context: more.context))
            original = more.original
            songs += more.songs
        }
        return true
    }

    func upNext(in library: Library) -> String? {
        var copy = self
        return copy.next(in: library) ? copy.current : nil
    }

    private typealias Continuation = (songs: [String], original: [String], context: Context)

    private mutating func continuation(in library: Library) -> Continuation? {
        guard let current else { return nil }
        let context = self.context
        switch context {
        case .album(let key):
            if let group = group(after: key, in: library.albums.map { ($0.key, $0.songs) }, library: library) {
                return (ordered(group.songs), group.songs, .album(group.key))
            }
        case .artist(let key):
            if let group = group(after: key, in: library.artists.map { ($0.key, $0.songs) }, library: library) {
                return (ordered(group.songs), group.songs, .artist(group.key))
            }
        default:
            break
        }
        let all = library.songs.map(\.id)
        guard all.contains(where: { $0 != current }) else { return nil }
        if context != .songs {
            let played = Set(original).union([current])
            let artist = library.song(current)?.artistKey ?? ""
            let rest = library.songs.filter { !played.contains($0.id) }
            if !rest.isEmpty {
                let same = ordered(rest.filter { !artist.isEmpty && $0.artistKey == artist }.map(\.id))
                let others = ordered(rest.filter { artist.isEmpty || $0.artistKey != artist }.map(\.id))
                let ids = same + others
                return (ids, ids, .songs)
            }
        }
        let order = context == .songs ? all : original.filter { library.song($0) != nil }
        guard order.contains(where: { $0 != current }) else { return nil }
        var ids = order
        if shuffled {
            ids = ordered(order.filter { $0 != current }) + order.filter { $0 == current }
        } else if ids.first == current {
            ids.removeFirst()
            ids.append(current)
        }
        return (ids, order, context)
    }

    private mutating func ordered(_ ids: [String]) -> [String] {
        shuffled ? ids.shuffled(using: &random) : ids
    }

    private typealias Group = (key: String, songs: [String])

    private mutating func group(after key: String, in groups: [Group], library: Library) -> Group? {
        let start = groups.firstIndex { $0.key == key }.map { $0 + 1 } ?? 0
        var candidates: [Group] = []
        for offset in groups.indices {
            let group = groups[(start + offset) % groups.count]
            guard group.key != key else { continue }
            let ids = group.songs.filter { library.song($0) != nil }
            if !ids.isEmpty {
                if !shuffled { return (group.key, ids) }
                candidates.append((group.key, ids))
            }
        }
        let recent = Set(songs[...index].suffix(31))
        let fresh = candidates.filter { $0.songs.contains { !recent.contains($0) } }
        return (fresh.isEmpty ? candidates : fresh).randomElement(using: &random)
    }
}

/// SplitMix64. The state travels with the queue cursor, so previews never consume its next choice.
private struct ShuffleRandom: RandomNumberGenerator, Equatable, Sendable {
    var state: UInt64

    mutating func next() -> UInt64 {
        state &+= 0x9E3779B97F4A7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58476D1CE4E5B9
        z = (z ^ (z >> 27)) &* 0x94D049BB133111EB
        return z ^ (z >> 31)
    }
}
