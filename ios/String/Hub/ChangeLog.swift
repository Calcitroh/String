import Foundation
import Observation

/// The phone's saved list of changes waiting for String on the PC, in `changes.json`: each numbered as it's made and
/// kept until String says it has it, however many days later. A play in progress is kept apart and takes its number
/// only when it ends, so a change made meanwhile never overtakes it. A play cut short by iOS closing the app ends at
/// its last update, the next time the app starts.
@MainActor
@Observable
final class ChangeLog {
    /// This install's own name for String, so String counts each phone's changes once.
    let device: String
    /// Changes not yet applied by String, oldest first.
    private(set) var pending: [Change]

    private(set) var unsaved = false
    @ObservationIgnored private var retry: Task<Void, Never>?
    @ObservationIgnored var acceptingPlaysSince: Date?
    private let file: URL
    private let now: () -> Date
    @ObservationIgnored private var next: Int
    @ObservationIgnored private var playing: Change?

    private struct Saved: Codable {
        var device: String
        var next: Int
        var changes: [Change]
        var playing: Change?
    }

    init(file: URL, now: @escaping () -> Date = Date.init) {
        self.file = file
        self.now = now
        let data = try? Data(contentsOf: file)
        let saved = data.flatMap { try? JSONDecoder().decode(Saved.self, from: $0) }
        if data != nil, saved == nil {
            // A list this version can't read (a later version's, a damaged one) is set aside, never written over.
            let aside = file.deletingLastPathComponent()
                .appending(path: "changes-unreadable-\(Int64(now().timeIntervalSince1970 * 1000)).json")
            try? FileManager.default.moveItem(at: file, to: aside)
        }
        device = saved?.device ?? UUID().uuidString
        // Worked out apart first: the stored ones can't be read until every one is set.
        var pending = saved?.changes ?? []
        var next = max(saved?.next ?? 1, (pending.last?.seq ?? 0) + 1)
        if let open = saved?.playing {
            pending.append(Change(seq: next, at: open.at, kind: open.kind))
            next += 1
        }
        self.pending = pending
        self.next = next
        playing = nil
        if saved == nil || saved?.playing != nil {
            save()
        }
    }

    /// Where the app keeps it.
    static func standard() -> ChangeLog {
        ChangeLog(file: URL.applicationSupportDirectory.appending(path: "String/changes.json"))
    }

    /// Adds a change, numbered after the last.
    @discardableResult
    func record(_ kind: Change.Kind) -> Change {
        let change = Change(seq: next, at: Self.ms(now()), kind: kind)
        next += 1
        pending.append(change)
        save()
        return change
    }

    /// The play in progress, as heard so far (`ended` false), or as it ended.
    func play(_ kind: Change.Kind, started: Date, ended: Bool) {
        if let acceptingPlaysSince, started < acceptingPlaysSince { return }
        let at = Self.ms(started)
        if let open = playing, open.at != at {
            // A new play before the last one was ended: the last one ends as it was.
            pending.append(Change(seq: next, at: open.at, kind: open.kind))
            next += 1
        }
        if ended {
            pending.append(Change(seq: next, at: at, kind: kind))
            next += 1
            playing = nil
        } else {
            playing = Change(seq: 0, at: at, kind: kind)
        }
        save()
    }

    /// String has applied everything up to `seq`: those leave the phone.
    func drop(through seq: Int) {
        let before = pending.count
        pending.removeAll { $0.seq <= seq }
        if pending.count != before {
            save()
        }
    }

    private static func ms(_ date: Date) -> Int64 {
        Int64((date.timeIntervalSince1970 * 1000).rounded())
    }

    func retrySave() {
        if unsaved { save() }
    }

    private func save() {
        let saved = Saved(device: device, next: next, changes: pending, playing: playing)
        do {
            let folder = file.deletingLastPathComponent()
            try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
            try JSONEncoder().encode(saved).write(to: file, options: .atomic)
            // Kept out of the phone's backup: a phone restored from an older one would number new changes as ones
            // String already counted from this install, and String would pass them over. A restored phone starts
            // afresh, with a new name.
            var marked = file
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try marked.setResourceValues(values)
        } catch {
            unsaved = true
            if retry == nil {
                retry = Task { [weak self] in
                    try? await Task.sleep(for: .seconds(15))
                    self?.retry = nil
                    self?.retrySave()
                }
            }
            return
        }
        unsaved = false
    }
}
