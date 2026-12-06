import QuartzCore
import SwiftUI
import UIKit

/// Now Playing's hero, as String draws it on the PC: the record with the spectrum ring round it. Two rings follow the
/// music, mirrored round the record (bass to the right, treble to the left); ticks grow with each band; sparks fly on
/// the beats; the record swells a little with them and turns while it plays.
///
/// For the battery, Core Animation draws it: about twice a second the view works out the next second of frames from
/// the bands the player measured as it read the song ahead, and hands them over; the app sleeps in between. Nothing is
/// measured or drawn with the app in the background or the screen locked. Paused, the ring settles back to its circle
/// and everything stops. Reduce Motion keeps it still; Low Power Mode draws 30 frames a second and no sparks.
struct LiveRecord: View {
    let seed: String
    /// The ring's colour: the PC's tint.
    let tint: Tint
    /// The label's colour treatment (nil: the cover as it is).
    let coverTint: Tint?
    let playing: Bool
    @Environment(PlayerEngine.self) private var player: PlayerEngine?
    @Environment(CoverStore.self) private var covers: CoverStore?
    @Environment(\.displayScale) private var scale
    @Environment(\.accessibilityReduceMotion) private var still
    /// Control Center or a call over the app leaves it inactive: nothing to draw for, so nothing is measured.
    @Environment(\.scenePhase) private var phase
    @State private var image: CGImage?

    private struct Request: Equatable {
        let seed: String
        let tint: Tint?
        let file: URL?
        let pixels: Int
    }

    /// Where the ring hears the music: the bands the player measured (none in the mockups).
    private var feed: BandFeed? {
        guard let player else { return nil }
        return { count in player.bands(ahead: count) }
    }

    /// The label's picture for a record `side` points wide, at the screen's pixels.
    private func request(side: CGFloat) -> Request {
        let label = side / CGFloat(Ring.reach) * 0.36
        let pixels = Int(min(CGFloat(Covers.coverPixels), max(1, (label * scale).rounded(.up))))
        return Request(seed: seed, tint: coverTint, file: covers?.file(seed: seed), pixels: pixels)
    }

    private func load(_ request: Request) async {
        let made = await CoverCache.shared.image(
            seed: request.seed, file: request.file, pixels: request.pixels, tint: request.tint)
        if let made, !Task.isCancelled {
            image = made
        }
    }

    var body: some View {
        GeometryReader { geo in
            let ask = request(side: min(geo.size.width, geo.size.height))
            // The ring and the label turn only while the music is heard: not while a song is on its way from the PC.
            RingRecordView(
                image: image, tint: tint, playing: playing && player?.soundOn != false, still: still,
                sample: player == nil, feed: feed)
                .frame(width: geo.size.width, height: geo.size.height)
                .task(id: ask) { await load(ask) }
        }
        .aspectRatio(1, contentMode: .fit)
        .accessibilityHidden(true)
        .onAppear { player?.wantsBands = !still && phase == .active }
        .onDisappear { player?.wantsBands = false }
        .onChange(of: still) { _, now in player?.wantsBands = !now && phase == .active }
        .onChange(of: phase) { _, now in player?.wantsBands = !still && now == .active }
    }
}

/// Asks the player for the next `count` measurements of the music: when the first is heard, and the bands of each.
typealias BandFeed = @MainActor (Int) -> (start: Date, frames: [[Float]])

private struct RingRecordView: UIViewRepresentable {
    let image: CGImage?
    let tint: Tint
    let playing: Bool
    let still: Bool
    let sample: Bool
    let feed: BandFeed?

    func makeUIView(context: Context) -> RingView {
        RingView()
    }

    func updateUIView(_ view: RingView, context: Context) {
        view.feed = feed
        view.update(image: image, tint: tint, playing: playing, still: still, sample: sample)
    }
}

/// The record and its ring in Core Animation layers. Sizes follow `Ring`: the record's radius is the unit, and the
/// view is as wide as the ticks reach at their longest.
final class RingView: UIView {
    var feed: BandFeed?

    /// Frames handed over at a time (24 a second) and how often: each batch reaches past the next.
    private static let ahead = 22
    private static let every = 0.5
    private static let hop = 1.0 / 24

