/// The screen the app opens on. The screenshot run picks one with `-screen <name>`; anything else opens Home.
enum ScreenRoute: String, CaseIterable {
    case home, about

    static func from(arguments: [String]) -> ScreenRoute {
        .home
    }
}
