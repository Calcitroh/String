import SwiftUI

/// One song in a list: its number or cover, title and artist, a heart when liked (a tap unlikes it), and its time in
/// mono. A long title is cut short before it can reach the time.
struct SongRow: View {
    enum Lead {
        case number, cover
    }

    let song: Song
    var lead: Lead = .number
    var liked = false
    var current = false
    var showArtist = true
    var tint: Tint = .mono
    var coverTint: Tint?

    var body: some View {
        HStack(spacing: 12) {
            switch lead {
            case .number:
                Group {
                    if current {
                        Image(systemName: "waveform")
                            .font(.system(size: 12, weight: .semibold))
                            .foregroundStyle(tint.rgba.color)
                    } else {
                        Text(verbatim: "\(song.number)")
                            .font(Typeface.mono(12))
                            .foregroundStyle(Palette.faint.color)
                    }
                }
                .frame(width: 22)
            case .cover:
                CoverView(seed: song.albumKey, tint: coverTint)
                    .frame(width: 42, height: 42)
                    .overlay {
                        if current {
                            ZStack {
                                Color.black.opacity(0.55)
                                Image(systemName: "waveform")
                                    .font(.system(size: 14, weight: .semibold))
                                    .foregroundStyle(Palette.text.color)
                                    .shadow(color: .white.opacity(0.45), radius: 4)
                            }
                            .accessibilityLabel("Playing")
                        }
                    }
            }
            VStack(alignment: .leading, spacing: 3) {
                Text(song.title)
                    .font(Typeface.ui(15, .medium))
                    .foregroundStyle((current ? tint.rgba : Palette.text).color)
                    .lineLimit(1)
                if showArtist {
                    Text(song.artist)
                        .font(Typeface.ui(12.5))
                        .foregroundStyle(Palette.muted.color)
                        .lineLimit(1)
                }
            }
            Spacer(minLength: 8)
            if liked {
                // A bigger square for the finger than the heart shows, drawn into the spacing around it.
                HeartButton(song: song.id, liked: true, size: 11, box: 26)
                    .padding(.horizontal, -7)
                    .padding(.vertical, -6)
            }
            Text(clock(song.duration))
                .font(Typeface.mono(12))
                .foregroundStyle(Palette.faint.color)
                .fixedSize()
        }
        .padding(.vertical, 7)
        .contentShape(Rectangle())
    }
}
