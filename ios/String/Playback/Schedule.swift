import Foundation

/// What the player node has been given, in order.
struct Schedule: Sendable {
    private(set) var end: Int64 = 0
    var pieces: Int { 0 }

    mutating func add(place: Int, from: Int64, frames: Int) {}

    func position(at played: Int64) -> (place: Int, frame: Int64)? { nil }

    mutating func forget(before played: Int64) {}
}
