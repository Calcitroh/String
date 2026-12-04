import Foundation

/// How long this build lasts. TestFlight stops a build opening 90 days after it was uploaded; the build machine writes
/// the day it made the build into Info.plist (`StringBuildDate`). Simulator builds have none, so no life to count.
struct BuildLife: Equatable, Sendable {
    static let days = 90
    /// Home warns this many days before the end.
    static let warnDays = 14

    let made: Date

    var until: Date {
        Self.calendar.date(byAdding: .day, value: Self.days, to: made) ?? made
    }

    /// Home's line from 14 days before the build stops opening; nil before that.
    func warning(now: Date) -> String? {
        guard let from = Self.calendar.date(byAdding: .day, value: -Self.warnDays, to: until), now >= from else {
            return nil
        }
        return "This test build stops working on \(Self.day(until, year: false)). Start a new build before then."
    }

    /// The build date from `-build-date yyyy-MM-dd` (the screenshot run), else from Info.plist.
    static func from(info: [String: Any], arguments: [String]) -> BuildLife? {
        var text = info["StringBuildDate"] as? String
        if let flag = arguments.firstIndex(of: "-build-date"), flag + 1 < arguments.count {
            text = arguments[flag + 1]
        }
        guard let text, let made = parser.date(from: text) else {
            return nil
        }
        return BuildLife(made: made)
    }

    /// Settings' line: "Version 0.1.0 (12) · made 4 Dec 2026 · good until 4 Mar 2027", or the version alone.
    static func versionLine(version: String, build: String, life: BuildLife?) -> String {
        let line = "Version \(version) (\(build))"
        guard let life else {
            return line
        }
        return "\(line) · made \(day(life.made, year: true)) · good until \(day(life.until, year: true))"
    }

    /// This build's, read once.
    static let current = from(info: Bundle.main.infoDictionary ?? [:], arguments: ProcessInfo.processInfo.arguments)

    private static let utc = TimeZone(identifier: "UTC")!

    private static var calendar: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = utc
        return calendar
    }

    private static var parser: DateFormatter {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.calendar = calendar
        format.timeZone = utc
        format.dateFormat = "yyyy-MM-dd"
        format.isLenient = false
        return format
    }

    private static func day(_ date: Date, year: Bool) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_GB")
        format.timeZone = utc
        format.dateFormat = year ? "d MMM yyyy" : "d MMM"
        return format.string(from: date)
    }
}
