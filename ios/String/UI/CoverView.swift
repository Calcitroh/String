import SwiftUI

/// Disk reads, thumbnail decoding, pattern generation and tinting share one worker off the main actor.
actor CoverCache {
    static let shared = CoverCache()
    private let images: NSCache<NSString, CGImage>

    init() {
        let images = NSCache<NSString, CGImage>()
        images.totalCostLimit = 24 * 1024 * 1024
        images.countLimit = 256
        self.images = images
    }

    func image(seed: String, file: URL?, pixels: Int, tint: Tint?) -> CGImage? {
        guard !Task.isCancelled else { return nil }
        let tone = tint.map { String(describing: $0) } ?? "colour"
        func keep(_ image: CGImage, as key: NSString) -> CGImage {
            let made = tint.map { Covers.tinted(image, tint: $0) } ?? image
            images.setObject(made, forKey: key, cost: made.bytesPerRow * made.height)
            return made
        }
        if let file {
            let key = "cover|\(tone)|\(pixels)|\(file.path)" as NSString
            if let hit = images.object(forKey: key) { return hit }
            if let image = Covers.thumbnail(file: file, pixels: pixels) { return keep(image, as: key) }
        }
        let key = "pattern|\(tone)|\(seed)" as NSString
        if let hit = images.object(forKey: key) { return hit }
        return keep(Covers.pattern(seed: seed), as: key)
    }
}

/// Both square sleeves and round record labels request their actual on-screen pixel size.
struct CoverImage: View {
    let seed: String
    let tint: Tint?
    @Environment(CoverStore.self) private var covers: CoverStore?
    @Environment(\.displayScale) private var scale
    @State private var shown: (request: Request, image: CGImage)?

    private struct Request: Equatable {
        let seed: String
        let tint: Tint?
        let file: URL?
        let pixels: Int
    }

    var body: some View {
        GeometryReader { geo in
            let side = min(geo.size.width, geo.size.height)
            let pixels = Int(min(CGFloat(Covers.coverPixels), max(1, (side * scale).rounded(.up))))
            let request = Request(seed: seed, tint: tint, file: covers?.file(seed: seed), pixels: pixels)
            ZStack {
                Palette.deep.color
                if let shown, shown.request.seed == seed, shown.request.tint == tint,
                    shown.request.file == request.file || shown.request.file == nil
                {
                    Image(decorative: shown.image, scale: scale)
                        .resizable()
                        .interpolation(.medium)
                        .scaledToFill()
                }
            }
            .frame(width: geo.size.width, height: geo.size.height)
            .clipped()
            .task(id: request) {
                if let image = await CoverCache.shared.image(seed: seed, file: request.file, pixels: pixels, tint: tint),
                    !Task.isCancelled
                {
                    shown = (request, image)
                }
            }
        }
    }
}

/// A square cover inside a hairline. `tint` nil shows it in its own colours.
struct CoverView: View {
    let seed: String
    var tint: Tint?

    var body: some View {
        CoverImage(seed: seed, tint: tint)
            .aspectRatio(1, contentMode: .fit)
            .overlay(Rectangle().strokeBorder(Palette.hair.color, lineWidth: 1))
    }
}

/// A playlist's picture: its first four albums' covers in a square, or one cover when it has fewer.
struct PlaylistCover: View {
    let playlist: Playlist
    let library: Library

    private var keys: [String] {
        var seen: [String] = []
        for id in playlist.songs {
            if let key = library.song(id)?.albumKey, !seen.contains(key) {
                seen.append(key)
                if seen.count == 4 { break }
            }
        }
        return seen
    }

    var body: some View {
        let picked = keys
        let tint = library.art == .tinted ? library.tint : nil
        Group {
            if picked.count >= 4 {
                VStack(spacing: 0) {
                    HStack(spacing: 0) {
                        CoverView(seed: picked[0], tint: tint)
                        CoverView(seed: picked[1], tint: tint)
                    }
                    HStack(spacing: 0) {
                        CoverView(seed: picked[2], tint: tint)
                        CoverView(seed: picked[3], tint: tint)
                    }
                }
            } else {
                CoverView(seed: picked.first ?? playlist.id, tint: tint)
            }
        }
        .aspectRatio(1, contentMode: .fit)
    }
}
