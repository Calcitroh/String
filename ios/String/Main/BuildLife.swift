import Foundation

/// How long this build lasts. TestFlight stops a build opening 90 days after it was uploaded; the build machine writes
/// the moment it made the build into Info.plist (`StringBuildDate`, ISO 8601 in UTC; older builds wrote only the UTC
/// day). Days are shown in the phone's own time zone, so an evening build isn't a day late. Simulator builds have
/// none, so no life to count.
struct BuildLife: Equatable, Sendable {
    static let days = 90
    /// Home warns this many days before the end.
    static let warnDays = 14

    let made: Date

    var until: Date {
        made.addingTimeInterval(Double(Self.days) * 86_400)
    }

    /// Home's line from 14 days before the build stops opening; nil before that.
    func warning(now: Date, zone: TimeZone = .current) -> String? {
        guard now >= until.addingTimeInterval(-Double(Self.warnDays) * 86_400) else {
            return nil
        }
        return "This test build stops working on \(Self.day(until, year: false, zone: zone)). "
            + "Start a new build before then."
    }

    /// The build date from `-build-date` (the screenshot run), else from Info.plist: a moment such as
    /// `2026-12-05T03:30:00Z`, or a day `2026-12-04` (taken as midnight UTC).
    static func from(info: [String: Any], arguments: [String]) -> BuildLife? {
        var text = info["StringBuildDate"] as? String
        if let flag = arguments.firstIndex(of: "-build-date"), flag + 1 < arguments.count {
            text = arguments[flag + 1]
        }
        guard let text, let made = moment.date(from: text) ?? dayParser.date(from: text) else {
            return nil
        }
        return BuildLife(made: made)
    }

    /// Settings' line: "Version 0.1.0 (12) · made 4 Dec 2026 · good until 4 Mar 2027", or the version alone.
    static func versionLine(version: String, build: String, life: BuildLife?, zone: TimeZone = .current) -> String {
        let line = "Version \(version) (\(build))"
        guard let life else {
            return line
        }
        return "\(line) · made \(day(life.made, year: true, zone: zone)) · good until "
            + day(life.until, year: true, zone: zone)
    }

    /// This build's, read once.
    static let current = from(info: Bundle.main.infoDictionary ?? [:], arguments: ProcessInfo.processInfo.arguments)

    private static var moment: ISO8601DateFormatter {
        let format = ISO8601DateFormatter()
        format.formatOptions = [.withInternetDateTime]
        return format
    }

    private static var dayParser: DateFormatter {
        let utc = TimeZone(identifier: "UTC")!
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = utc
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_US_POSIX")
        format.calendar = calendar
        format.timeZone = utc
        format.dateFormat = "yyyy-MM-dd"
        format.isLenient = false
        return format
    }

    private static func day(_ date: Date, year: Bool, zone: TimeZone) -> String {
        let format = DateFormatter()
        format.locale = Locale(identifier: "en_GB")
        format.timeZone = zone
        format.dateFormat = year ? "d MMM yyyy" : "d MMM"
        return format.string(from: date)
    }
}
