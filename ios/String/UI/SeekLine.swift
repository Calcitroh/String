import SwiftUI

/// Where a touch on the seek line lands in the song.
enum SeekMath {
    /// The second `x` points along a line `width` wide stands for, held to the song; nil when the line or the song has
    /// no length yet.
    static func seconds(at x: CGFloat, width: CGFloat, duration: Double) -> Double? {
        guard width > 0, duration > 0 else {
            return nil
        }
        return min(1, max(0, Double(x / width))) * duration
    }

    /// A step for VoiceOver's swipe up or down: 15 seconds, held to the song.
    static func step(from position: Double, by seconds: Double, duration: Double) -> Double {
        min(max(0, position + seconds), max(0, duration))
    }
}

/// Now Playing's seek line with mono times under it. Drag along it, or tap anywhere on it, to move in the song: the
/// knob and the time follow the finger, and the song moves when it lets go. The line stays a hairline; the place to
/// touch is taller. A loop set on the PC shows as a lit stretch between two marks, named under the line.
struct SeekLine: View {
    let position: Double
    let duration: Double
    var loop: SongLoop?
    var tint: Tint = .mono
    var seek: (Double) -> Void = { _ in }
    /// Where the finger is, in seconds, while it's down.
    @State private var scrub: Double?

    var body: some View {
        let shown = scrub ?? position
        let done = duration > 0 ? min(1, max(0, shown / duration)) : 0
        let knob: CGFloat = scrub == nil ? 9 : 15
        VStack(spacing: -3) {
            GeometryReader { geo in
                let width = geo.size.width
                ZStack(alignment: .leading) {
                    Rectangle().fill(Palette.hair2.color).frame(height: 2)
                    if let span = Self.span(loop, duration: duration) {
                        let from = width * span.a
                        let to = width * span.b
                        Rectangle()
                            .fill(tint.rgba.color.opacity(0.4))
                            .frame(width: max(1, to - from), height: 2)
                            .shadow(color: tint.rgba.color.opacity(0.5), radius: 3)
                            .offset(x: from)
                        ForEach([from, to], id: \.self) { x in
                            Rectangle()
                                .fill(tint.rgba.color.opacity(0.9))
                                .frame(width: 1.5, height: 10)
                                .offset(x: x - 0.75)
                        }
                    }
                    Rectangle().fill(Palette.text.color).frame(width: width * done, height: 2)
                    Circle()
                        .fill(Palette.text.color)
                        .frame(width: knob, height: knob)
                        .shadow(color: .white.opacity(0.5), radius: 4)
                        .offset(x: width * done - knob / 2)
                }
                .frame(maxHeight: .infinity)
                .contentShape(Rectangle())
                .gesture(
                    DragGesture(minimumDistance: 0)
                        .onChanged { drag in
                            scrub = SeekMath.seconds(at: drag.location.x, width: width, duration: duration)
                        }
                        .onEnded { drag in
                            if let to = SeekMath.seconds(at: drag.location.x, width: width, duration: duration) {
                                seek(to)
                            }
                            scrub = nil
                        })
            }
            .frame(height: 32)
            HStack {
                Text(clock(shown))
                Spacer()
                if let loop, Self.span(loop, duration: duration) != nil {
                    Text(verbatim: "LOOP \(clock(loop.a))–\(clock(loop.b ?? duration))")
                        .foregroundStyle(tint.rgba.color.opacity(0.8))
                    Spacer()
                }
                Text(clock(duration))
            }
            .font(Typeface.mono(11))
            .foregroundStyle(Palette.faint.color)
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("Position")
        .accessibilityValue(
            "\(clock(position)) of \(clock(duration))"
                + (loop.map { ", looping \(clock($0.a)) to \(clock($0.b ?? duration))" } ?? ""))
        .accessibilityAdjustableAction { direction in
            switch direction {
            case .increment: seek(SeekMath.step(from: position, by: 15, duration: duration))
            case .decrement: seek(SeekMath.step(from: position, by: -15, duration: duration))
            @unknown default: break
            }
        }
    }

    /// The loop as shares of the line, or nil without one (or a song with no length yet).
    static func span(_ loop: SongLoop?, duration: Double) -> (a: CGFloat, b: CGFloat)? {
        guard let loop, duration > 0 else { return nil }
        let a = min(1, max(0, loop.a / duration))
        let b = min(1, max(0, (loop.b ?? duration) / duration))
        return b > a ? (CGFloat(a), CGFloat(b)) : nil
    }
}
