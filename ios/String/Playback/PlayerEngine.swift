@preconcurrency import AVFoundation
import MediaPlayer
import Observation

/// Something the player reads sound from: a song through String's decoder, or a made-up tone in the tests.
protocol SoundSource: AnyObject {
    /// The length in frames at 48 kHz (0 when unknown).
    var frames: Int64 { get }
    /// Fills `buffer` from where the song is; returns the frames read, 0 at the end.
    func read(into buffer: AVAudioPCMBuffer) -> Int
    func seek(to frame: Int64) -> Bool
}

extension SongDecoder: SoundSource {}

/// The phone's player: one AVAudioEngine with one player node at 48 kHz stereo, kept about two seconds ahead, with the
/// next song's first buffers scheduled right after the current one's last, so songs join sample for sample. A song
/// that won't open or isn't on the phone is skipped with a quiet note.
@MainActor
@Observable
final class PlayerEngine {
    /// Where the sound goes: the phone's speaker or headphones, or nowhere (rendered by the tests).
    enum Output {
        case device
        case offline
    }

    private(set) var queue: PlayQueue?
    private(set) var playing = false
    /// A quiet sentence about the last song skipped, or nil.
    private(set) var note: String?
    /// The song playing and how far in, kept up to date as it plays.
    private(set) var now: NowPlaying?
    /// A song coming from the PC before it can play.
    private(set) var fetching: Song?

    /// Waits for the song coming from the PC (the tests).
    func settled() async {
        await fetchTask?.value
    }

    private let library: @MainActor () -> Library
    private let file: @MainActor (Song) -> URL?
    private let open: @MainActor (URL) throws -> SoundSource
    /// Brings a song not yet on the phone from the PC, whole; nil plays only what's here (the mockups, some tests).
    private let fetch: (@MainActor (Song) async -> Bool)?
    @ObservationIgnored private var fetchTask: Task<Void, Never>?
    /// Songs the PC didn't send since the last list started: skipped, not asked for again.
    @ObservationIgnored private var unsent: Set<String> = []
    private let output: Output
    private let engine = AVAudioEngine()
    private let node = AVAudioPlayerNode()
    @ObservationIgnored private var schedule = Schedule()
    /// The song being read into buffers: its queue place, its decoder and the next frame to read.
    @ObservationIgnored private var feeding: (place: Int, source: SoundSource, at: Int64)?
    /// The next place to open once `feeding` ends, and the frame to start it at.
    @ObservationIgnored private var feedPlace = 0
    @ObservationIgnored private var feedFrom: Int64 = 0
    /// No more songs to read: the list ended.
    @ObservationIgnored private var dry = false
    /// Frames heard since the node last started (offline output only; the device reads the node's clock).
    @ObservationIgnored private var heard: Int64 = 0
    /// The device's last reading of the node's clock.
    @ObservationIgnored private var lastPlayed: Int64 = 0
    @ObservationIgnored private var timer: Timer?
    /// A call paused the song: it plays on after the call only then.
    @ObservationIgnored private var pausedByCall = false
    /// What the lock screen was last told: the song and whether it played.
    @ObservationIgnored private var shown: (id: String, playing: Bool)?
    @ObservationIgnored private var watchers: [any NSObjectProtocol] = []

    static let rate = SongDecoder.rate
    /// How far ahead the player is kept, and the size of each buffer.
    private static let ahead: Int64 = 96_000
    private static let piece: AVAudioFrameCount = 12_000

    /// Stand-in until the listening is counted: never called.
    private let report: (@MainActor (Change.Kind, Date, Bool) -> Void)?

