@preconcurrency import AVFoundation
import MediaPlayer
import Observation
import UIKit
import Darwin

/// Something the player reads sound from: a song through String's decoder, or a made-up tone in the tests.
protocol SoundSource: AnyObject {
    /// The length in frames at 48 kHz (0 when unknown).
    var frames: Int64 { get }
    /// Fills `buffer` from where the song is; returns the frames read, 0 at the end.
    func read(into buffer: AVAudioPCMBuffer) -> Int
    func seek(to frame: Int64) -> Bool
}

extension SongDecoder: SoundSource {}

/// The phone's player: one AVAudioEngine with one player node at 48 kHz stereo, with the
/// next song's first buffers scheduled right after the current one's last, so songs join sample for sample. A song
/// that won't open or isn't on the phone is skipped with a quiet note. What is heard of each song is reported for
/// String's Stats.
@MainActor
@Observable
final class PlayerEngine {
    /// Where the sound goes: the phone's speaker or headphones, or nowhere (rendered by the tests).
    enum Output {
        case device
        case offline
    }

    /// Each traversal of a song has its own number, including another turn through the same queue place.
    private struct Play {
        let number: Int
        var queue: PlayQueue
        var skippedBefore: [String] = []
    }

    private var current: Play?
    var queue: PlayQueue? { current?.queue }
    private(set) var shuffled: Bool
    private(set) var repeatMode: PlayQueue.Repeat
    private let defaults: UserDefaults?
    private(set) var playing = false {
        didSet { if playing != oldValue { refreshSpectrum() } }
    }
    /// A quiet sentence about the last song skipped, or nil.
    private(set) var note: String?
    /// The song playing and how far in, kept up to date as it plays.
    private(set) var now: NowPlaying?
    /// A song coming from the PC before it can play.
    private(set) var fetching: Song?
    /// The phone's sound is running: only while something plays, so a paused String lets iOS put it to sleep.
    private(set) var soundOn = false {
        didSet { if soundOn != oldValue { refreshSpectrum() } }
    }

    /// Waits for the song coming from the PC (the tests).
    func settled() async {
        while let task = fetchTask { await task.value }
    }

    private let library: @MainActor () -> Library
    private let file: @MainActor (Song) -> URL?
    private let open: @MainActor (URL) throws -> SoundSource
    /// Brings a song not yet on the phone from the PC, whole; nil plays only what's here (the mockups, some tests).
    private let fetch: (@MainActor (Song) async -> PlaybackFetchResult)?
    @ObservationIgnored private var fetchTask: Task<Void, Never>?
    /// Songs the PC didn't send since the last list started: skipped, not asked for again.
    @ObservationIgnored private var unsent: Set<String> = []
    @ObservationIgnored private var fetchPause: String?
    @ObservationIgnored private var unreadable: Set<String> = []
    private let wallTime: @MainActor () -> Date
    private let output: Output
    @ObservationIgnored private var background = false
    @ObservationIgnored private var setIOPreference = false
    @ObservationIgnored private var spectrum: PlaybackSpectrum?
    /// The lock screen's picture, and the album it belongs to.
    @ObservationIgnored private var artwork: (album: String, picture: MPMediaItemArtwork)?
    var measuredFrameCount: Int { spectrum?.measurements.count ?? 0 }
    /// While true, read-ahead also measures the bands while Now Playing is in the foreground.
    var wantsBands = false {
        didSet { if wantsBands != oldValue { refreshSpectrum() } }
    }
    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    @ObservationIgnored private var schedule = Schedule()
    /// The node already owns these buffers. Keep a reference until heard so an edited join can reuse the exact PCM.
    @ObservationIgnored private var audio: [(at: Int64, buffer: AVAudioPCMBuffer)] = []
    /// Queue cursors for the audible play and any successors already on the node.
    @ObservationIgnored private var buffered: [Play] = []
    @ObservationIgnored private var playNumber = 0
    @ObservationIgnored private var feeding: (play: Play, source: SoundSource, at: Int64)?
    /// The next song to open, retained while its file comes from the PC.
    @ObservationIgnored private var pending: Play?
    @ObservationIgnored private var skippedBefore: [String] = []
    @ObservationIgnored private var feedFrom: Int64 = 0
    /// No more songs to read: the list ended.
    @ObservationIgnored private var dry = false
    /// A loop just jumped back: the next piece fades in.
    @ObservationIgnored private var fadeIn = false
    /// Frames heard since the node last started (offline output only; the device reads the node's clock).
    @ObservationIgnored private var heard: Int64 = 0
    /// The device's last reading of the node's clock.
    @ObservationIgnored private var lastPlayed: Int64 = 0
    @ObservationIgnored private var timer: Timer?
    /// A call paused the song: it plays on after the call only then.
    @ObservationIgnored private var pausedByCall = false
    /// What the lock screen was last told: the song and whether it played.
    @ObservationIgnored private var shown: (id: String, playing: Bool)?
    /// The song frame the lock screen was last told, and the clock then: it counts on by itself from there, so a jump
    /// it wasn't told about (a loop going round) is seen as the song drifting from that count.
    @ObservationIgnored private(set) var lockTold: (clock: Int64, frame: Int64)?
    /// Locked, with a loop on: how long until it goes round, when String wakes to tell the lock screen.
    @ObservationIgnored private(set) var loopWakeIn: TimeInterval?
    @ObservationIgnored private var loopWake: Timer?
    @ObservationIgnored private var watchers: [any NSObjectProtocol] = []

