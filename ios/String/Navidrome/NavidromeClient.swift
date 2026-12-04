import Foundation

/// Why Navidrome didn't do what was asked.
enum NavidromeError: Error, Equatable {
    /// Subsonic error 40: the user or password is wrong.
    case refused
    /// Nothing is listening at that address: Navidrome isn't running.
    case notAnswering
    /// No answer at all: the PC or Tailscale is off.
    case unreachable
    /// The address can't be used.
    case badAddress
    /// Another Subsonic error, with its code and message.
    case failed(Int, String)
    /// An HTTP status other than 200, or an answer that isn't Subsonic's.
    case unexpected(Int)
    /// The app cut the call short.
    case cancelled

    var words: String? {
        nil
    }
}

/// Navidrome's Subsonic API with token login. Stub until the tests have failed.
final class NavidromeClient: Sendable {
    init(
        login: NavidromeLogin, session: URLSession, salt: @escaping @Sendable () -> String = NavidromeClient.freshSalt
    ) throws(NavidromeError) {}

    static func freshSalt() -> String {
        ""
    }

    static func base(_ typed: String) -> URL? {
        nil
    }

    func ping() async throws(NavidromeError) {
        throw .unexpected(0)
    }

    func download(id: String, to file: URL) async throws(NavidromeError) {
        throw .unexpected(0)
    }

    func coverArt(id: String, size: Int, to file: URL) async throws(NavidromeError) {
        throw .unexpected(0)
    }
}
