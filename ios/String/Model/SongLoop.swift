import Foundation

/// A song's loop, as set on the PC (right-click on String's seek bar): from `a` seconds to `b`, or to the song's end.
/// String on the PC sends only loops a second long or more.
struct SongLoop: Codable, Equatable, Sendable {
    var a: Double
    var b: Double?

    /// The loop in frames of a song `frames` long (0 when its length isn't known yet), or nil when it's under a
    /// second there.
    func frames(rate: Double, of frames: Int64) -> (a: Int64, b: Int64?)? {
        let length = frames > 0 ? frames : Int64.max
        let start = min(max(0, Int64((a * rate).rounded())), length)
        let end = b.map { min(max(0, Int64(($0 * rate).rounded())), length) } ?? (frames > 0 ? frames : nil)
        if let end, Double(end - start) < rate {
            return nil
        }
        return (start, end)
    }
}
