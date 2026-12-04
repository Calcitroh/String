import Foundation
import Observation

/// Keeps the phone's copy in step with each library String sends.
@MainActor
@Observable
final class SongSync {
    private(set) var askingToRemove: [String]?

    init(
        store: SongStore, downloader: Downloader, login: @escaping @MainActor () -> NavidromeLogin?,
        session: @escaping @MainActor (_ wifiOnly: Bool) -> URLSession, defaults: UserDefaults
    ) {}

    func follow(songs: [(id: String, navidrome: String?)], complete: Bool) async {}

    var question: String? { nil }
    var line: String? { nil }

    func removeAsked() {}
    func keepAsked() {}

    func storage(songs: [(id: String, navidrome: String?)]) -> Storage {
        Storage(onPhone: 0, total: 0, bytes: 0)
    }
}
