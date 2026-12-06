import SwiftUI

extension EnvironmentValues {
    @Entry var rowPlaylist: String? = nil
}

/// Makes a song row play its list from that song when tapped. In the mockups there is no player, and a tap does
/// nothing.
private struct PlaysOnTap: ViewModifier {
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    let list: [String]
    let index: Int
    let context: PlayQueue.Context

    func body(content: Content) -> some View {
        let playlist: String? = if case .playlist(let id) = context { id } else { nil }
        content
            .environment(\.rowPlaylist, playlist)
            .contentShape(Rectangle())
            .onTapGesture {
                player?.play(list, from: index, context: context)
            }
    }
}

extension View {
    /// Plays `list` from the song at `index` when tapped.
    func plays(_ list: [String], from index: Int, context: PlayQueue.Context) -> some View {
        modifier(PlaysOnTap(list: list, index: index, context: context))
    }
}
