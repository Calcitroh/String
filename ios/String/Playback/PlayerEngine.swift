@preconcurrency import AVFoundation
import Observation

/// Something the player reads sound from.
protocol SoundSource: AnyObject {
    var frames: Int64 { get }
    func read(into buffer: AVAudioPCMBuffer) -> Int
    func seek(to frame: Int64) -> Bool
}

extension SongDecoder: SoundSource {}

/// The phone's player.
@MainActor
@Observable
final class PlayerEngine {
    enum Output {
        case device
        case offline
    }

    private(set) var queue: PlayQueue?
    private(set) var note: String?
    private(set) var now: NowPlaying?

    init(
        library: @escaping () -> Library, file: @escaping (Song) -> URL?,
        open: @escaping (URL) throws -> SoundSource = { try SongDecoder(url: $0) }, output: Output = .device
    ) {}

    func play(_ songs: [String], from: Int, context: PlayQueue.Context) {}
    func toggle() {}
    func next() {}
    func previous() {}
    func seek(to seconds: Double) {}

    func render(_ frames: Int) -> AVAudioPCMBuffer {
        let buffer = AVAudioPCMBuffer(pcmFormat: SongDecoder.format, frameCapacity: AVAudioFrameCount(frames))!
        buffer.frameLength = AVAudioFrameCount(frames)
        return buffer
    }
}
