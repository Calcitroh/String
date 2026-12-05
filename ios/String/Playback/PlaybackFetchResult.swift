import Foundation

/// A missing file leaves the next download eligible. A connection, login or storage failure affects the list.
enum PlaybackFetchResult: Equatable, Sendable {
    case ready
    case missing
    case noLogin
    case failed(NavidromeError)
    /// Older fetch providers return only a Boolean and cannot identify the failed operation.
    case unavailable

    init(_ error: NavidromeError) {
        switch error {
        case .failed(70, _), .unexpected(404), .unexpected(410):
            self = .missing
        case .unexpected(401), .unexpected(403):
            self = .failed(.refused)
        default:
            self = .failed(error)
        }
    }

    var pauseReason: String? {
        switch self {
        case .ready, .missing: nil
        case .noLogin: "Add your Navidrome login in Settings to bring your songs over."
        case .failed(let error): error.words ?? "Song downloads paused for this list."
        case .unavailable: "Your PC couldn't send the song. Downloads paused for this list."
        }
    }
}
