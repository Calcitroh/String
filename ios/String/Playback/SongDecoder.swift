import AVFoundation
import StringPhoneAudio

enum DecodeError: Error, Equatable {
    /// The file can't be played: missing, damaged, or not a sound format String reads. With the decoder's reason.
    case unreadable(String)
}

/// A song read through String's own decoder (`native/string-phone-audio`): 48 kHz stereo, gapless (encoder delay and
/// padding trimmed), Opus included.
final class SongDecoder {
    static let rate = 48_000.0
    /// What every buffer holds: 48 kHz, two channels of 32-bit floats, as AVAudioEngine takes them.
    static var format: AVAudioFormat {
        AVAudioFormat(standardFormatWithSampleRate: rate, channels: 2)!
    }

    /// The song's exact length in frames at 48 kHz (0 when the file doesn't say).
    let frames: Int64
    private let stream: OpaquePointer
    /// The decoder's interleaved frames, before they're split into the buffer's two channels.
    private var interleaved: [Float] = []

    init(url: URL) throws(DecodeError) {
        guard let stream = url.withUnsafeFileSystemRepresentation({ $0.flatMap { spa_open($0) } }) else {
            throw .unreadable(String(cString: spa_last_error()))
        }
        self.stream = stream
        frames = Int64(spa_frames(stream))
    }

    deinit {
        spa_close(stream)
    }

    /// Fills `buffer` from where the song is; returns the frames read, 0 at the end.
    func read(into buffer: AVAudioPCMBuffer) -> Int {
        let capacity = Int(buffer.frameCapacity)
        if interleaved.count < capacity * 2 {
            interleaved = [Float](repeating: 0, count: capacity * 2)
        }
        let n = interleaved.withUnsafeMutableBufferPointer {
            Int(spa_read(stream, $0.baseAddress, UInt32(capacity)))
        }
        guard let channels = buffer.floatChannelData else {
            return 0
        }
        let (left, right) = (channels[0], channels[1])
        for i in 0..<n {
            left[i] = interleaved[2 * i]
            right[i] = interleaved[2 * i + 1]
        }
        buffer.frameLength = AVAudioFrameCount(n)
        return n
    }

    /// Moves to `frame` (at 48 kHz); false when the song can't go there.
    func seek(to frame: Int64) -> Bool {
        spa_seek(stream, UInt64(max(0, frame)))
    }
}
