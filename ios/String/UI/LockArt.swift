import SwiftUI

/// Hands the lock screen and Control Center the picture of the album playing, as the app shows it (its own colours, or
/// tinted like the rest when the library asks for that). It looks again when the album's cover arrives from the PC.
struct LockArt: ViewModifier {
    /// The album playing, by key.
    let album: String?
    let tint: Tint?
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @Environment(CoverStore.self) private var covers: CoverStore?

    private struct Request: Equatable {
        let album: String
        let file: URL?
        let tint: Tint?
    }

    func body(content: Content) -> some View {
        content.task(id: album.map { Request(album: $0, file: covers?.file(seed: $0), tint: tint) }) {
            guard let player, let album else { return }
            let file = covers?.file(seed: album)
            let image = await CoverCache.shared.image(seed: album, file: file, pixels: Covers.coverPixels, tint: tint)
            guard let image, !Task.isCancelled else { return }
            player.showArtwork(image, album: album)
        }
    }
}
