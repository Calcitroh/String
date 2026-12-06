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
        /// A genre from Home's Genres row, by name.
        case genre(String)
        /// Stats' Top songs.
        case top
        /// Home's Your week card: last week's top songs.
        case week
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

    enum Placement: Equatable, Sendable { case next, end }
    enum Destination: Hashable, Sendable { case index(Int), continuation }

    private struct List: Equatable, Sendable {
        var start: Int
        let context: Context
        var original: [String]
        var pins: [Int: Placement] = [:]
    }

    private(set) var songs: [String]
    private(set) var index: Int
    private(set) var shuffled: Bool
    var repeatMode: Repeat
    private var lists: [List]
    /// Each visible occurrence's position in its list's unshuffled order, including duplicate song IDs.
    private var places: [Int]
    private var original: [String] { lists[listIndex].original }
    // Copies of a queue must choose the same random continuation for read-ahead and for Next.
    private var random: ShuffleRandom

    init(
        songs: [String], from: Int, context: Context, shuffled: Bool = false, repeatMode: Repeat = .off,
        seed: UInt64 = .random(in: .min ... .max)
    ) {
        self.songs = songs
        places = Array(songs.indices)
        index = min(max(0, from), max(0, songs.count - 1))
        lists = [List(start: 0, context: context, original: songs)]
        self.shuffled = shuffled
        self.repeatMode = repeatMode
        random = ShuffleRandom(state: seed)
        if shuffled, !songs.isEmpty {
            places.swapAt(0, index)
            places[1...].shuffle(using: &random)
            self.songs = places.map { songs[$0] }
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
        guard current != nil else { return }
        let list = listIndex
        let end = self.end(of: list)
        let order = lists[list].original
        let anchor = places[index]
        let pins = lists[list].pins
        let upcoming = places[(index + 1)..<end]
        let first = upcoming.filter { pins[$0] == .next }
        let last = upcoming.filter { pins[$0] == .end }
        var rest = order.indices.filter { $0 != anchor && (on || $0 > anchor) && pins[$0] == nil }
        if on { rest.shuffle(using: &random) }
        let tail = first + rest + last
        let delta = tail.count - upcoming.count
        places.replaceSubrange((index + 1)..<end, with: tail)
        songs.replaceSubrange((index + 1)..<end, with: tail.map { order[$0] })
        for i in (list + 1)..<lists.count { lists[i].start += delta }
    }

    mutating func insert(_ song: String, at placement: Placement) {
        guard current != nil else { return }
        let list = listIndex
        let limit = end(of: list)
        let canonical = placement == .next ? places[index] + 1 : lists[list].original.count
        let visible = placement == .next ? index + 1 : limit
        lists[list].original.insert(song, at: canonical)
        let shifted = lists[list].pins.map { ($0.key >= canonical ? $0.key + 1 : $0.key, $0.value) }
        lists[list].pins = Dictionary(uniqueKeysWithValues: shifted)
        lists[list].pins[canonical] = placement
        for i in lists[list].start..<limit where places[i] >= canonical { places[i] += 1 }
        places.insert(canonical, at: visible)
        songs.insert(song, at: visible)
        for i in (list + 1)..<lists.count { lists[i].start += 1 }
    }

    func upcoming(in library: Library, limit: Int) -> [(destination: Destination, song: String)] {
        guard current != nil, limit > 0 else { return [] }
        let end = repeatMode == .all ? self.end(of: listIndex) : songs.count
        let next = ((index + 1)..<end).prefix(limit).map { (Destination.index($0), songs[$0]) }
        if !next.isEmpty { return next }
        var copy = self
        guard copy.next(in: library, userSkip: true),
              let id = copy.current, repeatMode == .all || copy.index != index || copy.songs != songs else { return [] }
        return [(.continuation, id)]
    }

    mutating func jump(to destination: Destination, song: String, in library: Library) -> Bool {
        switch destination {
        case .index(let place):
            guard songs.indices.contains(place), songs[place] == song else { return false }
            index = place
        case .continuation:
            var copy = self
            guard copy.next(in: library, userSkip: true), copy.current == song else { return false }
            self = copy
        }
        return true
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
                places.removeFirst(drop)
            }
            index = songs.count
            lists.append(List(start: index, context: more.context, original: more.original))
            if more.songs == more.original {
                places.append(contentsOf: more.original.indices)
            } else {
                // Each shuffled or rotated occurrence still refers to its own place in the original list.
                var occurrences: [String: [Int]] = [:]
                for i in more.original.indices.reversed() {
                    occurrences[more.original[i], default: []].append(i)
                }
                places += more.songs.map { occurrences[$0]!.removeLast() }
            }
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
