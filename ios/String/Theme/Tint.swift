/// The accent String draws with. Still a stub.
enum Tint: Equatable, Sendable {
    case mono, arc, ember

    init(setting: String?) {
        self = .mono
    }

    var rgba: RGBA {
        RGBA(0, 0, 0)
    }
}
