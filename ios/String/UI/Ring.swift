import CoreGraphics
import Foundation

/// The spectrum ring round the record on Now Playing, as String draws it on the PC (native/string-app/src/viz.rs): how
/// the levels follow the music, when a beat throws sparks, and the shapes drawn from them. Pure, so the view can work
/// a second of it out at a time and hand Core Animation the frames, instead of waking for every one.
///
/// Sizes are in units of the record's radius: 1 is the record's edge.
enum Ring {
    static let bands = 64
    static let points = 128
    static let ticks = 96
    /// How far out the ticks start, and the most they reach (a tick is 0.025 long at rest, 0.185 at full).
    static let tickRadius = 1.62
    static let reach = tickRadius + 0.185
    /// The glow fades from 0.9 to 1.9.
    static let glowFrom = 0.9
    static let glowTo = 1.9

    /// The music as the ring shows it.
    struct Levels: Equatable, Sendable {
        /// Each band, quick to rise and slow to fall: the tight ring and the ticks.
        var level = [Double](repeating: 0, count: Ring.bands)
        /// The levels again, slower still: the loose ring.
        var slow = [Double](repeating: 0, count: Ring.bands)
        /// The mean level.
        var energy = 0.0
        /// 1 on a beat, gone a third of a second later.
        var pulse = 0.0
        /// The bass's running average, which a beat must stand out from.
        var average = 0.2
        /// When the last beat landed, on the clock `step` is given.
        var lastBeat = -Double.infinity

        static let rest = Levels()

        /// Nothing left to show: the ring is back to its circle.
        var resting: Bool {
            energy <= 0.002 && pulse == 0
        }

        /// `dt` seconds on, to `time`, with `raw` (the bands measured, 0 to 1) the music meanwhile; nil while paused,
        /// so everything falls back. True when a beat lands. The PC eases once a frame at 60 a second; this is the
        /// same easing for any interval.
        mutating func step(_ raw: [Float]?, dt: Double, time: Double) -> Bool {
            let rise = Ring.ease(0.55, dt)
            let fall = Ring.ease(0.11, dt)
            let follow = Ring.ease(0.06, dt)
            var sum = 0.0
            for i in 0..<Ring.bands {
                var target = 0.0
                if let raw, i < raw.count {
                    let input = Double(min(1, max(0, raw[i])))
                    target = pow(input, 1.5) * (1 + Double(i) / 64 * 0.55)
                }
                level[i] += (target - level[i]) * (target > level[i] ? rise : fall)
                slow[i] += (level[i] - slow[i]) * follow
                sum += level[i]
            }
            energy = sum / Double(Ring.bands)
            let bass = level[0..<5].reduce(0, +) / 5
            average += (bass - average) * Ring.ease(0.02, dt)
            var beat = false
            if raw != nil, bass > 0.28, bass > average * 1.32, time - lastBeat > 0.23 {
                lastBeat = time
                pulse = 1
                beat = true
            }
            pulse = max(0, pulse - dt * 3.2)
            return beat
        }
    }

    /// What a per-frame step of `share` at 60 frames a second adds up to over `dt` seconds.
    static func ease(_ share: Double, _ dt: Double) -> Double {
        1 - pow(1 - share, max(0, dt) * 60)
    }

    /// The glow's strength (its opacity at the record's edge).
    static func glow(_ levels: Levels) -> Double {
        0.06 + levels.energy * 0.22 + levels.pulse * 0.08
    }

    /// How much bigger the record is drawn: it swells a little with the music and on each beat.
    static func swell(_ levels: Levels) -> Double {
        1 + levels.pulse * 0.022 + levels.energy * 0.02
    }

    /// The tight ring's fill and edge opacities.
    static func fill(_ levels: Levels) -> Double {
        0.05 + levels.energy * 0.08
    }

    static func edge(_ levels: Levels) -> Double {
        min(1, 0.55 + levels.energy * 0.4)
    }

    /// The ticks' opacity: the PC lights each by its own level, 0.14 + level × 0.45; here they share the mean, which
    /// is the same light on average.
    static func tickLight(_ levels: Levels) -> Double {
        min(1, 0.14 + levels.energy * 0.45)
    }

    /// The band shown at place `i` of `count` round the circle: bass at the right, treble at the left, the same going
    /// round either way.
    static func mirrored(_ i: Int, count: Int) -> Int {
        min(i, count - i) * 2 * (bands - 1) / count
    }

