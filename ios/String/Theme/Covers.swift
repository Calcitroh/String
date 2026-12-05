import CoreGraphics
import Foundation
import ImageIO

/// Covers as String on the PC draws them (native/string-app/src/ui/covers.rs): the patterned stand-in for an album
/// with no picture, and the tint that turns a cover into shades of the accent.
enum Covers {
    static let coverPixels = 600

    /// Image I/O applies orientation and decodes a thumbnail directly from the saved file.
    static func thumbnail(file: URL, pixels: Int) -> CGImage? {
        guard let source = CGImageSourceCreateWithURL(file as CFURL, [kCGImageSourceShouldCache: false] as CFDictionary),
            CGImageSourceGetStatus(source) == .statusComplete
        else { return nil }
        let options: [CFString: Any] = [
            kCGImageSourceCreateThumbnailFromImageAlways: true,
            kCGImageSourceCreateThumbnailWithTransform: true,
            kCGImageSourceShouldCacheImmediately: true,
            kCGImageSourceThumbnailMaxPixelSize: max(1, min(pixels, coverPixels)),
        ]
        return CGImageSourceCreateThumbnailAtIndex(source, 0, options as CFDictionary)
    }

    /// FNV-1a over the UTF-16 code units, as `pattern` seeds itself.
    static func seed(_ s: String) -> UInt32 {
        s.utf16.reduce(2_166_136_261 as UInt32) { ($0 ^ UInt32($1)) &* 16_777_619 }
    }

    /// Which of the five patterns a seed draws.
    static func style(_ seed: UInt32) -> Int {
        Int(seed % 5)
    }

    /// The 176-pixel stand-in: lines of (61, 61, 62) on (12, 12, 13), in one of five patterns, placed by the seed.
    /// Worked in Float, as the PC works it in f32.
    static func pattern(seed text: String) -> CGImage {
        let h = seed(text)
        let offset = Float(h >> 8) / Float(UInt32.max) * 256
        let f = Float(h % 17)
        let kind = style(h)
        let side = 176
        var bytes = [UInt8](repeating: 0, count: side * side * 4)
        for yi in 0..<side {
            for xi in 0..<side {
                let x = Float(xi)
                let y = Float(yi)
                let d = hypot(x - 70 - offset * 30, y - 80 + f)
                let line: Bool
                switch kind {
                case 0:
                    line = fract(d / 7) < 0.13
                case 1:
                    line = fract(x / 11) < 0.07 || fract(y / 11) < 0.07
                case 2:
                    let dot = hypot(x.truncatingRemainder(dividingBy: 12) - 6, y.truncatingRemainder(dividingBy: 12) - 6)
                    line = dot < max(4 - d / 48, 0.8)
                case 3:
                    line = fract((x + y * 0.5 + f) / 9) < 0.26
                default:
                    let angle = atan2(y - 80, x - 80) * 3 + (d / 10).rounded(.down)
                    line = fract(d / 10) < 0.12 && sin(angle) > -0.3
                }
                let v: UInt8 = line ? 61 : 12
                let i = (yi * side + xi) * 4
                bytes[i] = v
                bytes[i + 1] = v
                bytes[i + 2] = v + 1
                bytes[i + 3] = 255
            }
        }
        return image(width: side, height: side, bytes: bytes)
    }

    /// A cover in shades of the tint: each pixel's brightness, `(0.213 r + 0.715 g + 0.072 b) / 242`, times the tint's
    /// colour, cut to a byte as the PC does.
    static func tinted(_ source: CGImage, tint: Tint) -> CGImage {
        let width = source.width
        let height = source.height
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let space = CGColorSpaceCreateDeviceRGB()
        let info = CGImageAlphaInfo.premultipliedLast.rawValue
        bytes.withUnsafeMutableBytes { raw in
            guard
                let ctx = CGContext(
                    data: raw.baseAddress, width: width, height: height, bitsPerComponent: 8,
                    bytesPerRow: width * 4, space: space, bitmapInfo: info)
            else { return }
            ctx.draw(source, in: CGRect(x: 0, y: 0, width: width, height: height))
        }
        let rgba = tint.rgba
        let channels = [Float(rgba.r), Float(rgba.g), Float(rgba.b)]
        for i in stride(from: 0, to: bytes.count, by: 4) {
            let a = bytes[i + 3]
            guard a > 0 else { continue }
            // Back to plain colour first: the PC works on unpremultiplied pixels.
            func plain(_ c: Int) -> Float {
                a == 255 ? Float(bytes[i + c]) : min(255, (Float(bytes[i + c]) * 255 / Float(a)).rounded())
            }
            let v = (0.213 * plain(0) + 0.715 * plain(1) + 0.072 * plain(2)) / 242
            for c in 0..<3 {
                let out = min(255, (v * channels[c]).rounded(.towardZero))
                bytes[i + c] = a == 255 ? UInt8(out) : UInt8((out * Float(a) / 255).rounded())
            }
        }
        return image(width: width, height: height, bytes: bytes)
    }

    private static func fract(_ x: Float) -> Float {
        x - x.rounded(.towardZero)
    }

    private static func image(width: Int, height: Int, bytes: [UInt8]) -> CGImage {
        let provider = CGDataProvider(data: Data(bytes) as CFData)!
        return CGImage(
            width: width, height: height, bitsPerComponent: 8, bitsPerPixel: 32, bytesPerRow: width * 4,
            space: CGColorSpaceCreateDeviceRGB(),
            bitmapInfo: CGBitmapInfo(rawValue: CGImageAlphaInfo.premultipliedLast.rawValue), provider: provider,
            decode: nil, shouldInterpolate: true, intent: .defaultIntent)!
    }
}