    static let rate = SongDecoder.rate
    /// How far ahead the player is kept, and the size of each buffer.
    private var ahead: Int64 { background ? 960_000 : 96_000 }
    private var refillInterval: TimeInterval { background ? 4 : 0.25 }
    private static let piece: AVAudioFrameCount = 12_000

    /// Says what was heard, for String's Stats on the PC: the play, when it started, and whether it has ended.
    private let report: (@MainActor (Change.Kind, Date, Bool) -> Void)?
    /// The play being heard: its number and song, when it started, the frames heard (pauses and jumps left
    /// out), the frames at the last report, and whether it counts as a play by String's rule.
    private struct Hearing {
        let number: Int
        let song: Song
        var started: Date
        var frames: Int64 = 0
        var reported: Int64 = 0
        var counted = false
        var countedEarlier = false
    }
    @ObservationIgnored private var hearing: Hearing?
    /// How far `played` has been counted into the plays.
    @ObservationIgnored private var tallied: Int64 = 0
    /// A play is reported as it goes every ten seconds heard, so a phone that stops mid-song keeps most of it.
    private static let reportEvery: Int64 = 480_000

    init(
        library: @escaping @MainActor () -> Library, file: @escaping @MainActor (Song) -> URL?,
        open: @escaping @MainActor (URL) throws -> SoundSource = { try SongDecoder(url: $0) },
        fetch: (@MainActor (Song) async -> PlaybackFetchResult)? = nil,
        heard: (@MainActor (Change.Kind, Date, Bool) -> Void)? = nil, output: Output = .device,
        defaults: UserDefaults? = nil, wallTime: @escaping @MainActor () -> Date = { Date() }
    ) {
        let settings = defaults ?? (output == .device ? UserDefaults.standard : nil)
        self.defaults = settings
        shuffled = settings?.bool(forKey: "player.shuffle") ?? false
        repeatMode = PlayQueue.Repeat(rawValue: settings?.string(forKey: "player.repeat") ?? "") ?? .off
        self.library = library
        self.file = file
        self.open = open
        self.fetch = fetch
        report = heard
        self.output = output
        self.wallTime = wallTime
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: SongDecoder.format)
        if output == .offline {
            try? engine.enableManualRenderingMode(.offline, format: SongDecoder.format, maximumFrameCount: 4_096)
            try? engine.start()
        } else {
            listen()
        }
    }

    convenience init(
        library: @escaping @MainActor () -> Library, file: @escaping @MainActor (Song) -> URL?,
        fetch: @escaping @MainActor (Song) async -> Bool,
        heard: (@MainActor (Change.Kind, Date, Bool) -> Void)? = nil
    ) {
        self.init(library: library, file: file, fetch: { song -> PlaybackFetchResult in
            await fetch(song) ? .ready : .unavailable
        }, heard: heard)
    }

    /// Hears iOS's calls, route changes and the engine's own restarts, and answers the lock screen, Control Center
    /// and headphone buttons.
    private func listen() {
        let center = NotificationCenter.default
        let session = AVAudioSession.sharedInstance()
        watchers.append(
            center.addObserver(forName: AVAudioSession.interruptionNotification, object: session, queue: .main) {
                [weak self] note in
                guard let event = SessionEvents.interruption(from: note) else {
                    return
                }
                MainActor.assumeIsolated {
                    self?.interrupted(event)
                }
            })
        watchers.append(
            center.addObserver(forName: AVAudioSession.routeChangeNotification, object: session, queue: .main) {
                [weak self] note in
                let reason = SessionEvents.routeChange(from: note)
                MainActor.assumeIsolated {
                    if SessionEvents.routeChange(reason) == .pause {
                        self?.pause()
                    }
                }
            })
        // A new output (headphones in, a speaker gone) stops the engine: start again where the song was.
        watchers.append(
            center.addObserver(forName: .AVAudioEngineConfigurationChange, object: engine, queue: .main) {
                [weak self] _ in
                MainActor.assumeIsolated {
                    self?.resumeAfterChange()
                }
            })
        background = UIApplication.shared.applicationState == .background
        for (notification, value) in [(UIApplication.didEnterBackgroundNotification, true),
                                      (UIApplication.willEnterForegroundNotification, false)] {
            watchers.append(center.addObserver(forName: notification, object: nil, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.setBackground(value) }
            })
        }
        let remote = MPRemoteCommandCenter.shared()
        // A drag on the lock screen's time bar sends a place: only that number goes on to the player, not iOS's event.
        let commands: [(MPRemoteCommand, @MainActor @Sendable (PlayerEngine, Double?) -> Void)] = [
            (remote.playCommand, { player, _ in player.resume() }),
            (remote.pauseCommand, { player, _ in player.pause() }),
            (remote.togglePlayPauseCommand, { player, _ in player.toggle() }),
            (remote.nextTrackCommand, { player, _ in player.next() }),
            (remote.previousTrackCommand, { player, _ in player.previous() }),
            (remote.changePlaybackPositionCommand, { player, at in
                if let at {
                    player.seek(to: at)
                }
            }),
        ]
        for (command, action) in commands {
            command.isEnabled = true
            command.addTarget { @Sendable [weak self] event in
                let at = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime
                Task { @MainActor [weak self] in
                    if let self {
                        action(self, at)
                    }
                }
                return .success
            }
        }
    }

    private func interrupted(_ event: SessionEvents.Interruption) {
        switch SessionEvents.interruption(event, playing: playing, pausedByIt: pausedByCall) {
        case .pause:
            pause()
            pausedByCall = true
        case .resume:
            pausedByCall = false
            resume()
        case .nothing:
            if case .ended = event {
                pausedByCall = false
            }
        }
    }

    private func resumeAfterChange() {
        if playing && soundOn {
            follow()
            endInterval()
            restartHere()
        }
    }

    /// Reads the song again from where it was heard: after iOS stopped the engine, nothing scheduled survives.
    private func restartHere() {
        let clock = played
        follow(at: clock)
        guard let current else { return }
        restart(current, frame: schedule.position(at: clock)?.frame ?? feedFrom)
    }

    func pause() {
        if playing {
            toggle()
        }
    }

    func resume() {
        if !playing {
            toggle()
        }
    }

    /// Plays `songs` from the song at `from`.
    func play(_ songs: [String], from: Int, context: PlayQueue.Context) {
        guard !songs.isEmpty else { return }
        note = nil
        unsent = []
        fetchPause = nil
        unreadable = []
        playing = true
        let queue = PlayQueue(songs: songs, from: from, context: context, shuffled: shuffled, repeatMode: repeatMode)
        restart(newPlay(queue), frame: 0)
    }

    /// The list's Shuffle button starts at a random entry, including when shuffle was already on.
    func playShuffled(_ songs: [String], context: PlayQueue.Context) {
        guard let from = songs.indices.randomElement() else { return }
        shuffled = true
        defaults?.set(true, forKey: "player.shuffle")
        play(songs, from: from, context: context)
    }

    func toggleShuffle() {
        shuffled.toggle()
        defaults?.set(shuffled, forKey: "player.shuffle")
        applyModes()
    }

    func cycleRepeat() {
        repeatMode = repeatMode.next
        defaults?.set(repeatMode.rawValue, forKey: "player.repeat")
        applyModes()
    }

    func enqueue(_ id: String, at placement: PlayQueue.Placement) {
        guard queue != nil else {
            play([id], from: 0, context: .songs)
            return
        }
        editQueue { $0.insert(id, at: placement) }
    }

    func jump(to destination: PlayQueue.Destination, song: String) {
        follow()
        guard var queue, queue.jump(to: destination, song: song, in: library()) else { return }
        playing = true
        fetchPause = nil
        unsent.remove(song)
        restart(newPlay(queue), frame: 0)
    }

    private func applyModes() {
        editQueue { queue in
            queue.setShuffle(shuffled)
            queue.repeatMode = repeatMode
        }
    }

    /// Keep every buffer whose song still agrees with the new order. The node can only discard its whole schedule.
    private func editQueue(_ edit: (inout PlayQueue) -> Void) {
        let clock = played
        follow(at: clock)
        guard let current else { return }
        var updated = current
        edit(&updated.queue)
        var cursor = updated.queue
        let lib = library()
        if clock >= schedule.end, !buffered.isEmpty {
            self.current = updated
            if !playing && dry { return }
            // The clock can pass the last buffer if the reader stalled or the successor is still downloading.
            if let feeding, feeding.play.number == updated.number {
                restart(updated, frame: feeding.at)
            } else if cursor.next(in: lib) {
                restart(newPlay(cursor), frame: 0)
            } else {
                cancelFetch()
                pending = nil
                dry = true
                tick()
            }
            return
        }
        var revised = buffered.isEmpty ? [] : [updated]
        for var play in buffered.dropFirst() {
            guard matchesScheduled(play, after: &cursor, in: lib) else {
                // Freeze the device clock before taking the frame to resume. A join may have passed during planning.
                let clock = pauseClock()
                follow(at: clock)
                if var audible = self.current {
                    edit(&audible.queue)
                    restart(audible, frame: schedule.position(at: clock)?.frame ?? feedFrom, reuseFrom: clock)
                }
                return
            }
            play.queue = cursor
            revised.append(play)
        }
        self.current = updated
        buffered = revised
        pending = revised.isEmpty ? updated : nil
        skippedBefore = []
        dry = false
        topUp()
        if playing && !soundOn && schedule.end > played { play() }
        follow()
    }

    /// A file skipped on the way to this buffered play has no sound on the node to replace.
    private func matchesScheduled(_ play: Play, after cursor: inout PlayQueue, in lib: Library) -> Bool {
        guard cursor.next(in: lib) else { return false }
        for _ in play.skippedBefore {
            if cursor.current == play.queue.current { break }
            guard let id = cursor.current, play.skippedBefore.contains(id), cursor.next(in: lib, userSkip: true)
            else { return false }
        }
        return cursor.current == play.queue.current
    }

    private func newPlay(_ queue: PlayQueue) -> Play {
        playNumber += 1
        return Play(number: playNumber, queue: queue)
    }

    func toggle() {
        guard let current else { return }
        playing.toggle()
        if playing {
            if dry && feeding == nil && played >= schedule.end {
                // Play pressed again (here, on the lock screen) tries the PC again: it may be back. Songs it said it
                // doesn't have stay skipped.
                fetchPause = nil
                note = nil
                restart(newPlay(current.queue), frame: 0)
                return
            }
            if fetching != nil && played >= schedule.end {
                follow()
                return
            }
            if output == .device && !engine.isRunning {
                restartHere()
                return
            }
            play()
        } else {
            follow(at: pauseClock())
            endInterval()
            rest()
        }
        follow()
    }

    func next() {
        follow()
        guard var queue, queue.next(in: library(), userSkip: true) else { return }
        restart(newPlay(queue), frame: 0)
    }

    func previous() {
        let clock = played
        follow(at: clock)
        guard let current else { return }
        var queue = current.queue
        let position = Double(schedule.position(at: clock)?.frame ?? feedFrom) / Self.rate
        let lib = library()
        let back = queue.previous(at: position) { id in
            guard !unreadable.contains(id), let song = lib.song(id) else { return false }
            return file(song) != nil
        }
        restart(back == .previous ? newPlay(queue) : current, frame: 0)
    }

    /// Moves to `seconds` into the song playing.
    func seek(to seconds: Double) {
        follow()
        guard let current else { return }
        restart(current, frame: Int64(max(0, seconds) * Self.rate))
    }

    /// Renders `frames` frames as the speaker would hear them (offline output only, for the tests).
    func render(_ frames: Int, servicingRefills: Bool = true) -> AVAudioPCMBuffer {
        let format = SongDecoder.format
        let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
        let slice = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: engine.manualRenderingMaximumFrameCount)!
        var done = 0
        while done < frames {
            if servicingRefills { tick() }
            let n = min(frames - done, Int(engine.manualRenderingMaximumFrameCount))
            _ = try? engine.renderOffline(AVAudioFrameCount(n), to: slice)
            for channel in 0..<2 {
                (out.floatChannelData![channel] + done).update(from: slice.floatChannelData![channel], count: n)
            }
            if playing && soundOn {
                heard += Int64(n)
            }
            done += n
        }
        out.frameLength = AVAudioFrameCount(frames)
        if servicingRefills { tick() }
        return out
    }

    /// A seek or schedule rebuild retains the audible play's number. A skip or a fresh list ends its report.
    private func restart(_ play: Play, frame: Int64, reuseFrom clock: Int64? = nil) {
        tally(to: pauseClock())
        if hearing?.number != play.number {
            endHearing()
        }
        let tail = clock.map { remainingBuffers(of: play.number, from: $0) } ?? []
        let reader = feeding
        node.stop()
        resetTimeline()
        buffered = []
        skippedBefore = []
        current = play
        feeding = nil
        pending = play
        feedFrom = frame
        dry = false
        if !tail.isEmpty {
            buffered = [play]
            pending = nil
            feedFrom = 0
            if let reader, reader.play.number == play.number {
                feeding = (play, reader.source, reader.at)
            }
            for piece in tail {
                enqueue(piece.buffer, play: play.number, from: piece.from)
            }
            // The engine is already running. Resume the current song before opening its new successor.
            if playing { node.play() }
        }
        topUp()
        shown = nil
        if playing && tail.isEmpty {
            self.play()
        }
        follow()
    }

    /// Only the buffer under the playhead needs copying. Every later buffer of this play can be scheduled as-is. Each
    /// comes with the song frame it starts at (a loop's jump makes them run on from another place).
    private func remainingBuffers(of play: Int, from clock: Int64) -> [(buffer: AVAudioPCMBuffer, from: Int64)] {
        var tail: [(buffer: AVAudioPCMBuffer, from: Int64)] = []
        for (at, buffer) in audio {
            let end = at + Int64(buffer.frameLength)
            if end <= clock { continue }
            guard schedule.position(at: at)?.play == play else { break }
            if clock <= at {
                tail.append((buffer, schedule.position(at: at)?.frame ?? 0))
            } else {
                let length = AVAudioFrameCount(end - clock)
                let rest = AVAudioPCMBuffer(pcmFormat: buffer.format, frameCapacity: length)!
                for channel in 0..<Int(buffer.format.channelCount) {
                    rest.floatChannelData![channel].update(
                        from: buffer.floatChannelData![channel] + Int(clock - at), count: Int(length))
                }
                rest.frameLength = length
                tail.append((rest, schedule.position(at: clock)?.frame ?? 0))
            }
        }
        return tail
    }

    private func enqueue(_ buffer: AVAudioPCMBuffer, play: Int, from: Int64) {
        let at = schedule.end
        node.scheduleBuffer(buffer, at: AVAudioTime(sampleTime: at, atRate: Self.rate))
        audio.append((at, buffer))
        measure(buffer, at: at)
        schedule.add(play: play, from: from, frames: Int(buffer.frameLength))
    }

    /// The bands are measured only while someone can see the ring and hear the music: Now Playing in view, String
    /// in the foreground, playing with the sound on. Paused, waiting for a song or hidden, nothing is measured; when
    /// the music is heard again, what's read ahead is measured at once.
    private func refreshSpectrum() {
        let wanted = wantsBands && !background && playing && soundOn
        guard wanted != (spectrum != nil) else { return }
        spectrum = wanted ? PlaybackSpectrum() : nil
        if spectrum != nil {
            for (at, buffer) in audio { measure(buffer, at: at) }
        }
    }

    private func measure(_ buffer: AVAudioPCMBuffer, at frame: Int64) {
        guard let spectrum, let channels = buffer.floatChannelData else { return }
        let n = Int(buffer.frameLength)
        spectrum.feed(
            left: UnsafeBufferPointer(start: channels[0], count: n),
            right: UnsafeBufferPointer(start: channels[1], count: n), at: frame)
    }

    private var presentationDelay: TimeInterval {
        output == .device ? node.outputPresentationLatency : 0
    }

    /// Date is the estimated presentation time of the first interval. Later measurements are 1/24 s apart.
    /// A caller may receive fewer than requested at the end of the measured audio.
    func bands(ahead count: Int) -> (start: Date, frames: [[Float]]) {
        let date = wallTime()
        guard count > 0, let spectrum, playing, soundOn else { return (date, []) }
        var frame = played
        var at = date
        if output == .device, let render = node.lastRenderTime, render.isHostTimeValid,
            let time = node.playerTime(forNodeTime: render) {
            frame = time.sampleTime
            let offset = AVAudioTime.seconds(forHostTime: render.hostTime)
                - AVAudioTime.seconds(forHostTime: mach_absolute_time())
            at = date.addingTimeInterval(offset + presentationDelay)
        }
        let audible = frame + Int64(date.timeIntervalSince(at) * Self.rate)
        guard audible < schedule.end else { return (date, []) }
        let measured = spectrum.read(at: max(0, audible), count: count)
        return (at.addingTimeInterval(Double(measured.at - frame) / Self.rate), measured.frames)
    }

    /// Starts the node, once the sound can start; when it can't, the player stays paused and says so.
    private func play() {
        guard played < schedule.end else {
            restWhenDrained()
            return
        }
        guard startOutput() else {
            playing = false
            note = "The phone couldn't start the sound. Try again in a moment."
            return
        }
        node.play()
        restWhenDrained()
    }

    func setBackground(_ value: Bool) {
        guard background != value else { return }
        background = value
        refreshSpectrum()
        if soundOn && output == .device { installTimer() }
        if playing && soundOn { tick() } else { follow() }
    }

    private func tick() {
        topUp()
        follow()
        schedule.forget(before: played - ahead)
        restWhenDrained()
    }

    private func restWhenDrained() {
        guard playing, dry || fetching != nil else { return }
        let remaining = schedule.end - played
        if remaining > 0 {
            // In the background the regular wake can be several seconds after the last audible frame.
            if let timer {
                let end = Date(timeIntervalSinceNow: Double(remaining) / Self.rate)
                if end < timer.fireDate {
                    timer.tolerance = 0
                    timer.fireDate = end
                }
            }
            return
        }
        follow(at: pauseClock())
        if dry {
            playing = false
            endHearing()
        } else {
            endInterval()
        }
        rest()
        follow()
    }

    /// A refill delayed beyond its last sample must start a fresh node timeline at the decoder's next frame.
    /// The cursor, decoder and pending fetch survive. Silence on the old clock is never credited to a song.
    private func recoverClockIfLate() -> Bool {
        guard playing, soundOn, schedule.end > 0, played > schedule.end else { return false }
        follow(at: pauseClock())
        endInterval()
        node.stop()
        resetTimeline()
        return true
    }

    private func resetTimeline() {
        schedule = Schedule()
        audio = []
        heard = 0
        lastPlayed = 0
        tallied = 0
        spectrum?.reset()
    }

    /// Counts what was heard since the last look into the plays, song by song: a new song ends the play before it.
    private func tally(to: Int64) {
        guard to > tallied else {
            return
        }
        var started = wallTime().addingTimeInterval(-Double(to - tallied) / Self.rate)
        for piece in schedule.heard(from: tallied, to: to) {
            hear(number: piece.play, started: started, frames: piece.frames, reached: piece.reached)
            started.addTimeInterval(Double(piece.frames) / Self.rate)
        }
        tallied = to
    }

    private func hear(number: Int, started: Date, frames: Int64, reached: Int64) {
        if let hearing, hearing.number != number {
            endHearing()
        }
        if hearing == nil {
            guard let id = buffered.first(where: { $0.number == number })?.queue.current,
                let song = library().song(id)
            else {
                return
            }
            hearing = Hearing(number: number, song: song, started: started)
        }
        guard var hearing else {
            return
        }
        if hearing.frames == 0 { hearing.started = started }
        hearing.frames += frames
        // String's rule: a play counts once the song is past half its length, or 30 seconds.
        let half = hearing.song.duration > 0 ? hearing.song.duration / 2 : 30
        if Double(reached) / Self.rate > min(30, half) {
            hearing.counted = true
        }
        let due = hearing.frames - hearing.reported >= Self.reportEvery
        if due {
            hearing.reported = hearing.frames
        }
        self.hearing = hearing
        if due {
            say(hearing, ended: false)
        }
    }

    private func say(_ hearing: Hearing, ended: Bool) {
        let song = hearing.song
        report?(
            .heard(
                song: song.id, title: song.title, artist: song.artist, seconds: Double(hearing.frames) / Self.rate,
                counted: hearing.counted && !hearing.countedEarlier),
            hearing.started, ended)
    }

    /// ChangeLog can represent a continuous interval with one start date. Close it before a pause, carrying the
    /// count across to the next interval so a single traversal can increment the PC play count only once.
    private func endInterval() {
        guard var interval = hearing, interval.frames > 0 else { return }
        say(interval, ended: true)
        interval.countedEarlier = interval.countedEarlier || interval.counted
        interval.frames = 0
        interval.reported = 0
        hearing = interval
    }

    /// The play ends: the song changed, the list ended or a new one started.
    private func endHearing() {
        if let hearing, hearing.frames > 0 {
            say(hearing, ended: true)
        }
        hearing = nil
    }

    /// Frames played since the node started.
    private var played: Int64 {
        switch output {
        case .offline:
            return heard
        case .device:
            // A paused node, or an engine iOS stopped (a call), has no time: the last one heard holds.
            if let time = node.lastRenderTime, let at = node.playerTime(forNodeTime: time) {
                lastPlayed = max(0, at.sampleTime)
            }
            return lastPlayed
        }
    }

    private func pauseClock() -> Int64 {
        let before = played
        if node.isPlaying { node.pause() }
        return max(before, played)
    }

    private func topUp() {
        guard let current, !dry, schedule.end - played < ahead else { return }
        let lib = library()
        var rebased = false
        let limit = lib.songs.count + current.queue.songs.count
        var skipped = 0
        while !dry, schedule.end - played < ahead {
            if feeding == nil {
                if pending == nil, var cursor = buffered.last?.queue, cursor.next(in: lib) {
                    pending = newPlay(cursor)
                }
                if fetching != nil, fetching?.id != pending?.queue.current {
                    cancelFetch()
                }
                guard let candidate = pending else {
                    dry = true
                    break
                }
                if let id = candidate.queue.current, let song = lib.song(id), let source = source(for: song) {
                    feeding = (candidate, source, feedFrom)
                    pending = nil
                } else if fetching != nil {
                    break
                } else {
                    skip(candidate, in: lib)
                    skipped += 1
                }
            }

            if let (play, source, at) = feeding {
                let buffer = AVAudioPCMBuffer(pcmFormat: SongDecoder.format, frameCapacity: Self.piece)!
                var n = source.read(into: buffer)
                // A loop set on the PC: at its end (or the song's, for one running to the end) the song goes back to
                // the loop's start, right here where it's read, so the jump is as gapless as a hand-over.
                let span = play.queue.current.flatMap { lib.loop($0) }?.frames(rate: Self.rate, of: source.frames)
                var back = false
                if let span {
                    if let end = span.b, at + Int64(n) >= end {
                        n = Int(max(0, end - at))
                        buffer.frameLength = AVAudioFrameCount(n)
                        back = true
                    } else if n < Int(Self.piece) {
                        back = true
                    }
                }
                // Nothing read where reading started: the loop can't go round, so the song ends as any would.
                let stuck = n == 0 && at == (span?.a ?? at)
                if n > 0 {
                    if recoverClockIfLate() { rebased = true }
                    if buffered.last?.number != play.number {
                        var entry = play
                        entry.skippedBefore = skippedBefore
                        buffered.append(entry)
                        skippedBefore = []
                    }
                    if fadeIn {
                        Self.fade(buffer, out: false)
                        fadeIn = false
                    }
                    if back {
                        Self.fade(buffer, out: true)
                    }
                    enqueue(buffer, play: play.number, from: at)
                    feeding = (play, source, at + Int64(n))
                    skipped = 0
                } else if !back || stuck, buffered.last?.number != play.number {
                    // An empty or unreadable stream must not repeat forever without scheduling a frame.
                    if at == 0, let id = play.queue.current { unreadable.insert(id) }
                    skip(play, in: lib)
                    skipped += 1
                }
                if back, !stuck, let span, source.seek(to: span.a) {
                    feeding = (play, source, span.a)
                    fadeIn = true
                } else if back || n < Int(Self.piece) {
                    feeding = nil
                    feedFrom = 0
                }
            }
            if skipped > limit {
                let why = unreadable.isEmpty ? "None of these songs are on this phone yet." : "None of these songs could be played."
                note = fetchPause ?? why
                dry = true
            }
        }
        if rebased { node.play() }
    }

    /// A short fade where a loop jumps (20 ms each side, the PC's 40 ms dip), so the cut doesn't click: out over a
    /// buffer's last frames, or in over its first.
    static func fade(_ buffer: AVAudioPCMBuffer, out: Bool, frames: Int = 960) {
        guard let channels = buffer.floatChannelData else { return }
        let n = Int(buffer.frameLength)
        let span = min(frames, n)
        guard span > 0 else { return }
        for c in 0..<Int(buffer.format.channelCount) {
            let samples = channels[c]
            for i in 0..<span {
                let gain = Float(i) / Float(span)
                samples[out ? n - 1 - i : i] *= gain
            }
        }
    }

    private func skip(_ play: Play, in library: Library) {
        var cursor = play.queue
        if let id = cursor.current { skippedBefore.append(id) }
        pending = cursor.next(in: library, userSkip: true) ? newPlay(cursor) : nil
        feedFrom = 0
        dry = pending == nil
    }

    private func cancelFetch() {
        fetchTask?.cancel()
        fetchTask = nil
        fetching = nil
    }

    private func skippedNote(_ song: Song) -> String {
        "Skipped \(song.title): it isn't on this phone and your PC couldn't send it."
    }

    /// Wait for a missing file if the PC can supply it. Files that cannot be supplied or opened are skipped.
    private func source(for song: Song) -> SoundSource? {
        guard let url = file(song) else {
            if let fetchPause {
                note = fetchPause
            } else if fetch != nil, song.navidrome != nil, !unsent.contains(song.id) {
                if fetching?.id != song.id { startFetch(song) }
            } else {
                note = skippedNote(song)
            }
            return nil
        }
        guard var source = try? open(url) else {
            unreadable.insert(song.id)
            note = "Couldn't play \(song.title), so it was skipped."
            return nil
        }
        if source.frames > 0 { feedFrom = min(feedFrom, source.frames) }
        if feedFrom > 0, !source.seek(to: feedFrom) {
            // A failed seek may have moved the decoder. Only a newly opened stream confirms frame zero.
            feedFrom = 0
            guard let fresh = try? open(url) else {
                unreadable.insert(song.id)
                note = "Couldn't play \(song.title), so it was skipped."
                return nil
            }
            source = fresh
            note = "Couldn't seek in \(song.title). Playing from the start."
        }
        unreadable.remove(song.id)
        return source
    }

    private func startFetch(_ song: Song) {
        guard let fetch else {
            return
        }
        fetchTask?.cancel()
        fetching = song
        fetchTask = Task { [weak self] in
            guard !Task.isCancelled else { return }
            let result = await fetch(song)
            guard !Task.isCancelled, let self, self.fetching?.id == song.id else {
                return
            }
            self.arrived(song, result: result)
        }
    }

    /// The song asked for came (or didn't): reading goes on from it. When nothing was left to play meanwhile, it
    /// starts afresh there, so its first frame is the first heard.
    private func arrived(_ song: Song, result: PlaybackFetchResult) {
        fetching = nil
        fetchTask = nil
        if let reason = result.pauseReason {
            fetchPause = result == .unavailable ? skippedNote(song) : reason
            note = fetchPause
        } else if result == .missing || file(song) == nil {
            unsent.insert(song.id)
        }
        guard let pending, pending.queue.current == song.id else { return }
        if feeding == nil && played >= schedule.end {
            restart(pending, frame: feedFrom)
        } else {
            topUp()
            follow()
        }
    }

    /// Moves the queue to the song now heard and refreshes `now`.
    private func follow() {
        follow(at: played)
    }

    private func follow(at clock: Int64) {
        tally(to: clock)
        let keepFrom = background ? clock : clock - Int64(Self.rate * (presentationDelay + 0.05))
        audio.removeAll { $0.at + Int64($0.buffer.frameLength) <= keepFrom }
        spectrum?.discard(before: keepFrom)
        let at = schedule.position(at: clock)
        if let at, at.play != current?.number,
            let index = buffered.firstIndex(where: { $0.number == at.play }) {
            if hearing?.number != at.play { endHearing() }
            current = buffered[index]
            buffered.removeFirst(index)
            // Another occurrence of the same song resets the lock-screen time as well.
            shown = nil
        }
        let audible = playing && soundOn
        let id = current?.queue.current
        let frame = at?.frame ?? feedFrom
        // Over half a second from where the lock screen's own count has got to: a loop went round.
        let drifted = audible && lockTold.map { abs((frame - $0.frame) - (clock - $0.clock)) > Int64(Self.rate / 2) } == true
        armLoopWake(at: frame, audible: audible, song: id)
        if background, !drifted, shown?.id == id, shown?.playing == audible, now?.playing == playing { return }
        guard let id, let song = library().song(id) else {
            now = nil
            return
        }
        // A waiting play can still be paused with the in-app transport. The lock-screen clock needs the audible rate.
        now = NowPlaying(song: song, position: Double(frame) / Self.rate, playing: playing)
        if shown?.id != song.id || shown?.playing != audible || drifted {
            publish()
            lockTold = (clock, frame)
        }
    }

    /// In the background the lock screen hears from String only at refills, seconds apart, so a short loop could go
    /// round several times while its time ran on past the loop's end. With a loop on, String wakes once as it goes
    /// round and tells the lock screen the place it went back to.
    private func armLoopWake(at frame: Int64, audible: Bool, song id: String?) {
        loopWake?.invalidate()
        loopWake = nil
        loopWakeIn = nil
        // The loop's end as set (the library's song length can differ from the file's, which the player goes by); a
        // loop running to the song's end is caught at the next refill instead.
        guard background, audible, let id, let span = library().loop(id)?.frames(rate: Self.rate, of: 0),
            let end = span.b, end > frame
        else { return }
        let left = Double(end - frame) / Self.rate
        loopWakeIn = left
        guard output == .device else { return }
        let timer = Timer(timeInterval: left + 0.05, repeats: false) { [weak self] _ in
            MainActor.assumeIsolated { self?.follow() }
        }
        timer.tolerance = 0.05
        RunLoop.main.add(timer, forMode: .common)
        loopWake = timer
    }

    /// Tells the lock screen and Control Center the song, its length and place (it counts on from there itself), and
    /// its album's picture once the app has handed it over.
    private func publish() {
        let lock = now.map { NowPlaying(song: $0.song, position: $0.position, playing: $0.playing && soundOn) }
        shown = lock.map { ($0.song.id, $0.playing) }
        guard output == .device else { return }
        let picture = lock.flatMap { artwork?.album == $0.song.albumKey ? artwork?.picture : nil }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = lock.map { SessionEvents.nowPlayingInfo($0, artwork: picture) }
    }

    /// The album's picture for the lock screen and Control Center (the app finds it as it shows it; the player only
    /// passes it on).
    func showArtwork(_ image: CGImage, album: String) {
        artwork = (album, SessionEvents.artwork(image))
        if now?.song.albumKey == album {
            publish()
        }
    }

    /// Readies the sound on the device: the playback session (it plays with the ring switch off and the screen
    /// locked) and the engine. False when iOS won't start it.
    private func startOutput() -> Bool {
        guard output == .device else {
            soundOn = true
            return true
        }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .default)
        if !setIOPreference {
            try? session.setPreferredIOBufferDuration(0.04)
            setIOPreference = true
        }
        try? session.setActive(true)
        if !engine.isRunning {
            do {
                try engine.start()
            } catch {
                return false
            }
        }
        if timer == nil { installTimer() }
        soundOn = true
        return true
    }

    private func installTimer() {
        timer?.invalidate()
        let timer = Timer(timeInterval: refillInterval, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.tick() }
        }
        timer.tolerance = background ? 0.5 : 0.025
        RunLoop.main.add(timer, forMode: .common)
        self.timer = timer
    }

    /// Lets the sound rest while nothing plays: the engine pauses, which stops the phone's audio hardware, so iOS can
    /// put String to sleep in the background, and the clock stops. Playing again starts both, from where the song was
    /// (the same way back as after a call).
    private func rest() {
        timer?.invalidate()
        timer = nil
        soundOn = false
        if output == .device {
            engine.pause()
        }
    }
}
