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
        let ramp: Bool
        let canSeek: Bool
        private var at: Int64 = 0

        init(frames: Int64, value: Float, ramp: Bool = false, canSeek: Bool = true) {
            self.frames = frames
            self.value = value
            self.ramp = ramp
            self.canSeek = canSeek
        }

        func read(into buffer: AVAudioPCMBuffer) -> Int {
            let n = Int(min(Int64(buffer.frameCapacity), frames - at))
            for channel in 0..<2 {
                for i in 0..<n {
                    buffer.floatChannelData![channel][i] = value + (ramp ? Float(at + Int64(i)) / 2_097_152 : 0)
                }
            }
            buffer.frameLength = AVAudioFrameCount(n)
            at += Int64(n)
            return n
        }

        func seek(to frame: Int64) -> Bool {
            at = min(max(0, frame), frames)
            return canSeek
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

    func test_playNextReplacesTheBufferedJoinAndJumpStartsTheChosenOccurrence() {
        let player = engine()
        player.play(["s1", "s2"], from: 0, context: .songs)
        _ = heard(player, 200)
        player.enqueue("s3", at: .next)
        let join = heard(player, 900)
        XCTAssertTrue(join.prefix(800).allSatisfy { $0 == 0.25 })
        XCTAssertTrue(join.suffix(100).allSatisfy { $0 == 0.75 })
        player.enqueue("s2", at: .end)
        player.pause()
        player.jump(to: .index(3), song: "s2")
        XCTAssertEqual(player.queue?.index, 3)
        XCTAssertTrue(heard(player, 50).allSatisfy { $0 == 0.5 })
    }

    /// A loop set on the PC: the song goes round between its two points sample for sample (a short fade at the cut),
    /// and the next song waits.
    func test_aLoopFromThePCGoesRoundAndTheNextSongWaits() {
        var looped = library
        looped.loops = ["s1": SongLoop(a: 1, b: 2)]
        let player = PlayerEngine(
            library: { [looped] in looped },
            file: { song in URL(filePath: "/made-up/\(song.id)") },
            open: { url in Tone(frames: url.lastPathComponent == "s1" ? 150_000 : 1_000, value: 0.25, ramp: true) },
            output: .offline)
        player.play(["s1", "s2"], from: 0, context: .album("A"))
        let out = heard(player, 200_000)
        let at = { (frame: Int) in 0.25 + Float(frame) / 2_097_152 }
        XCTAssertEqual(out[50_000], at(50_000), accuracy: 1e-6)
        XCTAssertEqual(out[95_999], 0, accuracy: 1e-6, "faded out at the loop's end")
        XCTAssertEqual(out[96_000], 0, accuracy: 1e-6, "faded in at its start")
        XCTAssertEqual(out[96_000 + 5_000], at(48_000 + 5_000), accuracy: 1e-6, "back to the loop's start")
        XCTAssertEqual(out[144_000 + 5_000], at(48_000 + 5_000), accuracy: 1e-6, "and round again")
        XCTAssertEqual(player.now?.song.id, "s1")
        XCTAssertEqual(player.now?.position ?? -1, Double(48_000 + 8_000) / 48_000, accuracy: 1e-6)
    }

    /// The lock screen counts on by itself; when the loop goes round it's told the new place, in the background too.
    func test_theLockScreenIsToldWhenALoopGoesRound() throws {
        var looped = library
        looped.loops = ["s1": SongLoop(a: 1, b: 2)]
        let player = PlayerEngine(
            library: { [looped] in looped },
            file: { song in URL(filePath: "/made-up/\(song.id)") },
            open: { _ in Tone(frames: 150_000, value: 0.25) },
            output: .offline)
        player.play(["s1"], from: 0, context: .album("A"))
        player.setBackground(true)
        _ = heard(player, 90_000)
        var told = try XCTUnwrap(player.lockTold)
        XCTAssertEqual(told.frame - told.clock, 0, "no jump yet: the lock screen's count is right")
        // Locked, String wakes as the loop goes round rather than at the next refill, seconds later.
        XCTAssertEqual(try XCTUnwrap(player.loopWakeIn), 6_000 / 48_000.0, accuracy: 1e-9)
        _ = heard(player, 30_000)
        told = try XCTUnwrap(player.lockTold)
        XCTAssertEqual(told.frame - told.clock, 48_000 - 96_000, "told the place after the jump back")
        XCTAssertGreaterThan(told.clock, 96_000)
        XCTAssertEqual(try XCTUnwrap(player.loopWakeIn), 24_000 / 48_000.0, accuracy: 1e-9)
        player.setBackground(false)
        XCTAssertNil(player.loopWakeIn, "in sight, the screen follows the music anyway")
    }

    func test_aLoopInFrames() {
        XCTAssertTrue(SongLoop(a: 1, b: 2).frames(rate: 48_000, of: 150_000)! == (48_000, 96_000))
        XCTAssertTrue(SongLoop(a: 2, b: nil).frames(rate: 48_000, of: 150_000)! == (96_000, 150_000))
        XCTAssertTrue(SongLoop(a: 2, b: nil).frames(rate: 48_000, of: 0)! == (96_000, nil), "length not known yet")
        XCTAssertTrue(SongLoop(a: 1, b: 9).frames(rate: 48_000, of: 150_000)! == (48_000, 150_000), "cut at the end")
        XCTAssertNil(SongLoop(a: 1, b: 1.5).frames(rate: 48_000, of: 150_000), "under a second")
        XCTAssertNil(SongLoop(a: 3, b: nil).frames(rate: 48_000, of: 150_000), "starts past the end")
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
        XCTAssertEqual(player.note, "Skipped \(library.songs[3].title): it isn't on this phone and your PC couldn't send it.")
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
                return sends ? .ready : .missing
            },
            output: .offline)
    }

    /// A song not yet on the phone plays once its whole file has come from the PC, from its first frame.
    func test_aSongNotOnThePhoneIsFetchedThenPlayed() async {
        let arrivals = Arrivals()
        let player = fetching(sends: true, arrivals: arrivals)
        player.play(["s4", "s1"], from: 0, context: .album("A"))
        XCTAssertEqual(player.fetching?.id, "s4")
        XCTAssertTrue(player.playing)
        XCTAssertFalse(player.soundOn)
        XCTAssertEqual(player.now?.playing, true, "Pause can still cancel the intent to play")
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
        XCTAssertEqual(player.note, "Skipped \(library.songs[3].title): it isn't on this phone and your PC couldn't send it.")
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
        XCTAssertEqual(reports.list, [
            Report(song: "s1", seconds: 0.5, counted: false, ended: true),
            Report(song: "s1", seconds: 0.5, counted: true, ended: true),
        ])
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

    /// The sample identifies both song and frame. Opening the audible file again reveals a schedule restart.
    private func rampPlayer(opened: @escaping (String) -> Void) -> PlayerEngine {
        let values: [String: Float] = ["s1": 0.125, "s2": 0.375, "s3": 0.625, "s4": 0.875]
        return PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { url in
                let id = url.lastPathComponent
                opened(id)
                return Tone(frames: 150_001, value: values[id]!, ramp: true)
            }, output: .offline)
    }

    private func assertRamp(
        _ samples: [Float], value: Float, from: Int, file: StaticString = #filePath, line: UInt = #line
    ) {
        let mismatch = samples.indices.first { samples[$0] != value + Float(from + $0) / 2_097_152 }
        XCTAssertNil(mismatch, "first incorrect sample in the rendered range", file: file, line: line)
    }

    func test_shuffleOnAndOffMidSongKeepTheDecoderAndTheExactFrames() {
        var opened: [String] = []
        let player = rampPlayer { opened.append($0) }
        player.play(["s1", "s2"], from: 1, context: .playlist("p"))
        assertRamp(heard(player, 1_001), value: 0.375, from: 0)
        player.toggleShuffle()
        XCTAssertEqual(opened, ["s2"])
        assertRamp(heard(player, 149_000), value: 0.375, from: 1_001)
        assertRamp(heard(player, 3_333), value: 0.125, from: 0)
        player.toggleShuffle()
        XCTAssertEqual(opened, ["s2", "s1"])
        assertRamp(heard(player, 146_668), value: 0.125, from: 3_333)
        assertRamp(heard(player, 99), value: 0.375, from: 0)
    }

    func test_shuffleInTheLastTwoSecondsReplacesAnAlreadyScheduledContinuation() {
        var opened: [String] = []
        let player = rampPlayer { opened.append($0) }
        player.play(["s1", "s2"], from: 1, context: .playlist("p"))
        assertRamp(heard(player, 100_003), value: 0.375, from: 0)
        XCTAssertEqual(opened, ["s2", "s3"])
        player.toggleShuffle()
        XCTAssertEqual(opened, ["s2", "s3", "s1"], "the remaining PCM survives even if the current file cannot reopen")
        assertRamp(heard(player, 49_998), value: 0.375, from: 100_003)
        assertRamp(heard(player, 2_000), value: 0.125, from: 0)
        XCTAssertEqual(player.queue?.context, .playlist("p"))
    }

    func test_repeatChangeKeepsAnAlreadyScheduledSuccessorThatStillMatches() {
        var opened: [String] = []
        let player = rampPlayer { opened.append($0) }
        player.play(["s1", "s2"], from: 0, context: .playlist("p"))
        _ = heard(player, 99_999)
        XCTAssertEqual(opened, ["s1", "s2"])
        player.cycleRepeat()
        XCTAssertEqual(opened, ["s1", "s2"])
        assertRamp(heard(player, 50_002), value: 0.125, from: 99_999)
        assertRamp(heard(player, 150_001), value: 0.375, from: 0)
        assertRamp(heard(player, 1), value: 0.125, from: 0)
    }

    func test_shuffleReplacesAWaitingDownloadWithoutReopeningTheAudibleFile() {
        var opened: [String] = []
        let player = PlayerEngine(
            library: { [library] in library },
            file: { $0.id == "s3" ? nil : URL(filePath: "/made-up/\($0.id)") },
            open: { url in
                let id = url.lastPathComponent
                opened.append(id)
                return Tone(frames: 150_001, value: id == "s2" ? 0.375 : 0.125, ramp: true)
            }, fetch: { _ in .missing }, output: .offline)
        player.play(["s1", "s2"], from: 1, context: .playlist("p"))
        _ = heard(player, 100_003)
        XCTAssertEqual(player.fetching?.id, "s3")
        player.toggleShuffle()
        XCTAssertNil(player.fetching)
        XCTAssertEqual(opened, ["s2", "s1"])
        assertRamp(heard(player, 49_998), value: 0.375, from: 100_003)
        assertRamp(heard(player, 1), value: 0.125, from: 0)
    }

    func test_pausedRepeatOneReplacesTheBufferedNextSongAndReplaysFromFrameZero() {
        let player = rampPlayer { _ in }
        player.play(["s1", "s2"], from: 0, context: .playlist("p"))
        _ = heard(player, 100_003)
        player.pause()
        player.cycleRepeat()
        player.cycleRepeat()
        XCTAssertFalse(player.soundOn)
        XCTAssertTrue(heard(player, 100).allSatisfy { $0 == 0 })
        player.resume()
        assertRamp(heard(player, 49_998), value: 0.125, from: 100_003)
        assertRamp(heard(player, 100_003), value: 0.125, from: 0)
        player.cycleRepeat()
        assertRamp(heard(player, 49_998), value: 0.125, from: 100_003)
        assertRamp(heard(player, 1), value: 0.375, from: 0)
    }

    func test_repeatAllWrapsATwoSongListSampleForSample() {
        let player = engine()
        player.cycleRepeat()
        XCTAssertEqual(player.repeatMode, .all)
        player.play(["s1", "s2"], from: 0, context: .playlist("p"))
        let out = heard(player, 10_001)
        XCTAssertNil(out.indices.first { out[$0] != ($0 % 2_500 < 1_000 ? 0.25 : 0.5) })
        XCTAssertEqual(player.queue?.songs, ["s1", "s2"])
        player.previous()
        XCTAssertEqual(heard(player, 1), [0.5])
    }

    func test_repeatOneCountsEachPlayAndNextAndPreviousStillMove() {
        let reports = Reports()
        let player = listening(reports)
        player.play(["s1", "s2"], from: 0, context: .playlist("p"))
        _ = heard(player, 12_000)
        player.cycleRepeat()
        player.cycleRepeat()
        XCTAssertEqual(player.repeatMode, .one)
        _ = heard(player, 3 * 48_000)
        let full = Report(song: "s1", seconds: 1, counted: true, ended: true)
        XCTAssertEqual(reports.list, [full, full, full])
        XCTAssertEqual(player.now?.position, 0.25)
        player.next()
        XCTAssertEqual(player.now?.song.id, "s2")
        XCTAssertEqual(reports.list.last, Report(song: "s1", seconds: 0.25, counted: false, ended: true))
        _ = heard(player, 24_000)
        player.previous()
        XCTAssertEqual(player.now?.song.id, "s1")
        XCTAssertEqual(reports.list.last, Report(song: "s2", seconds: 0.5, counted: false, ended: true))
        player.cycleRepeat()
        XCTAssertEqual(player.repeatMode, .off)
    }

    func test_collectionShuffleAndRepeatAreRememberedAcrossPlayerInstances() throws {
        let suite = "player-tests-\(UUID().uuidString)"
        let defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defer { defaults.removePersistentDomain(forName: suite) }
        @MainActor func makePlayer() -> PlayerEngine {
            PlayerEngine(
                library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
                open: { _ in Tone(frames: 150_001, value: 0.25) }, output: .offline, defaults: defaults)
        }
        let player = makePlayer()
        XCTAssertFalse(player.shuffled)
        XCTAssertEqual(player.repeatMode, .off)
        let ids = ["s1", "s2", "s3", "s4"]
        player.playShuffled(ids, context: .album("A"))
        XCTAssertEqual(player.queue?.songs.sorted(), ids)
        XCTAssertEqual(player.now?.song.id, player.queue?.songs.first)
        player.cycleRepeat()
        let restored = makePlayer()
        XCTAssertTrue(restored.shuffled)
        XCTAssertEqual(restored.repeatMode, .all)
        restored.play(ids, from: 2, context: .songs)
        XCTAssertEqual(restored.queue?.songs.first, "s3")
        XCTAssertEqual(restored.queue?.repeatMode, .all)
    }

    func test_aLateRefillRestartsAtTheFirstUnheardDecoderFrame() {
        let player = rampPlayer { _ in }
        player.play(["s1", "s2"], from: 0, context: .songs)
        let late = player.render(103_000, servicingRefills: false)
        XCTAssertEqual(late.floatChannelData![0][96_000], 0)
        assertRamp(heard(player, 54_001), value: 0.125, from: 96_000)
        assertRamp(heard(player, 100), value: 0.375, from: 0)
    }

    func test_backgroundReadAheadSurvivesSeveralSecondsAndPublishesPositionOnReturn() {
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 1_100_000, value: 0.25) }, output: .offline)
        player.play(["s1"], from: 0, context: .songs)
        player.setBackground(true)
        let last = player.now?.position
        let block = player.render(900_000, servicingRefills: false)
        XCTAssertEqual(block.floatChannelData![0][899_999], 0.25)
        _ = heard(player, 1)
        XCTAssertEqual(player.now?.position, last)
        player.setBackground(false)
        XCTAssertEqual(player.now?.position ?? -1, 900_001 / 48_000.0, accuracy: 1e-9)
    }

    func test_spectrumStartsWithBufferedAudioAndReleasesMeasurementsWhenHidden() {
        let date = Date(timeIntervalSince1970: 1_000)
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 1_100_000, value: 0) }, output: .offline, wallTime: { date })
        player.play(["s1"], from: 0, context: .songs)
        _ = heard(player, 12_300)
        XCTAssertEqual(player.measuredFrameCount, 0)
        player.wantsBands = true
        let batch = player.bands(ahead: 3)
        XCTAssertEqual(batch.frames, Array(repeating: [Float](repeating: 0, count: 64), count: 3))
        XCTAssertEqual(batch.start.timeIntervalSince(date), -300 / 48_000.0, accuracy: 1e-6)
        player.setBackground(true)
        XCTAssertEqual(player.measuredFrameCount, 0)
        XCTAssertTrue(player.bands(ahead: 1).frames.isEmpty)
        player.setBackground(false)
        XCTAssertEqual(player.bands(ahead: 1).frames.count, 1)
        player.pause()
        XCTAssertTrue(player.bands(ahead: 1).frames.isEmpty)
        player.wantsBands = false
        XCTAssertEqual(player.measuredFrameCount, 0)
    }

    func test_theSpectrumIsMeasuredOnlyWhileTheMusicIsHeard() {
        let date = Date(timeIntervalSince1970: 1_000)
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 1_100_000, value: 0) }, output: .offline, wallTime: { date })
        player.play(["s1"], from: 0, context: .songs)
        _ = heard(player, 12_300)
        player.pause()
        // Now Playing opened on a paused song: nothing is measured yet, nor after a seek while paused.
        player.wantsBands = true
        XCTAssertEqual(player.measuredFrameCount, 0)
        player.seek(to: 5)
        XCTAssertEqual(player.measuredFrameCount, 0)
        // Heard again: the music read ahead is measured at once.
        player.resume()
        XCTAssertGreaterThan(player.measuredFrameCount, 0)
        player.pause()
        XCTAssertEqual(player.measuredFrameCount, 0)
    }

    func test_allEmptySourcesStopWithinOneRefill() {
        var opens = 0
        let ids = library.songs.map(\.id)
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in
                opens += 1
                return Tone(frames: 0, value: 0)
            }, output: .offline)
        player.play(ids, from: 0, context: .songs)
        XCTAssertLessThanOrEqual(opens, 2 * ids.count + 1)
        XCTAssertFalse(player.playing)
        XCTAssertFalse(player.soundOn)
        XCTAssertEqual(player.note, "None of these songs could be played.")
    }

    func test_playPressedAgainAsksAPCThatWasAwayOnceMore() async {
        var requests: [String] = []
        // The PC being reachable and the song being on the phone are two things: it's here only once it's fetched.
        var reachable = false
        var saved = false
        let player = PlayerEngine(
            library: { [library] in library },
            file: { song in saved && song.id == "s1" ? URL(filePath: "/made-up/s1") : nil },
            open: { _ in Tone(frames: 150_001, value: 0.25) },
            fetch: { song in
                requests.append(song.id)
                guard reachable else { return .failed(.unreachable) }
                saved = true
                return .ready
            }, output: .offline)
        player.play(["s1"], from: 0, context: .playlist("p"))
        await player.settled()
        XCTAssertEqual(requests, ["s1"])
        XCTAssertEqual(player.note, PlaybackFetchResult.failed(.unreachable).pauseReason)
        reachable = true
        player.pause()
        player.resume()
        await player.settled()
        XCTAssertEqual(requests, ["s1", "s1"], "Play asks the PC again")
        XCTAssertEqual(heard(player, 1), [0.25])
        XCTAssertNil(player.note)
    }

    func test_sharedFetchFailureTriesOncePerListAndImmediatelyFindsLocalAudio() async {
        for failure: PlaybackFetchResult in [.noLogin, .failed(.unreachable), .failed(.couldNotSave)] {
            var requests: [String] = []
            let player = PlayerEngine(
                library: { [library] in library },
                file: { $0.id == "s3" ? URL(filePath: "/made-up/s3") : nil },
                open: { _ in Tone(frames: 150_001, value: 0.25) },
                fetch: { song in requests.append(song.id); return failure }, output: .offline)
            player.play(["s1", "s2", "s3"], from: 0, context: .playlist("p"))
            XCTAssertFalse(player.soundOn)
            await player.settled()
            XCTAssertEqual(requests, ["s1"])
            XCTAssertEqual(heard(player, 1), [0.25])
            XCTAssertEqual(player.now?.song.id, "s3")
            XCTAssertEqual(player.note, failure.pauseReason)
            player.play(["s2", "s3"], from: 0, context: .playlist("p"))
            await player.settled()
            XCTAssertEqual(requests, ["s1", "s2"])
        }
    }

    func test_fetchResultDistinguishesMissingMediaFromFailuresSharedByTheList() {
        XCTAssertEqual(PlaybackFetchResult(.failed(70, "")), .missing)
        XCTAssertEqual(PlaybackFetchResult(.unexpected(404)), .missing)
        XCTAssertNil(PlaybackFetchResult.missing.pauseReason)
        XCTAssertEqual(PlaybackFetchResult(.unexpected(403)), .failed(.refused))
        XCTAssertEqual(PlaybackFetchResult(.unreachable), .failed(.unreachable))
        XCTAssertEqual(PlaybackFetchResult(.couldNotSave), .failed(.couldNotSave))
        XCTAssertNotEqual(PlaybackFetchResult.noLogin.pauseReason, PlaybackFetchResult(.couldNotSave).pauseReason)
    }

    func test_anUnreachablePCWithNoLocalAudioStopsAndLeavesTheReason() async {
        var attempts = 0
        let player = PlayerEngine(
            library: { [library] in library }, file: { _ in nil },
            fetch: { _ in attempts += 1; return .failed(.unreachable) }, output: .offline)
        player.play(library.songs.map(\.id), from: 0, context: .songs)
        await player.settled()
        XCTAssertEqual(attempts, 1)
        XCTAssertFalse(player.playing)
        XCTAssertFalse(player.soundOn)
        XCTAssertEqual(player.note, NavidromeError.unreachable.words)
    }

    func test_outputRestsAtTheLastLocalBufferAndResumesAtTheFirstDownloadedFrame() async {
        var arrived = false
        let player = PlayerEngine(
            library: { [library] in library },
            file: { $0.id == "s1" || arrived ? URL(filePath: "/made-up/\($0.id)") : nil },
            open: { url in
                let first = url.lastPathComponent == "s1"
                return Tone(frames: first ? 1_000 : 150_001, value: first ? 0.25 : 0.5, ramp: true)
            }, fetch: { _ in arrived = true; return .ready }, output: .offline)
        player.play(["s1", "s2"], from: 0, context: .playlist("p"))
        XCTAssertTrue(player.soundOn)
        assertRamp(heard(player, 1_000), value: 0.25, from: 0)
        XCTAssertTrue(player.playing)
        XCTAssertFalse(player.soundOn)
        XCTAssertEqual(player.fetching?.id, "s2")
        XCTAssertTrue(heard(player, 2_400).allSatisfy { $0 == 0 })
        await player.settled()
        XCTAssertTrue(player.soundOn)
        assertRamp(heard(player, 100), value: 0.5, from: 0)
    }

    func test_oneMissingFileAllowsTheNextDownloadAndAUserPauseSurvivesArrival() async {
        var local: Set<String> = []
        var requests: [String] = []
        let player = PlayerEngine(
            library: { [library] in library },
            file: { local.contains($0.id) ? URL(filePath: "/made-up/\($0.id)") : nil },
            open: { _ in Tone(frames: 150_001, value: 0.5) },
            fetch: { song in
                requests.append(song.id)
                if song.id == "s1" { return .missing }
                local.insert(song.id)
                return .ready
            }, output: .offline)
        player.play(["s1", "s2"], from: 0, context: .songs)
        player.pause()
        await player.settled()
        XCTAssertEqual(requests, ["s1", "s2"])
        XCTAssertFalse(player.playing)
        XCTAssertFalse(player.soundOn)
        player.resume()
        XCTAssertEqual(heard(player, 1), [0.5])
        XCTAssertEqual(player.now?.song.id, "s2")
    }

    func test_failedSeekReopensAtZeroAndCreditsOnlyTheFramesReached() {
        var counted: [Bool] = []
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 150_001, value: 0.125, ramp: true, canSeek: false) },
            heard: { kind, _, ended in
                if ended, case .heard(_, _, _, _, let play) = kind { counted.append(play) }
            }, output: .offline)
        player.play(["s1", "s2"], from: 0, context: .songs)
        player.seek(to: 1)
        assertRamp(heard(player, 100), value: 0.125, from: 0)
        XCTAssertEqual(player.now?.position ?? -1, 100 / 48_000.0, accuracy: 1e-9)
        player.next()
        XCTAssertEqual(counted, [false])
    }

    func test_previousGoesBackOverBothMissingAndUndecodableSongs() {
        let player = engine(broken: true)
        player.play(["s1", "s4", "s2", "s3"], from: 0, context: .playlist("p"))
        _ = heard(player, 1_100)
        XCTAssertEqual(player.now?.song.id, "s3")
        player.previous()
        XCTAssertEqual(heard(player, 1), [0.25])
        XCTAssertEqual(player.now?.song.id, "s1")
    }

    func test_aLongPauseReportsEachIntervalAtItsOwnTimeAndCountsTheSongOnce() {
        var clock = Date(timeIntervalSince1970: 86_399)
        var starts: [Date] = []
        var seconds: [Double] = []
        var counts: [Bool] = []
        let player = PlayerEngine(
            library: { [library] in library }, file: { URL(filePath: "/made-up/\($0.id)") },
            open: { _ in Tone(frames: 150_001, value: 0.25) },
            heard: { kind, start, ended in
                if ended, case .heard(_, _, _, let duration, let counted) = kind {
                    starts.append(start)
                    seconds.append(duration)
                    counts.append(counted)
                }
            }, output: .offline, wallTime: { clock })
        player.play(["s1", "s2"], from: 0, context: .songs)
        player.seek(to: 0.6)
        _ = heard(player, 2_400)
        player.pause()
        clock = clock.addingTimeInterval(28_800)
        player.resume()
        _ = heard(player, 2_400)
        player.next()
        XCTAssertEqual(starts.count, 2)
        XCTAssertEqual(starts.first?.timeIntervalSince1970 ?? 0, 86_398.95, accuracy: 1e-6)
        XCTAssertEqual(starts.last?.timeIntervalSince1970 ?? 0, 115_198.95, accuracy: 1e-6)
        XCTAssertEqual(seconds, [0.05, 0.05])
        XCTAssertEqual(counts, [true, false])
    }
}
