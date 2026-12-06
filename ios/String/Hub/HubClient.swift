import Foundation

/// What pairing hands the phone: the token it sends with every call, and the id String gave this phone.
struct Paired: Equatable, Sendable, Decodable {
    let token: String
    let phone: String
    var profile: String? = nil
}

enum SnapshotFetch: Equatable, Sendable {
    /// The phone's copy is still current (304).
    case unchanged
    case new(Data, etag: String)
}

/// String's answer to the phone's changes: the last one it has dealt with (those leave the phone), whether it's
/// waiting (its switch for the phone's changes is off), and the ones it passed over, with why.
struct ChangesReply: Decodable, Equatable, Sendable {
    struct Skipped: Decodable, Equatable, Sendable {
        let seq: Int
        let why: String
    }

    let applied: Int
    let waiting: Bool
    let skipped: [Skipped]
}

/// Why a call to String on the PC didn't work, in terms the screens can put into plain words.
enum HubError: Error, Equatable, Sendable {
    /// String on the PC doesn't know this phone (it was removed there).
    case unpaired
    /// String refused, in its own words (a wrong or expired code, or a phone outside Tailscale).
    case refused(String)
    /// String is still reading its library.
    case notReady
    /// The PC answered but nothing listens on String's port: String isn't open.
    case stringClosed
    /// No answer at all: the PC is off, or Tailscale is off on one side.
    case unreachable
    /// String on the PC sends a newer wire format than this app reads.
    case newerString
    /// The app cut the call short (it went to the background): nothing to tell the person.
    case cancelled
    case unexpected(Int)
}

/// The calls String on the PC answers (`phone_link/serve.rs`), over the person's own Tailscale network.
struct HubClient: Sendable {
    let host: String
    let port: Int
    let session: URLSession

    init(host: String, port: Int, session: URLSession) {
        self.host = host
        self.port = port
        self.session = session
    }

    /// A session for talking to String: no cache, so a 304 reaches the app as it is.
    static func session() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.urlCache = nil
        config.requestCachePolicy = .reloadIgnoringLocalCacheData
        config.waitsForConnectivity = false
        return URLSession(configuration: config)
    }

    func pair(code: String, name: String) async throws(HubError) -> Paired {
        var request = URLRequest(url: try url("/v1/pair"), timeoutInterval: 10)
        request.httpMethod = "POST"
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONEncoder().encode(["code": code, "name": name])
        let (data, response) = try await send(request)
        guard response.statusCode == 200 else {
            throw Self.error(response.statusCode, data)
        }
        guard let paired = try? JSONDecoder().decode(Paired.self, from: data) else {
            throw .unexpected(response.statusCode)
        }
        return paired
    }

    /// The library, unless the phone's copy (`etag`) is still current.
    func snapshot(token: String, etag: String?) async throws(HubError) -> SnapshotFetch {
        var request = URLRequest(url: try url("/v1/snapshot"), cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 30)
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        if let etag {
            request.setValue(etag, forHTTPHeaderField: "If-None-Match")
        }
        let (data, response) = try await send(request)
        switch response.statusCode {
        case 200:
            return .new(data, etag: response.value(forHTTPHeaderField: "ETag") ?? "")
        case 304:
            return .unchanged
        default:
            throw Self.error(response.statusCode, data)
        }
    }

    /// Hands String the phone's changes, oldest first.
    func send(token: String, device: String, changes: [Change]) async throws(HubError) -> ChangesReply {
        struct Batch: Encodable {
            let device: String
            let changes: [Change]
        }
        var request = URLRequest(url: try url("/v1/changes"), timeoutInterval: 30)
        request.httpMethod = "POST"
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONEncoder().encode(Batch(device: device, changes: changes))
        let (data, response) = try await send(request)
        guard response.statusCode == 200 else {
            throw Self.error(response.statusCode, data)
        }
        guard let reply = try? JSONDecoder().decode(ChangesReply.self, from: data) else {
            throw .unexpected(response.statusCode)
        }
        return reply
    }

    private func url(_ path: String) throws(HubError) -> URL {
        guard PairLink.validHost(host), (1...65535).contains(port) else { throw .refused("Check the PC address and port.") }
        let host = host.contains(":") ? "[\(host)]" : host
        guard let url = URL(string: "http://\(host):\(port)\(path)") else { throw .refused("Check the PC address and port.") }
        return url
    }

    func lyrics(song: String, token: String, localOnly: Bool, wifiOnly: Bool) async throws(HubError) -> SongLyrics {
        struct Ask: Encodable {
            let song: String
            let localOnly: Bool
        }
        var request = URLRequest(url: try url("/v1/lyrics"), timeoutInterval: 10)
        request.httpMethod = "POST"
        request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.httpBody = try? JSONEncoder().encode(Ask(song: song, localOnly: localOnly))
        if wifiOnly {
            request.allowsCellularAccess = false
            request.allowsExpensiveNetworkAccess = false
            request.allowsConstrainedNetworkAccess = false
        }
        let (data, response) = try await send(request)
        guard response.statusCode == 200 else { throw Self.error(response.statusCode, data) }
        guard let answer = try? JSONDecoder().decode(SongLyrics.self, from: data) else { throw .unexpected(200) }
        return answer
    }

    private func send(_ request: URLRequest) async throws(HubError) -> (Data, HTTPURLResponse) {
        let data: Data
        let response: URLResponse
        do {
            (data, response) = try await session.data(for: request)
        } catch let error as URLError {
            switch error.code {
            case .cannotConnectToHost: throw .stringClosed
            case .cancelled: throw .cancelled
            default: throw .unreachable
            }
        } catch is CancellationError {
            throw .cancelled
        } catch {
            throw .unreachable
        }
        guard let http = response as? HTTPURLResponse else {
            throw .unexpected(0)
        }
        return (data, http)
    }

    static func error(_ status: Int, _ body: Data) -> HubError {
        switch status {
        case 401:
            return .unpaired
        case 403:
            let words = (try? JSONDecoder().decode([String: String].self, from: body))?["error"]
            return .refused(words ?? "String on your PC only answers your own devices on Tailscale.")
        case 503:
            return .notReady
        default:
            return .unexpected(status)
        }
    }
}
