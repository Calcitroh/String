import QuartzCore
import SwiftUI
import UIKit

/// How String's record turns on the PC (viz.rs `step`): up to 40° a second while playing, gathering speed at a rate of
/// 1.6 and coasting to a stop at 0.9 after a pause, so a stop takes about five seconds and some 44°.
enum Spin {
    static let speed = 40.0
    static let rise = 1.6
    static let fall = 0.9

    /// Where the label is (degrees) and how fast it turns (degrees a second).
    struct Motion: Equatable, Sendable {
        var angle: Double
        var velocity: Double

        static let rest = Motion(angle: 0, velocity: 0)
    }

    /// `t` seconds on from `from`, the speed easing towards `target` at `rate` (exactly what the PC's per-frame step
    /// adds up to).
    static func after(_ t: Double, from: Motion, target: Double, rate: Double) -> Motion {
        let e = exp(-rate * t)
        return Motion(
            angle: from.angle + target * t + (from.velocity - target) * (1 - e) / rate,
            velocity: target + (from.velocity - target) * e)
    }

    /// The angles, in radians, ten times a second over `span` seconds: what Core Animation follows while the speed
    /// changes.
    static func steps(from: Motion, target: Double, rate: Double, over span: Double) -> [Double] {
        let count = Int((span * 10).rounded())
        return (0...count).map { after(Double($0) / 10, from: from, target: target, rate: rate).angle * .pi / 180 }
    }
}

/// The record's label, turning. Core Animation turns it in the system's renderer, so the app doesn't wake for each
/// frame; the frame rate is held to 60 even on a 120 Hz screen. With Reduce Motion on, it stays still.
struct TurningLabel: UIViewRepresentable {
    let image: CGImage?
    let turning: Bool

    func makeUIView(context: Context) -> LabelView {
        LabelView()
    }

    func updateUIView(_ view: LabelView, context: Context) {
        view.show(image)
        view.turn(turning && !context.environment.accessibilityReduceMotion)
    }
}

final class LabelView: UIView {
    private let label = CALayer()
    /// The motion when it last changed, and when (media time), heading for `target` at `rate`.
    private var motion = Spin.Motion.rest
    private var since = CACurrentMediaTime()
    private var target = 0.0
    private var rate = Spin.fall
    private var shown: CGImage?

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        label.masksToBounds = true
        label.contentsGravity = .resizeAspectFill
        layer.addSublayer(label)
        NotificationCenter.default.addObserver(
            self, selector: #selector(cameBack), name: UIApplication.willEnterForegroundNotification, object: nil)
    }

    required init?(coder: NSCoder) {
        fatalError("not used")
    }

    @objc private func cameBack() {
        animate()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        label.bounds = CGRect(origin: .zero, size: bounds.size)
        label.position = CGPoint(x: bounds.midX, y: bounds.midY)
        label.cornerRadius = min(bounds.width, bounds.height) / 2
        CATransaction.commit()
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil {
            animate()
        }
    }

    /// A new picture fades in over the old one (Core Animation's own quarter second).
    func show(_ image: CGImage?) {
        guard let image, image !== shown else { return }
        shown = image
        label.contents = image
    }

    func turn(_ on: Bool) {
        let goal = on ? Spin.speed : 0
        guard goal != target else { return }
        let now = CACurrentMediaTime()
        motion = Spin.after(now - since, from: motion, target: target, rate: rate)
        since = now
        target = goal
        rate = on ? Spin.rise : Spin.fall
        animate()
    }

    /// Lays the turn out from where the label is now: a ramp while the speed changes, then (playing) one steady turn
    /// every nine seconds, repeated. Called again after the app comes back, when iOS may have dropped the animations.
    private func animate() {
        let now = CACurrentMediaTime()
        motion = Spin.after(now - since, from: motion, target: target, rate: rate)
        motion.angle = motion.angle.truncatingRemainder(dividingBy: 360)
        since = now
        label.removeAllAnimations()
        let span = target > 0 ? 3.5 : 6.0
        let steps = Spin.steps(from: motion, target: target, rate: rate, over: span)
        CATransaction.begin()
        CATransaction.setDisableActions(true)
        label.transform = CATransform3DMakeRotation(steps.last ?? 0, 0, 0, 1)
        CATransaction.commit()
        guard abs(motion.velocity) > 0.05 || target > 0, window != nil else { return }
        let begin = label.convertTime(now, from: nil)
        let frames = CAFrameRateRange(minimum: 30, maximum: 60, preferred: 60)

        let ramp = CAKeyframeAnimation(keyPath: "transform.rotation.z")
        ramp.values = steps
        ramp.duration = span
        ramp.beginTime = begin
        ramp.fillMode = .forwards
        ramp.isRemovedOnCompletion = false
        ramp.preferredFrameRateRange = frames
        label.add(ramp, forKey: "ramp")

        guard target > 0, let from = steps.last else { return }
        let steady = CABasicAnimation(keyPath: "transform.rotation.z")
        steady.fromValue = from
        steady.toValue = from + 2 * .pi
        steady.duration = 360 / Spin.speed
        steady.repeatCount = .infinity
        steady.beginTime = begin + span
        steady.isRemovedOnCompletion = false
        steady.preferredFrameRateRange = frames
        label.add(steady, forKey: "steady")
    }
}
