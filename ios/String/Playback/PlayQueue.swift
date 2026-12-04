import Foundation

/// The list playing and where in it.
struct PlayQueue: Equatable, Sendable {
    enum Context: Equatable, Sendable {
        case album(String)
        case artist(String)
        case songs
        case liked
        case playlist(String)
        case search
    }

    enum Back: Equatable, Sendable {
        case previous
        case restart
    }

    private(set) var songs: [String]
    private(set) var index: Int
    let context: Context

    init(songs: [String], from: Int, context: Context) {
        self.songs = songs
        index = from
        self.context = context
    }

    var current: String? { nil }

    @discardableResult
    mutating func previous(at position: Double) -> Back { .restart }

    @discardableResult
    mutating func next(in library: Library) -> Bool { false }

    @discardableResult
    mutating func extend(in library: Library) -> Bool { false }

    mutating func move(to place: Int) {}

    func upNext(in library: Library) -> String? { nil }
}