    init(
        library: @escaping @MainActor () -> Library, file: @escaping @MainActor (Song) -> URL?,
        open: @escaping @MainActor (URL) throws -> SoundSource = { try SongDecoder(url: $0) },
        fetch: (@MainActor (Song) async -> Bool)? = nil,
        heard: (@MainActor (Change.Kind, Date, Bool) -> Void)? = nil, output: Output = .device
    ) {
        self.library = library
        self.file = file
        self.open = open
        self.fetch = fetch
        report = heard
        self.output = output
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: SongDecoder.format)
        if output == .offline {
            try? engine.enableManualRenderingMode(.offline, format: SongDecoder.format, maximumFrameCount: 4_096)
            try? engine.start()
        } else {
            listen()
        }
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
        let remote = MPRemoteCommandCenter.shared()
        // A drag on the lock screen's time bar sends a place: only that number goes on to the player, not iOS's event.
        let commands: [(MPRemoteCommand, @MainActor (PlayerEngine, Double?) -> Void)] = [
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
            command.addTarget { [weak self] event in
                let at = (event as? MPChangePlaybackPositionCommandEvent)?.positionTime
                MainActor.assumeIsolated {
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
        if playing {
            restartHere()
        }
    }

    /// Reads the song again from where it was heard: after iOS stopped the engine, nothing scheduled survives.
    private func restartHere() {
        follow()
        guard let queue else {
            return
        }
        restart(place: queue.index, frame: Int64((now?.position ?? 0) * Self.rate))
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
        queue = PlayQueue(songs: songs, from: from, context: context)
        note = nil
        unsent = []
        playing = true
        restart(place: queue!.index, frame: 0)
    }

    func toggle() {
        guard queue != nil else {
            return
        }
        playing.toggle()
        if playing {
            if dry && feeding == nil && played >= schedule.end {
                restart(place: queue!.index, frame: 0)
                return
            }
            if output == .device && !engine.isRunning {
                restartHere()
                return
            }
            play()
        } else {
            node.pause()
        }
        follow()
    }

    func next() {
        guard var queue else {
            return
        }
        if queue.next(in: library()) {
            self.queue = queue
            restart(place: queue.index, frame: 0)
        }
    }

    func previous() {
        follow()
        guard var queue else {
            return
        }
        queue.previous(at: now?.position ?? 0)
        self.queue = queue
        restart(place: queue.index, frame: 0)
    }

    /// Moves to `seconds` into the song playing.
    func seek(to seconds: Double) {
        guard let queue else {
            return
        }
        restart(place: queue.index, frame: Int64(max(0, seconds) * Self.rate))
    }

    /// Renders `frames` frames as the speaker would hear them (offline output only, for the tests).
    func render(_ frames: Int) -> AVAudioPCMBuffer {
        let format = SongDecoder.format
        let out = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: AVAudioFrameCount(frames))!
        let slice = AVAudioPCMBuffer(pcmFormat: format, frameCapacity: engine.manualRenderingMaximumFrameCount)!
        var done = 0
        while done < frames {
            tick()
            let n = min(frames - done, Int(engine.manualRenderingMaximumFrameCount))
            _ = try? engine.renderOffline(AVAudioFrameCount(n), to: slice)
            for channel in 0..<2 {
                (out.floatChannelData![channel] + done).update(from: slice.floatChannelData![channel], count: n)
            }
            if playing {
                heard += Int64(n)
            }
            done += n
        }
        out.frameLength = AVAudioFrameCount(frames)
        tick()
        return out
    }

    /// Starts again from `frame` of the song at queue place `place`: what's scheduled is dropped and read anew.
    private func restart(place: Int, frame: Int64) {
        node.stop()
        schedule = Schedule()
        feeding = nil
        feedPlace = place
        feedFrom = frame
        dry = false
        heard = 0
        lastPlayed = 0
        topUp()
        shown = nil
        if playing {
            play()
        }
        follow()
    }

    /// Starts the node, once the sound can start; when it can't, the player stays paused and says so.
    private func play() {
        guard startOutput() else {
            playing = false
            note = "The phone couldn't start the sound. Try again in a moment."
            return
        }
        node.play()
    }

    /// Keeps the player about two seconds ahead and `now` up to date.
    private func tick() {
        topUp()
        follow()
        schedule.forget(before: played - Self.ahead)
        if dry, feeding == nil, playing, played >= schedule.end {
            playing = false
            node.pause()
            follow()
        }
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

    private func topUp() {
        guard var queue else {
            return
        }
        let lib = library()
        while !dry, schedule.end - played < Self.ahead {
            if feeding == nil {
                guard let opened = openNext(&queue, lib) else {
                    dry = fetching == nil
                    break
                }
                feeding = opened
            }
            guard let (place, source, at) = feeding else {
                break
            }
            let buffer = AVAudioPCMBuffer(pcmFormat: SongDecoder.format, frameCapacity: Self.piece)!
            let n = source.read(into: buffer)
            if n > 0 {
                node.scheduleBuffer(buffer, at: AVAudioTime(sampleTime: schedule.end, atRate: Self.rate))
                schedule.add(place: place, from: at, frames: n)
                feeding = (place, source, at + Int64(n))
            }
            if n < Int(Self.piece) {
                feeding = nil
                feedPlace = place + 1
                feedFrom = 0
            }
        }
        self.queue = queue
    }

    /// Opens the song at `feedPlace` (going on past the list's end), skipping those that won't play. When a whole
    /// library's worth in a row won't, nothing here can play: it stops rather than go round for ever.
    private func openNext(_ queue: inout PlayQueue, _ lib: Library) -> (place: Int, source: SoundSource, at: Int64)? {
        // The queue grows as it goes on past the end, so the limit is set once: past it, every song was tried.
        let limit = lib.songs.count + queue.songs.count
        var skipped = 0
        while true {
            if skipped > limit {
                note = "None of these songs are on this phone yet."
                return nil
            }
            if feedPlace >= queue.songs.count && !queue.extend(in: lib) {
                return nil
            }
            let place = feedPlace
            feedPlace += 1
            skipped += 1
            guard let song = lib.song(queue.songs[place]) else {
                continue
            }
            guard let url = file(song) else {
                if fetch != nil, !unsent.contains(song.id) {
                    // Wait for it: the song comes from the PC whole, then plays from here.
                    feedPlace = place
                    if fetching?.id != song.id {
                        startFetch(song)
                    }
                    return nil
                }
                note = unsent.contains(song.id)
                    ? "\(song.title) isn't on this phone yet, and your PC didn't send it."
                    : "\(song.title) isn't on this phone yet, so it was skipped."
                feedFrom = 0
                continue
            }
            guard let source = try? open(url) else {
                note = "Couldn't play \(song.title), so it was skipped."
                feedFrom = 0
                continue
            }
            feedPlace = place
            if feedFrom > 0 {
                _ = source.seek(to: feedFrom)
            }
            return (place, source, feedFrom)
        }
    }

    private func startFetch(_ song: Song) {
        guard let fetch else {
            return
        }
        fetchTask?.cancel()
        fetching = song
        fetchTask = Task { [weak self] in
            let sent = await fetch(song)
            guard let self, self.fetching?.id == song.id else {
                return
            }
            self.arrived(song, sent: sent)
        }
    }

    /// The song asked for came (or didn't): reading goes on from it. When nothing was left to play meanwhile, it
    /// starts afresh there, so its first frame is the first heard.
    private func arrived(_ song: Song, sent: Bool) {
        fetching = nil
        fetchTask = nil
        if !sent {
            unsent.insert(song.id)
        }
        guard queue != nil else {
            return
        }
        if feeding == nil && played >= schedule.end {
            restart(place: feedPlace, frame: feedFrom)
        } else {
            topUp()
            follow()
        }
    }

    /// Moves the queue to the song now heard and refreshes `now`.
    private func follow() {
        guard var queue else {
            now = nil
            return
        }
        let at = schedule.position(at: played)
        if let at, at.place != queue.index {
            queue.move(to: at.place)
            self.queue = queue
        }
        guard let id = queue.current, let song = library().song(id) else {
            now = nil
            return
        }
        let frame = at.map { $0.place == queue.index ? $0.frame : 0 } ?? feedFrom
        now = NowPlaying(song: song, position: Double(frame) / Self.rate, playing: playing)
        if shown?.id != song.id || shown?.playing != playing {
            publish()
        }
    }

    /// Tells the lock screen and Control Center the song, its length and place (it counts on from there itself).
    private func publish() {
        guard output == .device else {
            return
        }
        shown = now.map { ($0.song.id, $0.playing) }
        MPNowPlayingInfoCenter.default().nowPlayingInfo = now.map(SessionEvents.nowPlayingInfo)
    }

    /// Readies the sound on the device: the playback session (it plays with the ring switch off and the screen
    /// locked) and the engine. False when iOS won't start it.
    private func startOutput() -> Bool {
        guard output == .device else {
            return true
        }
        let session = AVAudioSession.sharedInstance()
        try? session.setCategory(.playback, mode: .default)
        try? session.setActive(true)
        if !engine.isRunning {
            do {
                try engine.start()
            } catch {
                return false
            }
        }
        if timer == nil {
            timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.tick()
                }
            }
        }
        return true
    }
}
