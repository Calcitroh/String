import Foundation
import Observation

/// The phone's saved list of changes waiting for String on the PC. Placeholder, to see its tests fail first.
@MainActor
@Observable
final class ChangeLog {
    let device = ""
    private(set) var pending: [Change] = []

    init(file: URL, now: @escaping () -> Date = Date.init) {}

    static func standard() -> ChangeLog {
        ChangeLog(file: URL.applicationSupportDirectory.appending(path: "String/changes.json"))
    }

    @discardableResult
    func record(_ kind: Change.Kind) -> Change {
        Change(seq: 0, at: 0, kind: kind)
    }

    func play(_ kind: Change.Kind, started: Date, ended: Bool) {}

    func drop(through seq: Int) {}
}
