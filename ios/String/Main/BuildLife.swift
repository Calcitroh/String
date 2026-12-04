import Foundation

/// How long this build lasts. TestFlight stops a build opening 90 days after it was uploaded; the build machine writes
/// the day it made the build into Info.plist (`StringBuildDate`). Simulator builds have none, so no life to count.
struct BuildLife: Equatable, Sendable {
    let made: Date

    var until: Date {
        made
    }

    func warning(now: Date) -> String? {
        nil
    }

    static func from(info: [String: Any], arguments: [String]) -> BuildLife? {
        nil
    }

    static func versionLine(version: String, build: String, life: BuildLife?) -> String {
        ""
    }

    /// This build's, read once.
    static let current = from(info: Bundle.main.infoDictionary ?? [:], arguments: ProcessInfo.processInfo.arguments)
}
