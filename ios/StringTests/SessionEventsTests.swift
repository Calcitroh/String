import AVFoundation
import MediaPlayer
@testable import StringPhone
import XCTest

/// What the player does when iOS speaks up: a call pauses it, and it plays on afterwards only when iOS says to and the
/// call was what paused it; headphones coming out pause it; the lock screen shows the song, its length and place.
final class SessionEventsTests: XCTestCase {
    func test_aCallPausesWhatPlays() {
        XCTAssertEqual(SessionEvents.interruption(.began, playing: true, pausedByIt: false), .pause)
        XCTAssertEqual(SessionEvents.interruption(.began, playing: false, pausedByIt: false), .nothing)
    }

    func test_afterTheCallItPlaysOnOnlyWhenIOSSaysSo() {
        XCTAssertEqual(SessionEvents.interruption(.ended(shouldResume: true), playing: false, pausedByIt: true), .resume)
        XCTAssertEqual(
            SessionEvents.interruption(.ended(shouldResume: false), playing: false, pausedByIt: true), .nothing)
    }

    /// Paused by the person before the call: it stays paused.
    func test_aSongPausedBeforeTheCallStaysPaused() {
        XCTAssertEqual(
            SessionEvents.interruption(.ended(shouldResume: true), playing: false, pausedByIt: false), .nothing)
    }

    func test_headphonesComingOutPause() {
        XCTAssertEqual(SessionEvents.routeChange(.oldDeviceUnavailable), .pause)
        let others: [AVAudioSession.RouteChangeReason] = [
            .unknown, .newDeviceAvailable, .categoryChange, .override, .wakeFromSleep, .noSuitableRouteForCategory,
            .routeConfigurationChange,
        ]
        for reason in others {
            XCTAssertEqual(SessionEvents.routeChange(reason), .nothing, "\(reason.rawValue)")
        }
    }

    func test_theLockScreenShowsTheSong() {
        let song = Song(
            id: "s1", title: "Tidewater", artist: "Morrow Lane", album: "Glass Harbour", albumKey: "a", artistKey: "m",
            duration: 214, number: 1, disc: 1, year: 2019)
        let info = SessionEvents.nowPlayingInfo(NowPlaying(song: song, position: 61.5, playing: true))
        XCTAssertEqual(info[MPMediaItemPropertyTitle] as? String, "Tidewater")
        XCTAssertEqual(info[MPMediaItemPropertyArtist] as? String, "Morrow Lane")
        XCTAssertEqual(info[MPMediaItemPropertyAlbumTitle] as? String, "Glass Harbour")
        XCTAssertEqual(info[MPMediaItemPropertyPlaybackDuration] as? Double, 214)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyElapsedPlaybackTime] as? Double, 61.5)
        XCTAssertEqual(info[MPNowPlayingInfoPropertyPlaybackRate] as? Double, 1)
        let paused = SessionEvents.nowPlayingInfo(NowPlaying(song: song, position: 61.5, playing: false))
        XCTAssertEqual(paused[MPNowPlayingInfoPropertyPlaybackRate] as? Double, 0)
    }
}
