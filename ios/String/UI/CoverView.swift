import SwiftUI

/// Covers made once per seed and tint, as String keeps its thumbnails.
@MainActor
enum CoverCache {
    private static var images: [String: CGImage] = [:]

    /// The cover for `seed` (an album key): String's pattern, in the tint unless covers show in their own colours.
    static func image(seed: String, tint: Tint?) -> CGImage {
        let key = "\(tint.map { "\($0)" } ?? "colour")|\(seed)"
        if let hit = images[key] {
            return hit
        }
        let pattern = Covers.pattern(seed: seed)
        let made = tint.map { Covers.tinted(pattern, tint: $0) } ?? pattern
        images[key] = made
        return made
    }
}

/// A square cover inside a hairline. `tint` nil shows it in its own colours.
struct CoverView: View {
    let seed: String
    var tint: Tint?

    var body: some View {
        Image(decorative: CoverCache.image(seed: seed, tint: tint), scale: 1)
            .resizable()
            .interpolation(.medium)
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
