import SwiftUI

/// String's record: a dark disc with fine grooves and a sheen, the cover as its label, and, on Now Playing, the ring of
/// ticks around it. While `turning`, the label turns as the PC's does; the grooves and the sheen stay put, as light on a
/// real record does.
struct Record: View {
    let seed: String
    var tint: Tint?
    var ticks = false
    var turning = false

    var body: some View {
        GeometryReader { geo in
            let side = min(geo.size.width, geo.size.height)
            let disc = side * (ticks ? 0.74 : 1)
            ZStack {
                if ticks {
                    TickRing()
                        .frame(width: side, height: side)
                    Circle()
                        .strokeBorder(Color.white.opacity(0.32), lineWidth: 1)
                        .frame(width: disc * 1.05, height: disc * 1.05)
                        .shadow(color: Color.white.opacity(0.35), radius: 6)
                }
                Grooves()
                    .frame(width: disc, height: disc)
                Circle()
                    .fill(
                        AngularGradient(
                            gradient: Gradient(colors: [
                                .white.opacity(0), .white.opacity(0.07), .white.opacity(0), .white.opacity(0),
                                .white.opacity(0.05), .white.opacity(0),
                            ]),
                            center: .center, angle: .degrees(-30)))
                    .frame(width: disc, height: disc)
                TurningCover(seed: seed, tint: tint, turning: turning)
                    .frame(width: disc * 0.36, height: disc * 0.36)
                    .overlay(Circle().strokeBorder(Color.black.opacity(0.6), lineWidth: 1))
                Circle()
                    .fill(Palette.deep.color)
                    .frame(width: max(3, disc * 0.035), height: max(3, disc * 0.035))
                    .overlay(Circle().strokeBorder(Palette.hair2.color, lineWidth: 0.5))
            }
            .frame(width: geo.size.width, height: geo.size.height)
        }
        .aspectRatio(1, contentMode: .fit)
    }
}

/// The label: the album's cover (or its pattern) at the size it's drawn, turning.
private struct TurningCover: View {
    let seed: String
    let tint: Tint?
    let turning: Bool
    @Environment(CoverStore.self) private var covers: CoverStore?
    @Environment(\.displayScale) private var scale
    @State private var image: CGImage?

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
            TurningLabel(image: image, turning: turning)
                .task(id: request) {
                    let made = await CoverCache.shared.image(
                        seed: seed, file: request.file, pixels: pixels, tint: tint)
                    if let made, !Task.isCancelled {
                        image = made
                    }
                }
        }
    }
}

/// The disc and its grooves.
private struct Grooves: View {
    var body: some View {
        Canvas { ctx, size in
            let r = min(size.width, size.height) / 2
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            let disc = CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)
            ctx.fill(Path(ellipseIn: disc), with: .color(RGBA(15, 15, 17).color))
            var g = r * 0.96
            var k = 0
            let step = max(1.4, r / 70)
            while g > r * 0.4 {
                let ring = CGRect(x: c.x - g, y: c.y - g, width: g * 2, height: g * 2)
                let opacity = k % 4 == 0 ? 0.075 : 0.035
                ctx.stroke(Path(ellipseIn: ring), with: .color(.white.opacity(opacity)), lineWidth: 0.6)
                g -= step
                k += 1
            }
            ctx.stroke(Path(ellipseIn: disc.insetBy(dx: 0.5, dy: 0.5)), with: .color(.white.opacity(0.2)), lineWidth: 1)
        }
    }
}

/// The ring of ticks around the record on Now Playing: 120 of them, every tenth longer, like a dial.
private struct TickRing: View {
    var body: some View {
        Canvas { ctx, size in
            let r = min(size.width, size.height) / 2
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            for i in 0..<120 {
                let a = CGFloat(i) / 120 * 2 * .pi - .pi / 2
                let long = i % 10 == 0
                let inner = r * (long ? 0.86 : 0.9)
                let outer = r * 0.96
                var p = Path()
                p.move(to: CGPoint(x: c.x + cos(a) * inner, y: c.y + sin(a) * inner))
                p.addLine(to: CGPoint(x: c.x + cos(a) * outer, y: c.y + sin(a) * outer))
                ctx.stroke(p, with: .color(Palette.text.color.opacity(long ? 0.5 : 0.2)), lineWidth: long ? 1.4 : 1)
            }
        }
    }
}
