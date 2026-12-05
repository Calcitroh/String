import Foundation

/// The PC sends parsed lines in playback order. An unsearched reply may already have plain words.
struct SongLyrics: Codable, Equatable, Sendable {
    enum Status: String, Codable, Sendable {
        case synced, plain, none, unsearched, looking
    }

    struct Line: Codable, Equatable, Sendable {
        let t: Double?
        let text: String
    }

    let status: Status
    let lines: [Line]
    var shift: Double

    init(status: Status, lines: [Line] = [], shift: Double = 0) {
        self.status = status
        self.lines = lines
        self.shift = shift
    }

    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: CodingKeys.self)
        status = try box.decode(Status.self, forKey: .status)
        if status == .looking {
            lines = []
            shift = 0
            return
        }
        lines = try box.decode([Line].self, forKey: .lines)
        shift = try box.decode(Double.self, forKey: .shift)
        guard status != .none || lines.isEmpty,
              (status != .synced && status != .plain) || !lines.isEmpty else {
            throw DecodingError.dataCorruptedError(forKey: .lines, in: box, debugDescription: "Missing or unexpected words")
        }
        if status == .synced {
            var previous = -Double.infinity
            for line in lines {
                guard let time = line.t, time >= previous else {
                    throw DecodingError.dataCorruptedError(forKey: .lines, in: box, debugDescription: "Unordered times")
                }
                previous = time
            }
        }
    }

    func lit(at position: Double) -> Int? {
        guard status == .synced else { return nil }
        let time = position + 0.15 - shift
        var low = 0
        var high = lines.count
        while low < high {
            let mid = low + (high - low) / 2
            if let t = lines[mid].t, t <= time {
                low = mid + 1
            } else {
                high = mid
            }
        }
        return low == 0 ? nil : low - 1
    }

    func seekTime(for index: Int) -> Double? {
        guard status == .synced, lines.indices.contains(index), let t = lines[index].t else { return nil }
        return max(0, t + shift)
    }
}
