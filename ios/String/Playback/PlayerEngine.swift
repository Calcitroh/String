@preconcurrency import AVFoundation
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

    @ObservationIgnored private let library: @MainActor () -> Library
    @ObservationIgnored private let file: @MainActor (Song) -> URL?
    @ObservationIgnored private let open: @MainActor (URL) throws -> SoundSource
    @ObservationIgnored private let output: Output
    @ObservationIgnored private let engine = AVAudioEngine()
    @ObservationIgnored private let node = AVAudioPlayerNode()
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
    @ObservationIgnored private var timer: Timer?

    static let rate = SongDecoder.rate
    /// How far ahead the player is kept, and the size of each buffer.
    private static let ahead: Int64 = 96_000
    private static let piece: AVAudioFrameCount = 12_000

    init(
        library: @escaping @MainActor () -> Library, file: @escaping @MainActor (Song) -> URL?,
        open: @escaping @MainActor (URL) throws -> SoundSource = { try SongDecoder(url: $0) },
        output: Output = .device
    ) {
        self.library = library
        self.file = file
        self.open = open
        self.output = output
        engine.attach(node)
        engine.connect(node, to: engine.mainMixerNode, format: SongDecoder.format)
        if output == .offline {
            try? engine.enableManualRenderingMode(.offline, format: SongDecoder.format, maximumFrameCount: 4_096)
            try? engine.start()
        }
    }

    /// Plays `songs` from the song at `from`.
    func play(_ songs: [String], from: Int, context: PlayQueue.Context) {
        queue = PlayQueue(songs: songs, from: from, context: context)
        note = nil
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
            startOutput()
            node.play()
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
        topUp()
        follow()
        if playing {
            startOutput()
            node.play()
        }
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
            guard let time = node.lastRenderTime, let at = node.playerTime(forNodeTime: time) else {
                return 0
            }
            return max(0, at.sampleTime)
        }
    }

    private func topUp() {
        guard var queue else {
            return
        }
        let lib = library()
        while schedule.end - played < Self.ahead {
            if feeding == nil {
                guard let opened = openNext(&queue, lib) else {
                    dry = true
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

    /// Opens the song at `feedPlace` (going on past the list's end), skipping those that won't play.
    private func openNext(_ queue: inout PlayQueue, _ lib: Library) -> (place: Int, source: SoundSource, at: Int64)? {
        while true {
            if feedPlace >= queue.songs.count && !queue.extend(in: lib) {
                return nil
            }
            let place = feedPlace
            guard let song = lib.song(queue.songs[place]) else {
                feedPlace += 1
                continue
            }
            guard let url = file(song) else {
                note = "\(song.title) isn't on this phone yet, so it was skipped."
                feedPlace += 1
                feedFrom = 0
                continue
            }
            guard let source = try? open(url) else {
                note = "Couldn't play \(song.title), so it was skipped."
                feedPlace += 1
                feedFrom = 0
                continue
            }
            if feedFrom > 0 {
                _ = source.seek(to: feedFrom)
            }
            return (place, source, feedFrom)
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
    }

    private func startOutput() {
        guard output == .device else {
            return
        }
        if !engine.isRunning {
            try? engine.start()
        }
        if timer == nil {
            timer = Timer.scheduledTimer(withTimeInterval: 0.25, repeats: true) { [weak self] _ in
                MainActor.assumeIsolated {
                    self?.tick()
                }
            }
        }
    }
}
