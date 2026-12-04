import Foundation

/// What the player node has been given, in order: for each buffer, the queue place it belongs to and the song frame it
/// starts at. The node's sample clock counts frames played since it started, so the playing song and frame follow from
/// it exactly, across a hand-over too.
struct Schedule: Sendable {
    private struct Piece: Sendable {
        /// Frames scheduled before this piece.
        let at: Int64
        let place: Int
        let from: Int64
        let frames: Int64
    }

    private var list: [Piece] = []

    /// Frames scheduled so far, counted from the node's start.
    private(set) var end: Int64 = 0

    /// Pieces still held.
    var pieces: Int { list.count }

    mutating func add(place: Int, from: Int64, frames: Int) {
        guard frames > 0 else {
            return
        }
        list.append(Piece(at: end, place: place, from: from, frames: Int64(frames)))
        end += Int64(frames)
    }

    /// The queue place and song frame at `played` frames; past the end, the last frame scheduled.
    func position(at played: Int64) -> (place: Int, frame: Int64)? {
        guard let last = list.last else {
            return nil
        }
        guard played < end else {
            return (last.place, last.from + last.frames - 1)
        }
        var low = 0
        var high = list.count - 1
        while low < high {
            let mid = (low + high + 1) / 2
            if list[mid].at <= max(0, played) {
                low = mid
            } else {
                high = mid - 1
            }
        }
        let piece = list[low]
        return (piece.place, piece.from + max(0, played) - piece.at)
    }

    /// What was heard from `from` to `to` played frames, song by song in order: each queue place, the frames of it
    /// heard, and the furthest frame of the song reached. Silence after the last piece is no one's.
    func heard(from: Int64, to: Int64) -> [(place: Int, frames: Int64, reached: Int64)] {
        var out: [(place: Int, frames: Int64, reached: Int64)] = []
        for piece in list {
            let start = max(from, piece.at)
            let stop = min(to, piece.at + piece.frames)
            guard stop > start else {
                continue
            }
            let reached = piece.from + stop - piece.at
            if let last = out.last, last.place == piece.place {
                out[out.count - 1] = (piece.place, last.frames + stop - start, max(last.reached, reached))
            } else {
                out.append((piece.place, stop - start, reached))
            }
        }
        return out
    }

    /// Lets go of pieces wholly played before `played`.
    mutating func forget(before played: Int64) {
        list.removeAll { $0.at + $0.frames <= played }
    }
}