    private let glow = CAGradientLayer()
    private let outer = CAShapeLayer()
    private let halo = CAShapeLayer()
    private let inner = CAShapeLayer()
    private let minor = CAShapeLayer()
    private let major = CAShapeLayer()
    private let sparks = CALayer()
    private var pool: [CALayer] = []
    private var nextSpark = 0
    private let disc = UIView()
    private let shade = CAGradientLayer()
    private let grooves = GroovesLayer()
    private let sheen = CAGradientLayer()
    private let label = LabelView()
    private let rim = CAShapeLayer()
    private let spindle = CAShapeLayer()

    private var tint = Tint.mono
    private var playing = false
    private var still = false
    private var sample = true
    private var active = true
    private var laidOut = CGRect.zero

    /// What the ring shows over the frames handed over last: the levels at each moment (media time) and the bands
    /// heard from then to the next; the last entry holds.
    private struct Planned {
        let media: CFTimeInterval
        let levels: Ring.Levels
        let raw: [Float]?
    }

    private var plan: [Planned] = []
    private var ticking: Task<Void, Never>?
    private var scatter = Ring.Scatter()
    private var lastSpark = -Double.infinity
    private var waiting: [(spark: CALayer, begin: CFTimeInterval)] = []

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        clipsToBounds = false
        active = UIApplication.shared.applicationState != .background
        glow.type = .radial
        glow.startPoint = CGPoint(x: 0.5, y: 0.5)
        glow.endPoint = CGPoint(x: 1, y: 1)
        glow.locations = [0, NSNumber(value: Ring.glowFrom / Ring.glowTo), 1]
        for shape in [outer, halo, inner, minor, major] {
            shape.fillColor = nil
            shape.lineCap = .butt
            shape.lineJoin = .round
        }
        outer.lineWidth = 1
        halo.lineWidth = 11
        inner.lineWidth = 1.6
        minor.lineWidth = 1
        major.lineWidth = 1
        for layer in [glow, outer, halo, inner, minor, major, sparks] as [CALayer] {
            self.layer.addSublayer(layer)
        }
        pool = (0..<90).map { _ in
            let spark = CALayer()
            spark.opacity = 0
            sparks.addSublayer(spark)
            return spark
        }

        shade.type = .radial
        shade.startPoint = CGPoint(x: 0.5, y: 0.5)
        shade.endPoint = CGPoint(x: 1, y: 1)
        // The PC's sleeve shadow (viz.rs `disc`): black from 0.86 of the radius out to 1.5, a little below centre.
        let stops: [(Double, Double)] = [(0, 0.686), (0.86, 0.686), (1.02, 0.51), (1.15, 0.243), (1.32, 0.051), (1.5, 0)]
        shade.locations = stops.map { NSNumber(value: $0.0 / 1.5) }
        shade.colors = stops.map { CGColor(gray: 0, alpha: $0.1) }
        sheen.type = .conic
        sheen.startPoint = CGPoint(x: 0.5, y: 0.5)
        sheen.endPoint = CGPoint(x: 0.5 + cos(-Double.pi / 6) * 0.5, y: 0.5 + sin(-Double.pi / 6) * 0.5)
        sheen.colors = [0, 0.07, 0, 0, 0.05, 0].map { CGColor(gray: 1, alpha: $0) }
        sheen.masksToBounds = true
        rim.fillColor = nil
        rim.strokeColor = CGColor(gray: 0, alpha: 0.6)
        rim.lineWidth = 1
        spindle.fillColor = Self.color(Palette.deep, 1)
        spindle.strokeColor = Self.color(Palette.hair2, 1)
        spindle.lineWidth = 0.5
        disc.isUserInteractionEnabled = false
        disc.clipsToBounds = false
        disc.layer.addSublayer(shade)
        disc.layer.addSublayer(grooves)
        disc.layer.addSublayer(sheen)
        disc.addSubview(label)
        disc.layer.addSublayer(rim)
        disc.layer.addSublayer(spindle)
        addSubview(disc)
        recolour()