    /// The ring's 128 points round the centre: the tight ring from the levels, or `outer`, the loose one from the
    /// slow levels. Both turn slowly (opposite ways) and wobble a little, by `time`.
    static func knots(_ levels: Levels, outer: Bool, time t: Double) -> [CGPoint] {
        let (base, amp, rot, wob) = outer ? (1.08, 0.55, -t * 0.035, 2.0) : (1.045, 0.42, t * 0.05, 0.0)
        let source = outer ? levels.slow : levels.level
        let phi = 0.9 * t + wob
        let psi = 0.6 * t
        return (0..<points).map { i in
            let a = 2 * Double.pi * Double(i) / Double(points)
            let b = mirrored(i, count: points)
            let v = 0.85 * source[b] + 0.15 * source[min(b + 1, bands - 1)]
            let wobble = 0.012 * sin(3 * a + phi) + 0.008 * sin(5 * a - psi)
            let r = base * (1 + wobble) + amp * v
            return CGPoint(x: cos(a + rot) * r, y: sin(a + rot) * r)
        }
    }

    /// A smooth closed curve through `knots` (Catmull-Rom, as the PC's canvas path), scaled by `radius` round `centre`.
    static func curve(_ knots: [CGPoint], centre c: CGPoint, radius: CGFloat) -> CGPath {
        let path = CGMutablePath()
        let n = knots.count
        guard n > 2 else { return path }
        func at(_ i: Int) -> CGPoint {
            let k = knots[(i % n + n) % n]
            return CGPoint(x: c.x + k.x * radius, y: c.y + k.y * radius)
        }
        path.move(to: at(0))
        for i in 0..<n {
            let p = at(i)
            let q = at(i + 1)
            let before = at(i - 1)
            let after = at(i + 2)
            path.addCurve(
                to: q,
                control1: CGPoint(x: p.x + (q.x - before.x) / 6, y: p.y + (q.y - before.y) / 6),
                control2: CGPoint(x: q.x - (after.x - p.x) / 6, y: q.y - (after.y - p.y) / 6))
        }
        path.closeSubpath()
        return path
    }

    /// The 96 ticks, turning slowly backwards, each as long as its band is loud; `major` gives every eighth (drawn
    /// brighter), else the rest.
    static func ticks(_ levels: Levels, major: Bool, time t: Double, centre c: CGPoint, radius: CGFloat) -> CGPath {
        let path = CGMutablePath()
        let turn = -t * 0.0175
        for i in 0..<ticks where (i % 8 == 0) == major {
            let a = 2 * Double.pi * Double(i) / Double(ticks) + turn
            let v = levels.level[mirrored(i, count: ticks)]
            let from = CGFloat(tickRadius) * radius
            let to = CGFloat(tickRadius + 0.025 + v * 0.16) * radius
            let dx = CGFloat(cos(a))
            let dy = CGFloat(sin(a))
            path.move(to: CGPoint(x: c.x + dx * from, y: c.y + dy * from))
            path.addLine(to: CGPoint(x: c.x + dx * to, y: c.y + dy * to))
        }
        return path
    }

    /// A spark thrown on a beat: where it starts, how fast it flies out, how quickly it fades, how big it is.
    struct Spark: Equatable, Sendable {
        var angle: Double
        var radius: Double
        var speed: Double
        var decay: Double
        var size: Double

        /// How long it lives.
        var life: Double { 1 / decay }

        /// Where it is `t` seconds after the beat (it drifts round a little as it flies).
        func place(after t: Double) -> CGPoint {
            let a = angle + 0.08 * t
            let r = radius + speed * t
            return CGPoint(x: cos(a) * r, y: sin(a) * r)
        }
    }

    /// The PC's little random number source, so the sparks scatter the same way.
    struct Scatter: Sendable {
        var seed: UInt32 = 0x5232_ad41

        mutating func next() -> Double {
            seed = seed &* 1_664_525 &+ 1_013_904_223
            return Double(seed >> 8) / 16_777_216
        }

        /// The nine sparks of one beat.
        mutating func beat() -> [Spark] {
            (0..<9).map { _ in
                Spark(
                    angle: next() * 2 * .pi, radius: 1.02 + next() * 0.05, speed: 0.18 + next() * 0.35,
                    decay: 0.45 + next() * 0.5, size: 0.6 + next() * 1.5)
            }
        }
    }

    /// A moment of music for the screenshots and the mockups: loud bass, a busy middle, quieter treble, run long enough
    /// that the slow ring has caught up.
    static func still() -> Levels {
        var levels = Levels()
        let raw = (0..<bands).map { i -> Float in
            let x = Double(i) / Double(bands - 1)
            let shape = 0.82 - 0.38 * x + 0.12 * sin(x * 19) + 0.08 * sin(x * 47 + 1)
            return Float(min(1, max(0, shape)))
        }
        for k in 0..<48 {
            _ = levels.step(raw, dt: 1.0 / 24, time: Double(k) / 24)
        }
        levels.pulse = 0
        return levels
    }
}
