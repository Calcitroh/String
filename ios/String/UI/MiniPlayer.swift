import SwiftUI

/// The player above the tab bar: how far the song is in, a small record with the cover as its label, the song, a heart
/// and the play button. Tapping it opens Now Playing.
struct MiniPlayer: View {
    let now: NowPlaying
    var liked = false
    var tint: Tint = .mono
    var coverTint: Tint?
    var open: () -> Void = {}
    @Environment(PlayerEngine.self) private var player: PlayerEngine?

    var body: some View {
        VStack(spacing: 0) {
            GeometryReader { geo in
                let done = now.song.duration > 0 ? min(1, now.position / now.song.duration) : 0
                ZStack(alignment: .leading) {
                    Rectangle().fill(Palette.hair.color)
                    Rectangle().fill(Palette.secondary.color).frame(width: geo.size.width * done)
                }
            }
            .frame(height: 1)
            HStack(spacing: 12) {
                Record(seed: now.song.albumKey, tint: coverTint)
                    .frame(width: 44, height: 44)
                VStack(alignment: .leading, spacing: 2) {
                    Text(now.song.title)
                        .font(Typeface.ui(14.5, .semibold))
                        .foregroundStyle(Palette.text.color)
                        .lineLimit(1)
                    // A song not on the phone yet plays once it has come from the PC: say so, or it looks stuck.
                    Text(player?.fetching?.id == now.song.id ? "Getting it from your PC…" : now.song.artist)
                        .font(Typeface.ui(12))
                        .foregroundStyle(Palette.muted.color)
                        .lineLimit(1)
                }
                Spacer(minLength: 8)
                HeartButton(song: now.song.id, liked: liked, size: 16, box: 35)
                PlayButton(playing: now.playing, size: 40, tint: tint) { player?.toggle() }
            }
            .padding(.leading, 14)
            .padding(.trailing, 12)
            .padding(.vertical, 8)
            .contentShape(Rectangle())
            .onTapGesture(perform: open)
        }
        .background(Palette.deep.color)
    }
}
