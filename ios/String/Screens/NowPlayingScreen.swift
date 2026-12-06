import SwiftUI

/// Now Playing: String's record as the hero with its spectrum ring, then the song, the seek line with mono times, the
/// controls round the glowing play button, and Queue and Add to playlist as quiet words. More holds Go to album too.
struct NowPlayingScreen: View {
    let library: Library
    let now: NowPlaying
    var liked = false
    var close: () -> Void = {}
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    var queue: () -> Void = {}
    var addToPlaylist: () -> Void = {}
    /// Opens the song's album (Now Playing closes).
    var goToAlbum: () -> Void = {}

    var body: some View {
        let song = now.song
        let coverTint = library.art == .tinted ? library.tint : nil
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
                        Text(Self.source(player?.queue?.context, song: song, library: library))
                            .font(Typeface.ui(13, .medium))
                            .foregroundStyle(Palette.secondary.color)
                            .lineLimit(1)
                    }
                    Spacer()
                    Menu {
                        if library.album(song.albumKey) != nil {
                            Button("Go to album", systemImage: "square.stack", action: goToAlbum)
                        }
                        Button("Add to playlist", systemImage: "text.badge.plus", action: addToPlaylist)
                        Button("Queue", systemImage: "list.bullet", action: queue)
                    } label: {
                        Image(systemName: "ellipsis")
                            .font(.system(size: 17, weight: .regular))
                            .foregroundStyle(Palette.secondary.color)
                            .frame(width: 17 * 2.2, height: 17 * 2.2)
                            .contentShape(Rectangle())
                    }
                    .accessibilityLabel("More")
                }
                .padding(.horizontal, 8)
                Spacer(minLength: 6)
                LiveRecord(seed: song.albumKey, tint: library.tint, coverTint: coverTint, playing: now.playing)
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
                    // A song not on the phone yet plays once it has come from the PC: say so, or it looks stuck.
                    let coming = player?.fetching?.id == song.id
                    Text(verbatim: coming ? "Getting it from your PC…" : "\(song.album) · \(song.year)")
                        .font(Typeface.mono(12))
                        .foregroundStyle(coming ? Palette.secondary.color : Palette.faint.color)
                        .lineLimit(1)
                }
                .padding(.horizontal, 24)
                SeekLine(
                    position: now.position, duration: song.duration, loop: library.loop(song.id), tint: library.tint
                ) { player?.seek(to: $0) }
                    .padding(.horizontal, 24)
                    .padding(.top, 8)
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
                    LyricsButton()
                    QuietWord(title: "Queue", action: queue)
                    QuietWord(title: "Add to playlist", action: addToPlaylist)
                }
                .padding(.top, 16)
                .padding(.bottom, 8)
            }
        }
    }
}

extension NowPlayingScreen {
    /// What "Playing from" names: where the list playing came from (the song's album when nothing says).
    static func source(_ context: PlayQueue.Context?, song: Song, library: Library) -> String {
        switch context {
        case .album(let key)?: library.album(key)?.name ?? song.album
        case .artist(let key)?: library.artists.first { $0.key == key }?.name ?? song.artist
        case .songs?: "Songs"
        case .liked?: "Liked songs"
        case .playlist(let id)?: library.playlists.first { $0.id == id }?.name ?? "A playlist"
        case .search?: "Search"
        case .genre(let name)?: name
        case .top?: "Your top songs"
        case .week?: "Your week"
        case nil: song.album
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
