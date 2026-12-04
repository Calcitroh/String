import AVFoundation
import MediaPlayer

/// The player's answers to what iOS tells it.
enum SessionEvents {
    enum Interruption: Equatable {
        case began
        case ended(shouldResume: Bool)
    }

    enum Action: Equatable {
        case pause
        case resume
        case nothing
    }

    static func interruption(_ event: Interruption, playing: Bool, pausedByIt: Bool) -> Action { .nothing }

    static func routeChange(_ reason: AVAudioSession.RouteChangeReason) -> Action { .nothing }

    static func nowPlayingInfo(_ now: NowPlaying) -> [String: Any] { [:] }
}
