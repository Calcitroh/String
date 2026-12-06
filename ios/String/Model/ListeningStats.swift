import Foundation

/// Listening as String's Stats page on the PC counts it (the PC's `phone_link/stats.rs`): for today, this week, month,
/// year and all time, the total, the chart, when it was heard by hour, and the top artists and songs. Read only: the
/// phone shows it, it never writes to the person's listening.
struct ListeningStats: Codable, Equatable, Sendable {
    var v: Int
    /// The first day with listening, "2025-03-01".
    var since: String?
    /// Days in a row with a minute or more.
    var streak: Int
    /// "mon" or "sun", where the PC is.
    var weekStart: String
    var periods: [Period]
    /// The last full Monday-to-Sunday week, as the PC's "Your week" recap counts it; nil from an older PC, or with
    /// under ten minutes of listening.
    var lastWeek: Week? = nil

    /// A week's recap: its time, top artists and songs, each day's listening and the new find.
    struct Week: Codable, Equatable, Sendable {
        /// Monday and Sunday, "2026-11-23".
        var from: String
        var to: String
        var total: Double
        /// The week before's total, when it had any listening.
        var previous: Double?
        /// The top five.
        var artists: [ArtistRank]
        var songs: [SongRank]
        /// Seconds per day, Monday first.
        var days: [Double]
        var busiestDay: Int
        var busiestHour: Int
        /// The week's most-listened song never heard before it.
        var newSong: SongRank?
        /// Opened or put off on the PC.
        var seen: Bool

        /// "Nov 23 – 29", or "Nov 30 – Dec 6" across two months.
        var dates: String {
            guard let a = ListeningStats.day(from), let b = ListeningStats.day(to) else { return "Last week" }
            let start = "\(ListeningStats.monthNames[a.month - 1]) \(a.day)"
            let end = a.month == b.month ? "\(b.day)" : "\(ListeningStats.monthNames[b.month - 1]) \(b.day)"
            return "\(start) – \(end)"
        }
    }

