@preconcurrency import AVFoundation
@testable import StringPhone
import XCTest

/// The player, rendered offline (no speaker needed): songs join sample for sample, a song that won't open or isn't on
/// the phone is skipped with a quiet note, pausing holds the place, and the position follows what was heard.
@MainActor
final class PlayerEngineTests: XCTestCase {
    /// A made-up song: `frames` frames of one value, so the output shows where each song starts and stops.
    final class Tone: SoundSource {
        let frames: Int64
        let value: Float
        private var at: Int64 = 0

        init(frames: Int64, value: Float) {
            self.frames = frames
            self.value = value
        }

        func read(into buffer: AVAudioPCMBuffer) -> Int {
            let n = Int(min(Int64(buffer.frameCapacity), frames - at))
            for channel in 0..<2 {
                for i in 0..<n {
                    buffer.floatChannelData![channel][i] = value
                }
            }
            buffer.frameLength = AVAudioFrameCount(n)
            at += Int64(n)
            return n
        }

        func seek(to frame: Int64) -> Bool {
            at = min(max(0, frame), frames)
            return true
        }
    }

    private struct Unreadable: Error {}

    private let library: Library = {
        func song(_ id: String, _ title: String) -> Song {
            Song(
                id: id, title: title, artist: "ash", album: "A", albumKey: "A", artistKey: "ash", duration: 1, number: 1,
                disc: 1, year: 2020, navidrome: id)
        }
        return Library(
            songs: [song("s1", "Lantern"), song("s2", "Ember"), song("s3", "Tidewater"), song("s4", "Away")],
            albums: [Album(key: "A", name: "A", artist: "ash", year: 2020, songs: ["s1", "s2", "s3", "s4"])],
            artists: [Artist(key: "ash", name: "ash", songs: ["s1", "s2", "s3", "s4"])], liked: [], playlists: [],
            tint: .mono, art: .tinted)
    }()

    /// s1: 1,000 frames of 0.25; s2: 1,500 of 0.5; s3: 2,000 of 0.75; s2 won't open when `broken`; s4 isn't on the
    /// phone.
    private func engine(broken: Bool = false) -> PlayerEngine {
        let tones: [String: (Int64, Float)] = ["s1": (1_000, 0.25), "s2": (1_500, 0.5), "s3": (2_000, 0.75)]
        return PlayerEngine(
            library: { [library] in library },
            file: { song in song.id == "s4" ? nil : URL(filePath: "/made-up/\(song.id)") },
            open: { url in
                let id = url.lastPathComponent
                if broken && id == "s2" {
                    throw Unreadable()
                }
                let (frames, value) = tones[id]!
                return Tone(frames: frames, value: value)
            },
            output: .offline)
    }

    /// The left channel of `frames` rendered frames.
    private func heard(_ engine: PlayerEngine, _ frames: Int) -> [Float] {
        let buffer = engine.render(frames)
        return Array(UnsafeBufferPointer(start: buffer.floatChannelData![0], count: Int(buffer.frameLength)))
    }

    func test_songsJoinSampleForSample() {
        let player = engine()
        player.play(["s1", "s2", "s3"], from: 0, context: .album("A"))
        let out = heard(player, 2_500)
        XCTAssertEqual(out.count, 2_500)
        XCTAssertEqual(out.prefix(1_000).filter { $0 != 0.25 }.count, 0, "s1 whole")
        XCTAssertEqual(out.suffix(1_500).filter { $0 != 0.5 }.count, 0, "s2 from its first frame, no gap")
        XCTAssertEqual(player.now?.song.id, "s3", "s2's last frame was heard: s3 is next")
        XCTAssertEqual(player.now?.position ?? -1, 0, accuracy: 1e-9)
    }

    func test_aSongThatWontOpenIsSkipped() {
        let player = engine(broken: true)
        player.play(["s1", "s2", "s3"], from: 0, context: .album("A"))
        let out = heard(player, 1_500)
        XCTAssertEqual(out.suffix(500).filter { $0 != 0.75 }.count, 0, "s3 follows s1")
        XCTAssertEqual(player.now?.song.id, "s3")
        XCTAssertEqual(player.note, "Couldn't play Ember, so it was skipped.")
    }

    func test_aSongNotOnThePhoneIsSkipped() {
        let player = engine()
        player.play(["s4", "s1"], from: 0, context: .album("A"))
        _ = heard(player, 100)
        XCTAssertEqual(player.now?.song.id, "s1")
        XCTAssertEqual(player.note, "Away isn't on this phone yet, so it was skipped.")
    }

