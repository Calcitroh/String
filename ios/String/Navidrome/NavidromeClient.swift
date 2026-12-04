import CryptoKit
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
    /// The phone couldn't keep what arrived (no room left, most likely).
    case couldNotSave
    /// The app cut the call short.
    case cancelled
    /// On mobile data while the songs may only come over Wi-Fi.
    case needsWiFi

    /// What to tell the person; nil for a call the app cut short.
    var words: String? {
        switch self {
        case .refused: "Navidrome didn't take that user and password."
        case .notAnswering: "Navidrome isn't answering on your PC."
        case .unreachable: "Can't reach your PC. Is Tailscale on here and on the PC?"
        case .badAddress: "That address doesn't look right. It looks like http://your-pc:4533."
        case .failed(let code, let message):
            message.isEmpty ? "Navidrome said no (error \(code))." : "Navidrome said: \(message)"
        case .unexpected: "Navidrome answered in a way String doesn't understand."
        case .couldNotSave: "The phone couldn't keep the song. Is it full?"
        case .cancelled: nil
        case .needsWiFi: "Waiting for Wi-Fi to bring your songs over."
        }
    }
}

/// Navidrome's Subsonic API with token login: each call carries the user, a fresh salt and md5(password + salt), never
/// the password. Songs and covers are downloaded to a temporary file and moved into place only when whole.
final class NavidromeClient: Sendable {
    private let base: URL
    private let user: String
    private let password: String
    private let session: URLSession
    private let salt: @Sendable () -> String

    init(
        login: NavidromeLogin, session: URLSession, salt: @escaping @Sendable () -> String = NavidromeClient.freshSalt
    ) throws(NavidromeError) {
        guard let base = Self.base(login.address) else {
            throw .badAddress
        }
        self.base = base
        user = login.user
        password = login.password
        self.session = session
        self.salt = salt
    }

    /// A session for songs and covers: on Wi-Fi only (iOS keeps the calls off mobile data and Low Data Mode) until the
    /// first fill is done, then on any network.
    static func session(wifiOnly: Bool) -> URLSession {
        let config = URLSessionConfiguration.default
        config.allowsExpensiveNetworkAccess = !wifiOnly
        config.allowsConstrainedNetworkAccess = !wifiOnly
        config.httpMaximumConnectionsPerHost = 4
        config.timeoutIntervalForResource = 3600
        config.urlCache = nil
        return URLSession(configuration: config)
    }

    /// Twelve random hex digits.
    static func freshSalt() -> String {
        (0..<6).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
    }

    /// The address as people type it: with or without `http://`, with or without a slash at the end.
    static func base(_ typed: String) -> URL? {
        var text = typed.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty else {
            return nil
        }
        if !text.contains("://") {
            text = "http://" + text
        }
        while text.hasSuffix("/") {
            text.removeLast()
        }
        guard let url = URL(string: text), let scheme = url.scheme?.lowercased(), scheme == "http" || scheme == "https",
            let host = url.host(), !host.isEmpty
        else {
            return nil
        }
        return url
    }

    /// Asks Navidrome whether it takes this login.
    func ping() async throws(NavidromeError) {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request("ping"))
        } catch {
            throw Self.connection(error)
        }
        guard let http = response as? HTTPURLResponse else {
            throw .unexpected(0)
        }
        guard http.statusCode == 200 else {
            throw .unexpected(http.statusCode)
        }
        try Self.check(data)
    }

    /// The song's original file, unchanged.
    func download(id: String, to file: URL) async throws(NavidromeError) {
        try await fetch("download", [URLQueryItem(name: "id", value: id)], to: file)
    }

    /// The cover at `size` pixels a side.
    func coverArt(id: String, size: Int, to file: URL) async throws(NavidromeError) {
        try await fetch(
            "getCoverArt", [URLQueryItem(name: "id", value: id), URLQueryItem(name: "size", value: String(size))], to: file)
    }

    private func fetch(_ endpoint: String, _ extra: [URLQueryItem], to file: URL) async throws(NavidromeError) {
        let temporary: URL
        let response: URLResponse
        do {
            (temporary, response) = try await session.download(for: request(endpoint, extra))
        } catch {
            throw Self.connection(error)
        }
        defer {
            try? FileManager.default.removeItem(at: temporary)
        }
        guard let http = response as? HTTPURLResponse else {
            throw .unexpected(0)
        }
        guard http.statusCode == 200 else {
            throw .unexpected(http.statusCode)
        }
        // Subsonic says no in JSON (or XML) where a file would be.
        let type = http.value(forHTTPHeaderField: "Content-Type")?.lowercased() ?? ""
        if type.contains("json") || type.contains("xml") {
            try Self.check((try? Data(contentsOf: temporary)) ?? Data())
            throw .unexpected(200)
        }
        do {
            let files = FileManager.default
            try files.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
            if files.fileExists(atPath: file.path) {
                _ = try files.replaceItemAt(file, withItemAt: temporary)
            } else {
                try files.moveItem(at: temporary, to: file)
            }
        } catch {
            throw .couldNotSave
        }
    }

    private func request(_ endpoint: String, _ extra: [URLQueryItem] = []) -> URLRequest {
        let salt = salt()
        let token = Insecure.MD5.hash(data: Data((password + salt).utf8)).map { String(format: "%02x", $0) }.joined()
        let items = [
            URLQueryItem(name: "u", value: user), URLQueryItem(name: "t", value: token),
            URLQueryItem(name: "s", value: salt), URLQueryItem(name: "v", value: "1.16.1"),
            URLQueryItem(name: "c", value: "String"), URLQueryItem(name: "f", value: "json"),
        ]
        var request = URLRequest(url: base.appending(path: "rest/\(endpoint)").appending(queryItems: items + extra))
        request.timeoutInterval = 30
        return request
    }

    /// A refused connection means the PC answered but Navidrome isn't running; no answer at all means the PC or
    /// Tailscale is off; a network iOS kept the call off (mobile data, Low Data Mode) means waiting for Wi-Fi.
    private static func connection(_ error: any Error) -> NavidromeError {
        if error is CancellationError {
            return .cancelled
        }
        if let reason = (error as? URLError)?.networkUnavailableReason, reason == .expensive || reason == .constrained {
            return .needsWiFi
        }
        switch (error as? URLError)?.code {
        case .cannotConnectToHost?: return .notAnswering
        case .cancelled?: return .cancelled
        default: return .unreachable
        }
    }

    private struct Envelope: Decodable {
        struct Answer: Decodable {
            let status: String
            let error: Failure?
        }

        struct Failure: Decodable {
            let code: Int
            let message: String?
        }

        let answer: Answer

        enum CodingKeys: String, CodingKey {
            case answer = "subsonic-response"
        }
    }

    /// Subsonic's answer: "ok", or a failure with its code.
    private static func check(_ data: Data) throws(NavidromeError) {
        guard let envelope = try? JSONDecoder().decode(Envelope.self, from: data) else {
            throw .unexpected(200)
        }
        guard envelope.answer.status != "ok" else {
            return
        }
        let code = envelope.answer.error?.code ?? 0
        if code == 40 {
            throw .refused
        }
        throw .failed(code, envelope.answer.error?.message ?? "")
    }
}
