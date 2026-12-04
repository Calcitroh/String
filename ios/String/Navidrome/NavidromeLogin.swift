import Foundation

/// The Navidrome login the songs come from, as the person typed it in Settings.
struct NavidromeLogin: Codable, Equatable, Sendable {
    var address: String
    var user: String
    var password: String
}

/// The Navidrome login in the iPhone's Keychain. Stub until the tests have failed.
struct KeychainNavidromeLoginStore: Sendable {
    let service: String

    init(service: String = "string.navidrome") {
        self.service = service
    }

    func load() -> NavidromeLogin? {
        nil
    }

    func save(_ login: NavidromeLogin) throws {}

    func clear() {}
}