    /// The PC writes its dates in the Gregorian calendar: the phone counts days the same way, in its own time zone,
    /// whatever calendar it shows (Buddhist, Japanese).
    static var gregorian: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = .current
        return calendar
    }

    /// The Monday of the last full week before `date`'s, "2026-11-23": the week a recap is for.
    static func lastFullWeek(_ date: Date, calendar: Calendar = ListeningStats.gregorian) -> String {
        // Calendar weekdays count from Sunday as 1.
        let fromMonday = (calendar.component(.weekday, from: date) + 5) % 7
        guard let monday = calendar.date(byAdding: .day, value: -fromMonday - 7, to: calendar.startOfDay(for: date))
        else { return "" }
        let c = calendar.dateComponents([.year, .month, .day], from: monday)
        return String(format: "%04d-%02d-%02d", c.year ?? 0, c.month ?? 0, c.day ?? 0)
    }

    enum Kind: String, CaseIterable, Sendable {
        case day, week, month, year, all

        /// The period's name, and the one before it: "This week", "Last week".
        var title: String {
            switch self {
            case .day: "Today"
            case .week: "This week"
            case .month: "This month"
            case .year: "This year"
            case .all: "All time"
            }
        }

        var before: String {
            switch self {
            case .day: "Yesterday"
            case .week: "Last week"
            case .month: "Last month"
            case .year: "Last year"
            case .all: ""
            }
        }

        /// The one before, for a copy counted on an earlier day.
        var earlier: String {
            switch self {
            case .day: "Day before"
            case .week: "Week before"
            case .month: "Month before"
            case .year: "Year before"
            case .all: ""
            }
        }

        /// The switch's word.
        var tab: String {
            switch self {
            case .day: "Day"
            case .week: "Week"
            case .month: "Month"
            case .year: "Year"
            case .all: "All"
            }
        }

        /// What the chart's bars are.
        var chart: String {
            switch self {
            case .day: "By hour"
            case .week, .month: "By day"
            case .year, .all: "By month"
            }
        }
    }

    struct Period: Codable, Equatable, Sendable {
        var kind: String
        var from: String
        var to: String
        var total: Double
        var previous: Double?
        var phone: Double
        var spotify: Double
        var units: [Unit]
        var current: Int?
        var hours: [Double]
        var artists: [ArtistRank]
        var songs: [SongRank]

        /// The same period with nothing lit as "now": for a copy counted on an earlier day.
        var withoutNow: Period {
            var copy = self
            copy.current = nil
            return copy
        }
    }

    struct Unit: Codable, Equatable, Sendable {
        /// The day it starts, "2026-12-01".
        var from: String
        /// The hour, on today's chart.
        var hour: Int?
        var seconds: Double
    }

    struct ArtistRank: Codable, Equatable, Sendable {
        var name: String
        /// The library's artist, when there's a page to open.
        var key: String?
        var seconds: Double
    }

    struct SongRank: Codable, Equatable, Sendable {
        /// The library's song, when it's there to play.
        var id: String?
        var title: String
        var artist: String
        var seconds: Double
    }

    func period(_ kind: Kind) -> Period? {
        periods.first { $0.kind == kind.rawValue }
    }

    /// Whether this copy was counted on `date`'s day, so its Today and This week are today's and this week's.
    func isCurrent(on date: Date, calendar: Calendar = ListeningStats.gregorian) -> Bool {
        let c = calendar.dateComponents([.year, .month, .day], from: date)
        guard let year = c.year, let month = c.month, let day = c.day else { return false }
        return period(.day)?.from == String(format: "%04d-%02d-%02d", year, month, day)
    }

    /// A period's name by its dates, for a copy counted on an earlier day: "Thu, Dec 3", "Week of Nov 30",
    /// "November 2026", "2026".
    static func name(_ period: Period, kind: Kind) -> String {
        guard let day = day(period.from) else { return kind.title }
        switch kind {
        case .day: return "\(dayNames[day.weekday]), \(monthNames[day.month - 1]) \(day.day)"
        case .week: return "Week of \(monthNames[day.month - 1]) \(day.day)"
        case .month: return "\(fullMonthNames[day.month - 1]) \(day.year)"
        case .year: return "\(day.year)"
        case .all: return kind.title
        }
    }

    /// "Since Mar 1, 2025 · 5-day streak", as the PC's Stats page heads itself.
    var heading: String {
        guard let since, let day = Self.day(since) else {
            return "Time spent listening, counted as you play"
        }
        var words = "Since \(Self.monthNames[day.month - 1]) \(day.day), \(day.year)"
        if streak > 1 {
            words += " · \(streak)-day streak"
        }
        return words
    }

    private static let monthNames = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
    private static let dayNames = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
    private static let weekdayNames = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
    private static let fullMonthNames = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November",
        "December",
    ]

    /// A "2026-12-01" date's year, month and day, and its weekday (0 is Monday).
    static func day(_ text: String) -> (year: Int, month: Int, day: Int, weekday: Int)? {
        let parts = text.split(separator: "-").compactMap { Int($0) }
        guard parts.count == 3, (1...12).contains(parts[1]), (1...31).contains(parts[2]) else { return nil }
        let (y, m, d) = (parts[0], parts[1], parts[2])
        // Sakamoto's weekday: 0 is Sunday; shifted so 0 is Monday.
        let t = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4]
        let year = m < 3 ? y - 1 : y
        let sunday = (year + year / 4 - year / 100 + year / 400 + t[m - 1] + d) % 7
        return (y, m, d, (sunday + 6) % 7)
    }

    /// A bar's label under the chart, as the PC writes them (`screens/stats.rs` `bucket`): every sixth hour on today's,
    /// the weekday on a week's, every fifth day on a month's, each month's initial on a year's, and on all time the
    /// year's January as "Jan '25".
    static func label(_ unit: Unit, at index: Int, kind: Kind) -> String {
        if kind == .day {
            let h = unit.hour ?? 0
            guard h % 6 == 0 else { return "" }
            return "\((h + 11) % 12 + 1)\(h < 12 ? "a" : "p")"
        }
        guard let day = day(unit.from) else { return "" }
        switch kind {
        case .day: return ""
        case .week: return dayNames[day.weekday]
        case .month: return index == 0 || day.day % 5 == 0 ? "\(day.day)" : ""
        case .year: return String(monthNames[day.month - 1].prefix(1))
        case .all:
            if index == 0 || day.month == 1 {
                return "\(monthNames[day.month - 1]) '\(String(format: "%02d", day.year % 100))"
            }
            return String(monthNames[day.month - 1].prefix(1))
        }
    }

    /// A bar's whole name, said when it's tapped (the PC's hover): "9 PM", "Thursday, Dec 3", "Thu, Dec 3",
    /// "December 2026".
    static func long(_ unit: Unit, kind: Kind) -> String {
        if kind == .day {
            let h = unit.hour ?? 0
            return "\((h + 11) % 12 + 1) \(h < 12 ? "AM" : "PM")"
        }
        guard let day = day(unit.from) else { return unit.from }
        let month = monthNames[day.month - 1]
        switch kind {
        case .day, .week: return "\(weekdayNames[day.weekday]), \(month) \(day.day)"
        case .month: return "\(dayNames[day.weekday]), \(month) \(day.day)"
        case .year, .all: return "\(fullMonthNames[day.month - 1]) \(day.year)"
        }
    }

    /// The chart's scale, as the PC's (`stats/chart.rs` `scale`): a step between lines, the top line, and whether the
    /// lines count minutes (under an hour and a half at most) or hours.
    static func scale(_ most: Double) -> (step: Double, top: Double, minutes: Bool) {
        let minutes = most < 5400
        let steps: [Double] =
            minutes
            ? [60, 120, 300, 600, 900, 1800]
            : [3600, 7200, 10800, 21600, 43200, 86400, 172_800, 432_000, 864_000]
        let step = steps.first { most / $0 <= 4 } ?? (most / 4 / 86400).rounded(.up) * 86400
        return (step, max(step, (most / step).rounded(.up) * step), minutes)
    }

    /// A line's label on the chart's left: "0", "15m", "2h".
    static func tick(_ seconds: Double, minutes: Bool) -> String {
        guard seconds > 0 else { return "0" }
        let n = minutes ? seconds / 60 : seconds / 3600
        let whole = n.rounded() == n ? String(Int(n)) : String(format: "%.1f", n)
        return whole + (minutes ? "m" : "h")
    }
}

