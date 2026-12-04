import CoreGraphics
@testable import StringPhone
import XCTest

/// Covers come out as String on the PC draws them (native/string-app/src/ui/covers.rs: `pattern` and the tint step
/// of `process_image`).
final class CoversTests: XCTestCase {
    func test_seedMatchesString() {
        XCTAssertEqual(Covers.seed("Glass Harbour"), 422_478_428)
        XCTAssertEqual(Covers.seed("Morrow Lane"), 2_492_052_531)
        XCTAssertEqual(Covers.seed("a"), 3_826_002_220)
    }

    func test_styleFollowsSeed() {
        XCTAssertEqual(Covers.style(Covers.seed("Glass Harbour")), 3)
        XCTAssertEqual(Covers.style(Covers.seed("Morrow Lane")), 1)
        XCTAssertEqual(Covers.style(Covers.seed("a")), 0)
    }

    func test_patternIsStable() {
        let first = Covers.pattern(seed: "glass harbour\u{1}morrow lane")
        let second = Covers.pattern(seed: "glass harbour\u{1}morrow lane")
        XCTAssertEqual(first.width, 176)
        XCTAssertEqual(first.height, 176)
        let a = pixels(first)
        XCTAssertEqual(a, pixels(second))
        let lit: [UInt8] = [61, 61, 62, 255]
        let dark: [UInt8] = [12, 12, 13, 255]
        XCTAssertTrue(a.allSatisfy { $0 == lit || $0 == dark })
        XCTAssertTrue(a.contains(lit))
        XCTAssertTrue(a.contains(dark))
    }

    func test_tintedWhiteIsTheTint() {
        // covers.rs: v = (0.213 r + 0.715 g + 0.072 b) / 242 in f32, then each channel v * tint, cut to a byte.
        let v = (Float(0.213) * 255 + Float(0.715) * 255 + Float(0.072) * 255) / 242
        let want = [Float(120), 220, 255].map { UInt8(min(255, ($0 * v).rounded(.towardZero))) } + [255]
        let white = image(width: 1, height: 1, bytes: [255, 255, 255, 255])
        XCTAssertEqual(pixels(Covers.tinted(white, tint: .arc)), [want])
        XCTAssertEqual(want, [126, 231, 255, 255])
    }

    /// Each pixel's bytes, red, green, blue, alpha, as the image holds them.
    private func pixels(_ im: CGImage) -> [[UInt8]] {
        XCTAssertEqual(im.bitsPerPixel, 32)
        XCTAssertEqual(im.alphaInfo, .premultipliedLast)
        let data = im.dataProvider!.data! as Data
        var out: [[UInt8]] = []
        for y in 0..<im.height {
            for x in 0..<im.width {
                let i = y * im.bytesPerRow + x * 4
                out.append(Array(data[i..<i + 4]))
            }
        }
        return out
    }

    private func image(width: Int, height: Int, bytes: [UInt8]) -> CGImage {
        CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue),
            provider: CGDataProvider(data: Data(bytes) as CFData)!, decode: nil, shouldInterpolate: false,
            intent: .defaultIntent)!
    }
}
