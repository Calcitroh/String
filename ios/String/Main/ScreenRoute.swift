/// The screen the app opens on. The screenshot run picks one with `-screen <name>`; anything else opens Home.
enum ScreenRoute: String, CaseIterable {
    case home, albums, artists, songs, liked, playlist, album, nowplaying, queue, search, settings, pair
    /// Now Playing with Add to playlist open; Home asking for a new playlist's name.
    case addtoplaylist, newplaylist
    /// Stats, as Home's Your listening opens it.
    case stats
    /// Home scrolled down to last week's card.
    case week

    static func from(arguments: [String]) -> ScreenRoute {
        launch(arguments: arguments).screen
    }

    /// Lyrics is opened over Now Playing. Keep its return screen when launching directly into the overlay.
    static func launch(arguments: [String]) -> (screen: ScreenRoute, lyricsOpen: Bool) {
        guard let flag = arguments.firstIndex(of: "-screen"), flag + 1 < arguments.count else {
            return (.home, false)
        }
        let name = arguments[flag + 1]
        return name == "lyrics" ? (.nowplaying, true) : (ScreenRoute(rawValue: name) ?? .home, false)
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