        let centre = NotificationCenter.default
        centre.addObserver(self, selector: #selector(away), name: UIApplication.willResignActiveNotification, object: nil)
        centre.addObserver(self, selector: #selector(back), name: UIApplication.didBecomeActiveNotification, object: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    func update(image: CGImage?, tint: Tint, playing: Bool, still: Bool, sample: Bool) {
        label.show(image)
        label.turn(playing && !still && !sample)
        let recoloured = tint != self.tint
        let changed = recoloured || playing != self.playing || still != self.still || sample != self.sample
        self.tint = tint
        self.playing = playing
        self.still = still
        self.sample = sample
        if recoloured {
            recolour()
        }
        if changed {
            refresh()
        }
    }

    // MARK: Size

    private var centre: CGPoint {
        CGPoint(x: bounds.midX, y: bounds.midY)
    }

    /// The record's radius.
    private var radius: CGFloat {
        min(bounds.width, bounds.height) / CGFloat(2 * Ring.reach)
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        guard bounds != laidOut else { return }
        laidOut = bounds
        let c = centre
        let r = radius
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        let g = r * CGFloat(Ring.glowTo)
        glow.frame = CGRect(x: c.x - g, y: c.y - g, width: g * 2, height: g * 2)
        for layer in [outer, halo, inner, minor, major, sparks] as [CALayer] {
            layer.frame = bounds
        }
        disc.bounds = CGRect(x: 0, y: 0, width: r * 2, height: r * 2)
        disc.center = c
        let s = r * 1.5
        shade.frame = CGRect(x: r - s, y: r - s + r * 0.12, width: s * 2, height: s * 2)
        grooves.frame = disc.bounds
        grooves.contentsScale = traitCollection.displayScale
        grooves.setNeedsDisplay()
        sheen.frame = disc.bounds
        sheen.cornerRadius = r
        let l = r * 0.36
        label.frame = CGRect(x: r - l, y: r - l, width: l * 2, height: l * 2)
        rim.path = CGPath(ellipseIn: label.frame, transform: nil)
        let d = max(1.5, r * 0.035)
        spindle.path = CGPath(ellipseIn: CGRect(x: r - d, y: r - d, width: d * 2, height: d * 2), transform: nil)
        CATransaction.commit()
        plan.removeAll()
        refresh()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        refresh()
    }

    @objc private func away() {
        active = false
        stopTicking()
        dropWaitingSparks(after: CACurrentMediaTime())
    }

    @objc private func back() {
        active = true
        refresh()
    }

    // MARK: Colours

    private static func color(_ rgba: RGBA, _ alpha: Double) -> CGColor {
        CGColor(
            srgbRed: CGFloat(rgba.r) / 255, green: CGFloat(rgba.g) / 255, blue: CGFloat(rgba.b) / 255,
            alpha: CGFloat(alpha) * CGFloat(rgba.a) / 255)
    }

    private func light(_ alpha: Double) -> CGColor {
        Self.color(tint.rgba, alpha)
    }

    private func recolour() {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        glow.colors = [light(1), light(1), light(0)]
        outer.strokeColor = light(0.22)
        halo.strokeColor = light(0.05)
        minor.strokeColor = light(1)
        major.strokeColor = light(0.4)
        for spark in pool {
            spark.backgroundColor = light(1)
        }
        CATransaction.commit()
    }

    // MARK: Frames

    /// Playing and in view, with bands to show.
    private var live: Bool {
        playing && active && window != nil && !still && !sample && feed != nil
    }

    /// The ring's levels at `now`, following the frames handed over last.
    private func levels(at now: CFTimeInterval) -> Ring.Levels {
        guard let i = plan.lastIndex(where: { $0.media <= now }) else {
            return plan.first?.levels ?? .rest
        }
        let entry = plan[i]
        guard i < plan.count - 1 else { return entry.levels }
        var levels = entry.levels
        _ = levels.step(entry.raw, dt: now - entry.media, time: now)
        return levels
    }

    /// Works out the frames from now on and hands them to Core Animation: the music measured ahead while it plays,
    /// else the ring settling back to its circle.
    private func refresh() {
        guard radius > 0 else { return }
        let now = CACurrentMediaTime()
        if sample {
            show(Ring.still(), at: now)
            stopTicking()
            return
        }
        var state = levels(at: now)
        var frames: [(media: CFTimeInterval, levels: Ring.Levels)] = [(now, state)]
        var planned: [Planned] = []
        var beats: [CFTimeInterval] = []
        if live, let feed {
            let got = feed(Self.ahead)
            let start = now + got.start.timeIntervalSinceNow
            var t = now
            for (k, raw) in got.frames.enumerated() {
                let end = start + Double(k + 1) * Self.hop
                guard end > t + 0.002 else { continue }
                planned.append(Planned(media: t, levels: state, raw: raw))
                if state.step(raw, dt: end - t, time: end) {
                    beats.append(end)
                }
                t = end
                frames.append((t, state))
            }
        }
        if frames.count == 1 {
            // Nothing measured: paused, or waiting for the song. Everything falls back to its circle.
            var t = now
            while !state.resting, t - now < 4 {
                planned.append(Planned(media: t, levels: state, raw: nil))
                t += Self.hop
                _ = state.step(nil, dt: Self.hop, time: t)
                frames.append((t, state))
            }
            dropWaitingSparks(after: now)
        }
        planned.append(Planned(media: frames[frames.count - 1].media, levels: state, raw: nil))
        plan = planned
        if still {
            show(.rest, at: now)
        } else {
            lay(frames)
            if !ProcessInfo.processInfo.isLowPowerModeEnabled {
                for beat in beats where beat > lastSpark + 0.001 {
                    lastSpark = beat
                    throwSparks(at: beat)
                }
            }
        }
        if live {
            startTicking()
        } else {
            stopTicking()
        }
    }

    private func startTicking() {
        guard ticking == nil else { return }
        ticking = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(Self.every), tolerance: .seconds(0.08))
                guard !Task.isCancelled, let self else { return }
                self.refresh()
            }
        }
    }

    private func stopTicking() {
        ticking?.cancel()
        ticking = nil
    }

    /// The ring as it is at one moment, still.
    private func show(_ levels: Ring.Levels, at time: CFTimeInterval) {
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        stopAnimating()
        apply(levels, time: time)
        CATransaction.commit()
    }

    private static let keys = ["path", "fillColor", "strokeColor", "opacity", "transform.scale"]

    private func stopAnimating() {
        for layer in [glow, outer, halo, inner, minor, major, disc.layer] as [CALayer] {
            for key in Self.keys {
                layer.removeAnimation(forKey: key)
            }
        }
    }

    /// Sets each layer to one moment's look.
    private func apply(_ levels: Ring.Levels, time: CFTimeInterval) {
        let c = centre
        let r = radius
        let ring = Ring.curve(Ring.knots(levels, outer: false, time: time), centre: c, radius: r)
        inner.path = ring
        halo.path = ring
        outer.path = Ring.curve(Ring.knots(levels, outer: true, time: time), centre: c, radius: r)
        minor.path = Ring.ticks(levels, major: false, time: time, centre: c, radius: r)
        major.path = Ring.ticks(levels, major: true, time: time, centre: c, radius: r)
        inner.fillColor = light(Ring.fill(levels))
        inner.strokeColor = light(Ring.edge(levels))
        minor.opacity = Float(Ring.tickLight(levels))
        glow.opacity = Float(Ring.glow(levels))
        let swell = Ring.swell(levels)
        disc.layer.setValue(swell, forKeyPath: "transform.scale")
    }

    /// Hands a run of moments to Core Animation, which moves smoothly from each to the next.
    private func lay(_ frames: [(media: CFTimeInterval, levels: Ring.Levels)]) {
        guard let first = frames.first, let last = frames.last else { return }
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        apply(last.levels, time: last.media)
        let span = last.media - first.media
        guard frames.count > 1, span > 0 else {
            stopAnimating()
            CATransaction.commit()
            return
        }
        let times = frames.map { NSNumber(value: ($0.media - first.media) / span) }
        let c = centre
        let r = radius
        let low = ProcessInfo.processInfo.isLowPowerModeEnabled
        let rate =
            low
            ? CAFrameRateRange(minimum: 24, maximum: 30, preferred: 30)
            : CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)
        func run(_ layer: CALayer, _ key: String, _ values: [Any]) {
            let animation = CAKeyframeAnimation(keyPath: key)
            animation.values = values
            animation.keyTimes = times
            animation.duration = span
            animation.beginTime = layer.convertTime(first.media, from: nil)
            animation.calculationMode = .linear
            animation.preferredFrameRateRange = rate
            layer.add(animation, forKey: key)
        }
        let rings = frames.map { Ring.curve(Ring.knots($0.levels, outer: false, time: $0.media), centre: c, radius: r) }
        run(inner, "path", rings)
        run(halo, "path", rings)
        run(outer, "path", frames.map { Ring.curve(Ring.knots($0.levels, outer: true, time: $0.media), centre: c, radius: r) })
        run(minor, "path", frames.map { Ring.ticks($0.levels, major: false, time: $0.media, centre: c, radius: r) })
        run(major, "path", frames.map { Ring.ticks($0.levels, major: true, time: $0.media, centre: c, radius: r) })
        run(inner, "fillColor", frames.map { light(Ring.fill($0.levels)) })
        run(inner, "strokeColor", frames.map { light(Ring.edge($0.levels)) })
        run(minor, "opacity", frames.map { Ring.tickLight($0.levels) })
        run(glow, "opacity", frames.map { Ring.glow($0.levels) })
        run(disc.layer, "transform.scale", frames.map { Ring.swell($0.levels) })
        CATransaction.commit()
    }

    // MARK: Sparks

    /// The nine sparks of a beat, flying out from the record's edge and fading.
    private func throwSparks(at beat: CFTimeInterval) {
        let c = centre
        let r = radius
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        for spark in scatter.beat() {
            let layer = pool[nextSpark]
            nextSpark = (nextSpark + 1) % pool.count
            let size = CGFloat(spark.size)
            layer.bounds = CGRect(x: 0, y: 0, width: size * 2, height: size * 2)
            layer.cornerRadius = size
            func at(_ t: Double) -> CGPoint {
                let p = spark.place(after: t)
                return CGPoint(x: c.x + p.x * r, y: c.y + p.y * r)
            }
            layer.position = at(0)
            let fly = CAKeyframeAnimation(keyPath: "position")
            fly.values = (0...4).map { NSValue(cgPoint: at(spark.life * Double($0) / 4)) }
            let fade = CABasicAnimation(keyPath: "opacity")
            fade.fromValue = 0.8
            fade.toValue = 0
            let group = CAAnimationGroup()
            group.animations = [fly, fade]
            group.duration = spark.life
            group.beginTime = layer.convertTime(beat, from: nil)
            group.preferredFrameRateRange = CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)
            layer.add(group, forKey: "spark")
            waiting.append((layer, beat))
        }
        CATransaction.commit()
        let now = CACurrentMediaTime()
        waiting.removeAll { $0.begin < now - 3 }
    }

    /// Takes back sparks waiting for a beat that won't come now (the song paused or moved).
    private func dropWaitingSparks(after now: CFTimeInterval) {
        for entry in waiting where entry.begin > now {
            entry.spark.removeAnimation(forKey: "spark")
        }
        waiting.removeAll()
        lastSpark = min(lastSpark, now)
    }
}

