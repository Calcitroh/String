@testable import StringPhone
import AVFoundation
import XCTest

/// String's own decoder inside the app: the made-up tones (Fixtures/tones) come out at 48 kHz stereo, exactly two
/// seconds each, Opus included; a file that isn't sound is refused.
final class SongDecoderTests: XCTestCase {
    private func tone(_ name: String) throws -> URL {
        let parts = name.split(separator: ".")
        return try XCTUnwrap(
            Bundle(for: SongDecoderTests.self).url(forResource: String(parts[0]), withExtension: String(parts[1])), name)
    }

    func test_eachToneIsTwoSecondsAt48kAndSounds() throws {
        for name in ["tone.opus", "tone.m4a", "tone.flac", "tone.mp3"] {
            let decoder = try SongDecoder(url: try tone(name))
            XCTAssertLessThanOrEqual(abs(decoder.frames - 96_000), 1, name)
            let buffer = try XCTUnwrap(AVAudioPCMBuffer(pcmFormat: SongDecoder.format, frameCapacity: 4096))
            var total = 0
            var peak: Float = 0
            while case let n = decoder.read(into: buffer), n > 0 {
                total += n
                for i in 0..<n {
                    peak = max(peak, abs(buffer.floatChannelData![0][i]), abs(buffer.floatChannelData![1][i]))
                }
            }
            XCTAssertEqual(Int64(total), decoder.frames, name)
            XCTAssertGreaterThan(peak, 0.05, name)
        }
    }

    func test_aFileThatIsntSoundIsRefused() throws {
        let fake = FileManager.default.temporaryDirectory.appending(path: "not sound \(UUID().uuidString).opus")
        try Data("these are words, not sound".utf8).write(to: fake)
        defer { try? FileManager.default.removeItem(at: fake) }
        do {
            _ = try SongDecoder(url: fake)
            XCTFail("a text file opened as sound")
        } catch let error as DecodeError {
            guard case .unreadable(let why) = error else {
                return XCTFail("\(error)")
            }
            XCTAssertFalse(why.isEmpty)
        }
    }
}