extension ListeningStats {
    /// A made-up listening history for the screenshots and the mockups, from the mockup library's own artists and
    /// songs: a Saturday evening, five days into a streak.
    static func sample(_ library: Library) -> ListeningStats {
        let artists = library.artists.prefix(12).enumerated().map { i, artist in
            ArtistRank(name: artist.name, key: artist.key, seconds: 14_000 / Double(i + 1) + 900)
        }
        let songs = library.songs.prefix(12).enumerated().map { i, song in
            SongRank(id: song.id, title: song.title, artist: song.artist, seconds: 3_900 / Double(i + 1) + 400)
        }
        var hours = [Double](repeating: 0, count: 24)
        for (h, s) in [(8, 900.0), (9, 1_300), (13, 950), (17, 1_550), (18, 2_100), (21, 3_450), (22, 4_200), (23, 4_600)] {
            hours[h] = s
        }
        let dayTotal = hours[..<23].reduce(0, +)
        func period(
            _ kind: Kind, _ from: String, _ to: String, _ units: [Unit], current: Int, previous: Double?, scale: Double
        ) -> Period {
            let total = units.reduce(0) { $0 + $1.seconds }
            // When it was heard: today's own hours, else the same evenings spread over the period's total.
            let shape = kind == .day ? units.map(\.seconds) : hours
            let heard = shape.reduce(0, +)
            return Period(
                kind: kind.rawValue, from: from, to: to, total: total, previous: previous, phone: total * 0.18,
                spotify: 0, units: units, current: current, hours: shape.map { heard > 0 ? $0 * total / heard : 0 },
                artists: artists.map { ArtistRank(name: $0.name, key: $0.key, seconds: $0.seconds * scale) },
                songs: songs.map { SongRank(id: $0.id, title: $0.title, artist: $0.artist, seconds: $0.seconds * scale) })
        }
        func days(_ month: String, _ values: [Double], count: Int) -> [Unit] {
            (0..<count).map { i in
                Unit(from: "\(month)-\(String(format: "%02d", i + 1))", hour: nil, seconds: i < values.count ? values[i] : 0)
            }
        }
        func months(from year: Int, _ month: Int, _ values: [Double]) -> [Unit] {
            values.enumerated().map { i, seconds in
                let m = month - 1 + i
                return Unit(from: "\(year + m / 12)-\(String(format: "%02d", m % 12 + 1))-01", hour: nil, seconds: seconds)
            }
        }
        let december: [Double] = [9_100, 3_200, 12_600, 7_800, dayTotal]
        let week = [5_400] + december + [0]
        let weekDays = ["2026-11-30"] + (1...6).map { "2026-12-0\($0)" }
        let year: [Double] = [
            162_000, 141_000, 188_000, 175_000, 203_000, 156_000, 214_000, 231_000, 197_000, 222_000, 248_000,
            december.reduce(0, +),
        ]
        let before: [Double] = [61_000, 88_000, 102_000, 95_000, 131_000, 120_000, 143_000, 151_000, 139_000, 166_000]
        return ListeningStats(
            v: 1, since: "2025-03-01", streak: 5, weekStart: "mon",
            periods: [
                period(
                    .day, "2026-12-05", "2026-12-05",
                    (0..<24).map { Unit(from: "2026-12-05", hour: $0, seconds: $0 < 23 ? hours[$0] : 0) },
                    current: 22, previous: 7_800, scale: 0.18),
                period(
                    .week, "2026-11-30", "2026-12-06",
                    zip(weekDays, week).map { Unit(from: $0, hour: nil, seconds: $1) },
                    current: 5, previous: 31_200, scale: 1),
                period(.month, "2026-12-01", "2026-12-31", days("2026-12", december, count: 31), current: 4,
                       previous: 248_000, scale: 1.2),
                period(.year, "2026-01-01", "2026-12-31", months(from: 2026, 1, year), current: 11,
                       previous: 1_196_000, scale: 9),
                period(.all, "2025-03-01", "2026-12-31", months(from: 2025, 3, before + year), current: 21,
                       previous: nil, scale: 14),
            ],
            lastWeek: Week(
                from: "2026-11-23", to: "2026-11-29", total: 31_200, previous: 27_400,
                artists: Array(artists.prefix(5)), songs: Array(songs.prefix(5)),
                days: [3_900, 5_200, 2_100, 4_800, 6_900, 5_100, 3_200], busiestDay: 4, busiestHour: 22,
                newSong: songs.dropFirst(6).first, seen: false))
    }
}
