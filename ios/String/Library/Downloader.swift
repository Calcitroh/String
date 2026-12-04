import Foundation
import Observation

/// How the songs are coming onto the phone.
enum FillState: Equatable, Sendable {
    case idle
    case fetching(done: Int, of: Int)
    case paused(NavidromeError, done: Int, of: Int)
    case finished(skipped: Int)

    var line: String? { nil }
}

/// Brings songs down from Navidrome.
@MainActor
@Observable
final class Downloader {
    private(set) var state: FillState = .idle

    init(store: SongStore, window: Int = 4) {}

    func run(_ plan: DownloadPlan, client: NavidromeClient) async {}
}
