import AVFoundation
import MediaPlayer
import UIKit

/// The player's answers to what iOS tells it, as plain decisions the tests can check: a call (an interruption), a
/// change of where the sound goes, and what the lock screen and Control Center show.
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

    /// A call pauses what plays; afterwards it plays on only when iOS says it should and the call was what paused it.
    static func interruption(_ event: Interruption, playing: Bool, pausedByIt: Bool) -> Action {
        switch event {
        case .began:
            playing ? .pause : .nothing
        case .ended(let shouldResume):
            shouldResume && pausedByIt ? .resume : .nothing
        }
    }

    /// Headphones coming out (or a speaker going away) pause; nothing else does.
    static func routeChange(_ reason: AVAudioSession.RouteChangeReason) -> Action {
        reason == .oldDeviceUnavailable ? .pause : .nothing
    }

    /// The song as the lock screen and Control Center show it, with its album's picture when there is one.
    static func nowPlayingInfo(_ now: NowPlaying, artwork: MPMediaItemArtwork? = nil) -> [String: Any] {
        var info: [String: Any] = [
            MPMediaItemPropertyTitle: now.song.title,
            MPMediaItemPropertyArtist: now.song.artist,
            MPMediaItemPropertyAlbumTitle: now.song.album,
            MPMediaItemPropertyPlaybackDuration: now.song.duration,
            MPNowPlayingInfoPropertyElapsedPlaybackTime: now.position,
            MPNowPlayingInfoPropertyPlaybackRate: now.playing ? 1.0 : 0.0,
            MPNowPlayingInfoPropertyDefaultPlaybackRate: 1.0,
        ]
        if let artwork {
            info[MPMediaItemPropertyArtwork] = artwork
        }
        return info
    }

    /// A picture as the lock screen takes it. Made off the main actor on purpose: iOS asks for the image on a queue of
    /// its own, and a closure made on the main actor would insist on running there.
    nonisolated static func artwork(_ image: CGImage) -> MPMediaItemArtwork {
        let picture = UIImage(cgImage: image)
        return MPMediaItemArtwork(boundsSize: picture.size) { _ in picture }
    }

    /// Reads iOS's interruption notice.
    static func interruption(from note: Notification) -> Interruption? {
        guard let raw = note.userInfo?[AVAudioSessionInterruptionTypeKey] as? UInt,
            let type = AVAudioSession.InterruptionType(rawValue: raw)
        else {
            return nil
        }
        switch type {
        case .began:
            return .began
        case .ended:
            let options = (note.userInfo?[AVAudioSessionInterruptionOptionKey] as? UInt)
                .map(AVAudioSession.InterruptionOptions.init(rawValue:)) ?? []
            return .ended(shouldResume: options.contains(.shouldResume))
        @unknown default:
            return nil
        }
    }

    /// Reads iOS's route-change notice.
    static func routeChange(from note: Notification) -> AVAudioSession.RouteChangeReason {
        (note.userInfo?[AVAudioSessionRouteChangeReasonKey] as? UInt)
            .flatMap(AVAudioSession.RouteChangeReason.init(rawValue:)) ?? .unknown
    }
}
