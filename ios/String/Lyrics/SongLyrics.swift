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
    /// String on the PC's translation of each line, when it has translated these words (Translate in its Lyrics):
    /// one per line, nil where a line has none. The phone only shows what the PC already made.
    let tr: [String?]?

    init(status: Status, lines: [Line] = [], shift: Double = 0, tr: [String?]? = nil) {
        self.status = status
        self.lines = lines
        self.shift = shift
        self.tr = tr?.count == lines.count ? tr : nil
    }

    init(from decoder: Decoder) throws {
        let box = try decoder.container(keyedBy: CodingKeys.self)
        status = try box.decode(Status.self, forKey: .status)
        if status == .looking {
            lines = []
            shift = 0
            tr = nil
            return
        }
        lines = try box.decode([Line].self, forKey: .lines)
        shift = try box.decode(Double.self, forKey: .shift)
        // A translation that doesn't fit the words line for line is left out, never shown against the wrong lines.
        let tr = try? box.decodeIfPresent([String?].self, forKey: .tr)
        self.tr = tr?.count == lines.count ? tr : nil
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

    /// Line `i`'s translation, when there is one that says something other than the line itself.
    func translation(_ i: Int) -> String? {
        guard let tr, tr.indices.contains(i), lines.indices.contains(i),
              let words = tr[i]?.trimmingCharacters(in: .whitespacesAndNewlines), !words.isEmpty,
              words.lowercased() != lines[i].text.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        else { return nil }
        return words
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
