import SwiftUI

/// Now Playing: String's record as the hero with its ring of ticks, then the song, the seek line with mono times, the
/// controls round the glowing play button, and Lyrics, Queue and Add to playlist as quiet words.
struct NowPlayingScreen: View {
    let library: Library
    let now: NowPlaying
    var liked = false
    var close: () -> Void = {}
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    var queue: () -> Void = {}
    var addToPlaylist: () -> Void = {}

    var body: some View {
        let song = now.song
        let coverTint = library.art == .tinted ? library.tint : nil
        let done = song.duration > 0 ? min(1, now.position / song.duration) : 0
        ZStack {
            Palette.bg.color.ignoresSafeArea()
            RadialGradient(
                colors: [Color.white.opacity(0.06), .clear], center: UnitPoint(x: 0.5, y: 0.33), startRadius: 0,
                endRadius: 330
            )
            .ignoresSafeArea()
            VStack(spacing: 0) {
                HStack {
                    GlyphButton(symbol: "chevron.down", size: 17, color: Palette.secondary, label: "Close", action: close)
                    Spacer()
                    VStack(spacing: 3) {
                        HeadingText("Playing from", size: 10, color: Palette.faint)
                        Text(song.album)
                            .font(Typeface.ui(13, .medium))
                            .foregroundStyle(Palette.secondary.color)
                            .lineLimit(1)
                    }
                    Spacer()
                    GlyphButton(symbol: "ellipsis", size: 17, color: Palette.secondary, label: "More")
                }
                .padding(.horizontal, 8)
                Spacer(minLength: 6)
                Record(seed: song.albumKey, tint: coverTint, ticks: true)
                    .padding(.horizontal, 20)
                Spacer(minLength: 6)
                VStack(alignment: .leading, spacing: 5) {
                    HStack(alignment: .firstTextBaseline, spacing: 12) {
                        Text(song.title)
                            .font(Typeface.heading(30))
                            .foregroundStyle(Palette.text.color)
                            .lineLimit(1)
                            .minimumScaleFactor(0.7)
                        Spacer(minLength: 0)
                        HeartButton(
                            song: song.id, liked: liked, size: 20, box: 40, on: Palette.text, off: Palette.muted
                        )
                        .padding(-10)
                    }
                    Text(song.artist)
                        .font(Typeface.ui(17))
                        .foregroundStyle(Palette.secondary.color)
                        .lineLimit(1)
                    Text(verbatim: "\(song.album) · \(song.year)")
                        .font(Typeface.mono(12))
                        .foregroundStyle(Palette.faint.color)
                        .lineLimit(1)
                }
                .padding(.horizontal, 24)
                VStack(spacing: 7) {
                    GeometryReader { geo in
                        ZStack(alignment: .leading) {
                            Rectangle().fill(Palette.hair2.color).frame(height: 2)
                            Rectangle().fill(Palette.text.color).frame(width: geo.size.width * done, height: 2)
                            Circle()
                                .fill(Palette.text.color)
                                .frame(width: 9, height: 9)
                                .shadow(color: .white.opacity(0.5), radius: 4)
                                .offset(x: geo.size.width * done - 4.5)
                        }
                        .frame(maxHeight: .infinity)
                    }
                    .frame(height: 12)
                    HStack {
                        Text(clock(now.position))
                        Spacer()
                        Text(clock(song.duration))
                    }
                    .font(Typeface.mono(11))
                    .foregroundStyle(Palette.faint.color)
                }
                .padding(.horizontal, 24)
                .padding(.top, 18)
                HStack(spacing: 0) {
                    let shuffled = player?.shuffled == true
                    let repeatMode = player?.repeatMode ?? .off
                    GlyphButton(
                        symbol: "shuffle", size: 17, color: shuffled ? Palette.text : Palette.muted, label: "Shuffle"
                    ) {
                        player?.toggleShuffle()
                    }
                    .accessibilityValue(shuffled ? "On" : "Off")
                    Spacer()
                    GlyphButton(symbol: "backward.end.fill", size: 21, color: Palette.text, label: "Previous") {
                        player?.previous()
                    }
                    Spacer()
                    PlayButton(playing: now.playing, size: 72, tint: library.tint) { player?.toggle() }
                    Spacer()
                    GlyphButton(symbol: "forward.end.fill", size: 21, color: Palette.text, label: "Next") {
                        player?.next()
                    }
                    Spacer()
                    GlyphButton(
                        symbol: repeatMode == .one ? "repeat.1" : "repeat", size: 17,
                        color: repeatMode == .off ? Palette.muted : Palette.text, label: "Repeat"
                    ) {
                        player?.cycleRepeat()
                    }
                    .accessibilityValue(repeatMode.rawValue.capitalized)
                }
                .padding(.horizontal, 14)
                .padding(.top, 10)
                HStack(spacing: 28) {
                    QuietWord(title: "Lyrics")
                    QuietWord(title: "Queue", action: queue)
                    QuietWord(title: "Add to playlist", action: addToPlaylist)
                }
                .padding(.top, 16)
                .padding(.bottom, 8)
            }
        }
    }
}

/// A quiet text button: capitals in the heading face, muted.
struct QuietWord: View {
    let title: String
    var action: () -> Void = {}

    var body: some View {
        Button(action: action) {
            HeadingText(title, size: 11, color: Palette.muted)
                .padding(.vertical, 8)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}
