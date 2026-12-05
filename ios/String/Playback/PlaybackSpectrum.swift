import Accelerate
import Foundation

/// One measurement for every 2,000 scheduled stereo frames at 48 kHz. Each describes that interval using
/// the Blackman window ending at its last sample. Windows span decoder buffers and gapless song boundaries.
final class PlaybackSpectrum {
    static let hop: Int64 = 2_000
    private static let size = 2_048
    private let fft: FFTSetup
    private let window: [Float]
    private let bins: [Range<Int>]
    private var history = [Float](repeating: 0, count: PlaybackSpectrum.size)
    private var real = [Float](repeating: 0, count: PlaybackSpectrum.size)
    private var imaginary = [Float](repeating: 0, count: PlaybackSpectrum.size)
    private var power = [Float](repeating: 0, count: PlaybackSpectrum.size / 2)
    private var write = 0
    private var expected: Int64?
    private var first: Int64 = 0
    private(set) var measurements: [[Float]] = []

    init?() {
        guard let setup = vDSP_create_fftsetup(11, FFTRadix(kFFTRadix2)) else { return nil }
        fft = setup
        window = (0..<Self.size).map { i in
            let x = 2 * Double.pi * Double(i) / Double(Self.size)
            return Float(0.42 - 0.5 * cos(x) + 0.08 * cos(2 * x))
        }
        let edges = (0...64).map { i in
            let hz = 35 * pow(15_000.0 / 35, Double(i) / 64)
            return max(1, Int((hz * Double(Self.size) / 48_000).rounded()))
        }
        bins = (0..<64).map { i in edges[i]..<max(edges[i] + 1, edges[i + 1]) }
    }

    deinit { vDSP_destroy_fftsetup(fft) }

    func reset() {
        expected = nil
        measurements.removeAll(keepingCapacity: true)
    }

    func feed(left: UnsafeBufferPointer<Float>, right: UnsafeBufferPointer<Float>, at start: Int64) {
        precondition(left.count == right.count)
        if expected != start {
            history = [Float](repeating: 0, count: Self.size)
            write = 0
            measurements.removeAll(keepingCapacity: true)
        }
        for i in left.indices {
            history[write] = (left[i] + right[i]) * 0.5
            write = (write + 1) & (Self.size - 1)
            let end = start + Int64(i) + 1
            if end.isMultiple(of: Self.hop) {
                if measurements.isEmpty { first = end - Self.hop }
                measurements.append(measure())
            }
        }
        expected = start + Int64(left.count)
    }

    private func measure() -> [Float] {
        for i in real.indices {
            real[i] = history[(write + i) & (Self.size - 1)] * window[i]
            imaginary[i] = 0
        }
        real.withUnsafeMutableBufferPointer { re in
            imaginary.withUnsafeMutableBufferPointer { im in
                var split = DSPSplitComplex(realp: re.baseAddress!, imagp: im.baseAddress!)
                vDSP_fft_zip(fft, &split, 1, 11, FFTDirection(FFT_FORWARD))
                vDSP_zvmags(&split, 1, &power, 1, vDSP_Length(Self.size / 2))
            }
        }
        let norm = Float(Self.size * Self.size)
        return bins.map { range in
            let peak = power[range].max() ?? 0
            guard peak > 0 else { return 0 }
            return min(1, max(0, (10 * log10(peak / norm) + 88) / 76))
        }
    }

    func discard(before frame: Int64) {
        let count = min(measurements.count, Int(max(0, frame - first) / Self.hop))
        measurements.removeFirst(count)
        first += Int64(count) * Self.hop
    }

    func read(at frame: Int64, count: Int) -> (at: Int64, frames: [[Float]]) {
        let index = Int(max(0, frame - first) / Self.hop)
        guard count > 0, index < measurements.count else { return (frame, []) }
        return (first + Int64(index) * Self.hop, Array(measurements[index...].prefix(count)))
    }
}
