import Foundation
@testable import StringPhone
import XCTest

final class PlaybackSpectrumTests: XCTestCase {
    private func feed(_ samples: [Float], from: Int64, into spectrum: PlaybackSpectrum) {
        samples.withUnsafeBufferPointer { spectrum.feed(left: $0, right: $0, at: from) }
    }

    func test_tonePeakAndLevelMatchTheDesktopScale() throws {
        let spectrum = try XCTUnwrap(PlaybackSpectrum())
        let hz = 1_000.0
        let samples = (0..<8_000).map { Float(0.5 * sin(2 * Double.pi * hz * Double($0) / 48_000)) }
        feed(samples, from: 0, into: spectrum)
        let batch = spectrum.read(at: 5_999, count: 5)
        XCTAssertEqual(batch.at, 4_000)
        XCTAssertEqual(batch.frames.count, 2)
        let bands = try XCTUnwrap(batch.frames.first)
        XCTAssertEqual(bands.count, 64)
        XCTAssertTrue(bands.allSatisfy { (0...1).contains($0) })
        let band = Int(64 * log(hz / 35) / log(15_000.0 / 35))
        XCTAssertEqual(bands[band], bands.max())
        XCTAssertEqual(bands[band], 0.895, accuracy: 0.015)
        XCTAssertLessThan(bands.filter { $0 > 0.1 }.count, 8)
    }

    func test_gaplessChunksKeepTheHopAndSilenceIsZeroWithoutSmoothing() throws {
        let spectrum = try XCTUnwrap(PlaybackSpectrum())
        let wave = (0..<4_000).map { Float(sin(2 * Double.pi * 1_000 * Double($0) / 48_000)) }
        feed(Array(wave.prefix(1_137)), from: 0, into: spectrum)
        feed(Array(wave.dropFirst(1_137)), from: 1_137, into: spectrum)
        feed([Float](repeating: 0, count: 4_000), from: 4_000, into: spectrum)
        XCTAssertEqual(spectrum.measurements.count, 4)
        XCTAssertGreaterThan(spectrum.measurements[1].max() ?? 0, 0.8)
        // The 48 remaining tone samples are at the window edge and below the -88 dB floor.
        XCTAssertEqual(spectrum.read(at: 4_000, count: 1).frames.first, [Float](repeating: 0, count: 64))
        XCTAssertEqual(spectrum.read(at: 6_000, count: 1).frames.first, [Float](repeating: 0, count: 64))
        spectrum.discard(before: 6_000)
        XCTAssertEqual(spectrum.measurements.count, 1)
        feed([Float](repeating: 0, count: 2_000), from: 0, into: spectrum)
        XCTAssertEqual(spectrum.read(at: 0, count: 1).at, 0)
        XCTAssertEqual(spectrum.measurements, [[Float](repeating: 0, count: 64)])
    }
}