    /// Nothing in the list can play (none of it on the phone): it stops with a note, rather than go round for ever.
    func test_nothingOnThePhoneStopsQuietly() {
        let player = PlayerEngine(
            library: { [library] in library }, file: { _ in nil }, open: { _ in throw Unreadable() },
            output: .offline)
        player.play(["s1", "s2"], from: 0, context: .songs)
        let out = heard(player, 100)
        XCTAssertEqual(out.filter { $0 != 0 }.count, 0)
        XCTAssertEqual(player.note, "None of these songs are on this phone yet.")
        XCTAssertEqual(player.now?.playing, false)
        XCTAssertFalse(player.soundOn, "nothing to play: the sound rests")
    }

    /// What came from the PC, as the fetch leaves it: s4's file once it has arrived whole.
    final class Arrivals {
        var ids: Set<String> = []
    }

    /// s1 as before; s4 not on the phone until the fetch brings it (2,000 frames of 0.9), or never when the PC
    /// doesn't send it.
    private func fetching(sends: Bool, arrivals: Arrivals) -> PlayerEngine {
        PlayerEngine(
            library: { [library] in library },
            file: { song in song.id == "s4" && !arrivals.ids.contains("s4") ? nil : URL(filePath: "/made-up/\(song.id)") },
            open: { url in
                url.lastPathComponent == "s4" ? Tone(frames: 2_000, value: 0.9) : Tone(frames: 1_000, value: 0.25)
            },
            fetch: { song in
                if sends {
                    arrivals.ids.insert(song.id)
                }
                return sends
            },
            output: .offline)
    }

    /// A song not yet on the phone plays once its whole file has come from the PC, from its first frame.
    func test_aSongNotOnThePhoneIsFetchedThenPlayed() async {
        let arrivals = Arrivals()
        let player = fetching(sends: true, arrivals: arrivals)
        player.play(["s4", "s1"], from: 0, context: .album("A"))
        XCTAssertEqual(player.fetching?.id, "s4")
        XCTAssertEqual(player.now?.song.id, "s4")
        await player.settled()
        let out = heard(player, 100)
        XCTAssertEqual(out.filter { $0 != 0.9 }.count, 0, "s4 from its first frame")
        XCTAssertEqual(player.now?.song.id, "s4")
        XCTAssertEqual(player.now?.position ?? -1, 100 / 48_000, accuracy: 1e-9)
        XCTAssertNil(player.fetching)
        XCTAssertNil(player.note)
    }

    func test_aSongThePCDoesntSendIsSkipped() async {
        let player = fetching(sends: false, arrivals: Arrivals())
        player.play(["s4", "s1"], from: 0, context: .album("A"))
        await player.settled()
        let out = heard(player, 100)
        XCTAssertEqual(out.filter { $0 != 0.25 }.count, 0, "s1 plays instead")
        XCTAssertEqual(player.now?.song.id, "s1")
        XCTAssertEqual(player.note, "Away isn't on this phone yet, and your PC didn't send it.")
    }

    func test_pausingHoldsThePlace() {
        let player = engine()
        player.play(["s3"], from: 0, context: .album("A"))
        _ = heard(player, 500)
        player.toggle()
        XCTAssertEqual(player.now?.playing, false)
        let quiet = heard(player, 500)
        XCTAssertEqual(quiet.filter { $0 != 0 }.count, 0, "nothing plays while paused")
        XCTAssertEqual(player.now?.position ?? -1, 500 / 48_000, accuracy: 1e-9)
        player.toggle()
        let out = heard(player, 100)
        XCTAssertEqual(out.filter { $0 != 0.75 }.count, 0)
        XCTAssertEqual(player.now?.position ?? -1, 600 / 48_000, accuracy: 1e-9)
    }

    /// A paused String lets the phone's sound rest, so iOS can put it to sleep in the background; playing starts it
    /// again.
    func test_pausingLetsTheSoundRest() {
        let player = engine()
        player.play(["s3"], from: 0, context: .album("A"))
        _ = heard(player, 500)
        XCTAssertTrue(player.soundOn, "the sound runs while a song plays")
        player.toggle()
        XCTAssertFalse(player.soundOn, "paused, the sound rests")
        player.toggle()
        XCTAssertTrue(player.soundOn, "playing again starts it")
        XCTAssertEqual(heard(player, 100).filter { $0 != 0.75 }.count, 0)
    }

