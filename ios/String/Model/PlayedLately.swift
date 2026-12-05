import Foundation

/// The songs this phone played lately, newest first, kept between launches: Home's "Played lately" albums and the
/// queue's Recent list. A song counts once it has started playing; playing it again moves it to the front.
struct PlayedLately: Equatable, Sendable {
    static let most = 60
    private(set) var songs: [String]

    init(songs: [String] = []) {
        self.songs = Array(songs.prefix(Self.most))
    }

    mutating func heard(_ id: String) {
        guard songs.first != id else { return }
        songs.removeAll { $0 == id }
        songs.insert(id, at: 0)
        if songs.count > Self.most {
            songs.removeLast(songs.count - Self.most)
        }
    }

    /// The albums of those songs still in the library, newest first, each once.
    func albums(in library: Library, most: Int = 8) -> [String] {
        var seen = Set<String>()
        var keys: [String] = []
        for id in songs {
            guard let key = library.song(id)?.albumKey, library.album(key) != nil, seen.insert(key).inserted else {
                continue
            }
            keys.append(key)
            if keys.count == most { break }
        }
        return keys
    }

    /// The songs still in the library, newest first, leaving out `playing` (the queue shows it on its own).
    func list(in library: Library, leaving playing: String?) -> [Song] {
        songs.filter { $0 != playing }.compactMap { library.song($0) }
    }

    static func load(_ defaults: UserDefaults = .standard) -> PlayedLately {
        PlayedLately(songs: defaults.stringArray(forKey: key) ?? [])
    }

    func save(_ defaults: UserDefaults = .standard) {
        defaults.set(songs, forKey: Self.key)
    }

    private static let key = "playedLately"
}
