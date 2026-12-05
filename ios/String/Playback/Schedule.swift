import Foundation

/// What the player node has been given, in order: for each buffer, the play number it belongs to and the song frame it
/// starts at. The node's sample clock counts frames played since it started, so the playing song and frame follow from
/// it exactly, across a hand-over too.
struct Schedule: Sendable {
    private struct Piece: Sendable {
        /// Frames scheduled before this piece.
        let at: Int64
        let play: Int
        let from: Int64
        let frames: Int64
    }

    private var list: [Piece] = []

    /// Frames scheduled so far, counted from the node's start.
    private(set) var end: Int64 = 0

    /// Pieces still held.
    var pieces: Int { list.count }

    mutating func add(play: Int, from: Int64, frames: Int) {
        guard frames > 0 else {
            return
        }
        list.append(Piece(at: end, play: play, from: from, frames: Int64(frames)))
        end += Int64(frames)
    }

    /// The play number and song frame at `played` frames; past the end, the last frame scheduled.
    func position(at played: Int64) -> (play: Int, frame: Int64)? {
        guard let last = list.last else {
            return nil
        }
        guard played < end else {
            return (last.play, last.from + last.frames - 1)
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
        return (piece.play, piece.from + max(0, played) - piece.at)
    }

    /// What was heard from `from` to `to` played frames, song by song in order: each play number, the frames of it
    /// heard, and the furthest frame of the song reached. Silence after the last piece is no one's.
    func heard(from: Int64, to: Int64) -> [(play: Int, frames: Int64, reached: Int64)] {
        var out: [(play: Int, frames: Int64, reached: Int64)] = []
        for piece in list {
            let start = max(from, piece.at)
            let stop = min(to, piece.at + piece.frames)
            guard stop > start else {
                continue
            }
            let reached = piece.from + stop - piece.at
            if let last = out.last, last.play == piece.play {
                out[out.count - 1] = (piece.play, last.frames + stop - start, max(last.reached, reached))
            } else {
                out.append((piece.play, stop - start, reached))
            }
        }
        return out
    }

    /// Lets go of pieces wholly played before `played`.
    mutating func forget(before played: Int64) {
        list.removeAll { $0.at + $0.frames <= played }
    }
}