/// The disc and its fine grooves, drawn once for its size.
private final class GroovesLayer: CALayer {
    override init() {
        super.init()
        needsDisplayOnBoundsChange = true
    }

    override init(layer: Any) {
        super.init(layer: layer)
    }

    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    override func draw(in ctx: CGContext) {
        let r = min(bounds.width, bounds.height) / 2
        guard r > 0 else { return }
        let c = CGPoint(x: bounds.midX, y: bounds.midY)
        let disc = CGRect(x: c.x - r, y: c.y - r, width: r * 2, height: r * 2)
        ctx.setFillColor(CGColor(srgbRed: 15 / 255, green: 15 / 255, blue: 17 / 255, alpha: 1))
        ctx.fillEllipse(in: disc)
        ctx.setLineWidth(0.6)
        var g = r * 0.96
        var k = 0
        let step = max(1.4, r / 70)
        while g > r * 0.4 {
            ctx.setStrokeColor(CGColor(gray: 1, alpha: k % 4 == 0 ? 0.075 : 0.035))
            ctx.strokeEllipse(in: CGRect(x: c.x - g, y: c.y - g, width: g * 2, height: g * 2))
            g -= step
            k += 1
        }
        ctx.setLineWidth(1)
        ctx.setStrokeColor(CGColor(gray: 1, alpha: 0.2))
        ctx.strokeEllipse(in: disc.insetBy(dx: 0.5, dy: 0.5))
    }
}