    /// When the list ends, the sound rests too. A library of one song, so nothing plays on after it.
    func test_theListEndingLetsTheSoundRest() {
        let one = Library(
            songs: [library.songs[0]], albums: [Album(key: "A", name: "A", artist: "ash", year: 2020, songs: ["s1"])],
            artists: [Artist(key: "ash", name: "ash", songs: ["s1"])], liked: [], playlists: [], tint: .mono,
            art: .tinted)
        let player = PlayerEngine(
            library: { one }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 1_000, value: 0.25) }, output: .offline)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 3_000)
        XCTAssertEqual(player.now?.playing, false)
        XCTAssertFalse(player.soundOn)
    }

    func test_seekingMovesWithinTheSong() {
        let player = engine()
        player.play(["s3"], from: 0, context: .album("A"))
        _ = heard(player, 100)
        player.seek(to: 0.02)
        _ = heard(player, 100)
        XCTAssertEqual(player.now?.position ?? -1, (960 + 100) / 48_000, accuracy: 1e-9)
    }

    /// One report of listening, as String's Stats get it.
    struct Report: Equatable {
        let song: String
        let seconds: Double
        let counted: Bool
        let ended: Bool
    }

    final class Reports {
        var list: [Report] = []
    }

    /// Every song a 1 s tone of 48,000 frames (or `frames`), and what the player says was heard kept in `reports`.
    private func listening(_ reports: Reports, frames: Int64 = 48_000) -> PlayerEngine {
        PlayerEngine(
            library: { [library] in library },
            file: { song in URL(filePath: "/made-up/\(song.id)") },
            open: { _ in Tone(frames: frames, value: 0.5) },
            heard: { kind, _, ended in
                if case .heard(let song, _, _, let seconds, let counted) = kind {
                    reports.list.append(Report(song: song, seconds: seconds, counted: counted, ended: ended))
                }
            },
            output: .offline)
    }

    func test_aPlayHeardToTheEndIsReported() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 50_000)
        XCTAssertEqual(reports.list, [Report(song: "s1", seconds: 1, counted: true, ended: true)])
    }

    func test_aShortListenIsNoPlay() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1", "s2"], from: 0, context: .album("A"))
        _ = heard(player, 12_000)
        player.next()
        XCTAssertEqual(reports.list, [Report(song: "s1", seconds: 0.25, counted: false, ended: true)])
    }

    func test_pausedTimeIsntHeard() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 24_000)
        player.toggle()
        _ = heard(player, 24_000)
        player.toggle()
        _ = heard(player, 30_000)
        XCTAssertEqual(reports.list.first, Report(song: "s1", seconds: 1, counted: true, ended: true))
        XCTAssertEqual(reports.list.count, 1)
    }

    /// A jump forward isn't heard; the play counts by where the song got to, as on the PC.
    func test_skippedRangesArentHeard() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 6_000)
        player.seek(to: 0.75)
        _ = heard(player, 20_000)
        XCTAssertEqual(reports.list.first, Report(song: "s1", seconds: 0.375, counted: true, ended: true))
        XCTAssertEqual(reports.list.count, 1)
    }

    /// A new list ends the play before it, even of the same song.
    func test_aNewListEndsThePlay() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 12_000)
        player.play(["s1"], from: 0, context: .songs)
        XCTAssertEqual(reports.list, [Report(song: "s1", seconds: 0.25, counted: false, ended: true)])
    }

    func test_aLongPlayIsReportedEveryTenSeconds() {
        let reports = Reports()
        let player = listening(reports, frames: 1_440_000)
        player.play(["s1"], from: 0, context: .album("A"))
        _ = heard(player, 528_000)
        XCTAssertEqual(reports.list.count, 1)
        XCTAssertEqual(reports.list.first?.ended, false)
        XCTAssertGreaterThanOrEqual(reports.list.first?.seconds ?? 0, 10)
        XCTAssertLessThan(reports.list.first?.seconds ?? 99, 11)
    }

    func test_nextAndPreviousMoveThroughTheList() {
        let player = engine()
        player.play(["s1", "s2", "s3"], from: 0, context: .album("A"))
        _ = heard(player, 100)
        player.next()
        _ = heard(player, 100)
        XCTAssertEqual(player.now?.song.id, "s2")
        player.previous()
        _ = heard(player, 100)
        XCTAssertEqual(player.now?.song.id, "s1", "within three seconds, Previous goes back a song")
    }
}
