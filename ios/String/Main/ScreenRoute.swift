/// The screen the app opens on. The screenshot run picks one with `-screen <name>`; anything else opens Home.
enum ScreenRoute: String, CaseIterable {
    case home, albums, artists, songs, liked, playlist, album, nowplaying, queue, search, settings, fonts

    static func from(arguments: [String]) -> ScreenRoute {
        guard let flag = arguments.firstIndex(of: "-screen"), flag + 1 < arguments.count else {
            return .home
        }
        return ScreenRoute(rawValue: arguments[flag + 1]) ?? .home
    }
}
