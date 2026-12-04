/// The screen the app opens on. The screenshot run picks one with `-screen <name>`; anything else opens Home.
enum ScreenRoute: String, CaseIterable {
    case home, albums, artists, songs, liked, playlist, album, nowplaying, queue, search, settings, pair
    /// Now Playing with Add to playlist open; Home asking for a new playlist's name.
    case addtoplaylist, newplaylist

    static func from(arguments: [String]) -> ScreenRoute {
        guard let flag = arguments.firstIndex(of: "-screen"), flag + 1 < arguments.count else {
            return .home
        }
        return ScreenRoute(rawValue: arguments[flag + 1]) ?? .home
    }

    /// `-playlist <name>`: the playlist the `playlist` route opens.
    static func playlist(arguments: [String]) -> String? {
        guard let flag = arguments.firstIndex(of: "-playlist"), flag + 1 < arguments.count else {
            return nil
        }
        return arguments[flag + 1]
    }
}

/// Where the library comes from: String on the PC, or the made-up one the screenshot run shows (`-library sample`).
enum LibrarySource: Equatable {
    case hub, sample

    static func from(arguments: [String]) -> LibrarySource {
        guard let flag = arguments.firstIndex(of: "-library"), flag + 1 < arguments.count,
            arguments[flag + 1] == "sample"
        else {
            return .hub
        }
        return .sample
    }
}
