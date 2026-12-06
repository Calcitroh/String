import Foundation

/// A stand-in for String on the PC: requests made through `StubProtocol.session()` never leave the test, and each is
/// answered by the handler the test set. A handler that throws a `URLError` makes the request fail with it, as a
/// refused connection or a time-out would.
final class StubProtocol: URLProtocol, @unchecked Sendable {
    typealias Handler = @Sendable (URLRequest) throws -> (status: Int, headers: [String: String], body: Data)

    private static let lock = NSLock()
    nonisolated(unsafe) private static var handler: Handler?
    nonisolated(unsafe) private static var seen: [URLRequest] = []

    static func session() -> URLSession {
        let config = URLSessionConfiguration.ephemeral
        config.protocolClasses = [StubProtocol.self]
        return URLSession(configuration: config)
    }

    static func answer(_ handler: @escaping Handler) {
        lock.withLock {
            self.handler = handler
            seen = []
        }
    }

    /// Answers with `status`, `body` and `headers`.
    static func answer(_ status: Int, _ body: String = "", headers: [String: String] = [:]) {
        answer { _ in (status, headers, Data(body.utf8)) }
    }

    static func tone(_ ext: String = "flac") throws -> Data {
        guard let file = Bundle(for: StubProtocol.self).url(forResource: "tone.\(ext)", withExtension: nil) else {
            throw CocoaError(.fileReadNoSuchFile)
        }
        return try Data(contentsOf: file)
    }

    static func fail(_ code: URLError.Code) {
        answer { _ in throw URLError(code) }
    }

    static var requests: [URLRequest] {
        lock.withLock { seen }
    }

    static func reset() {
        lock.withLock {
            handler = nil
            seen = []
        }
    }

    /// The body a request carried: URLSession hands it to the protocol as a stream.
    static func body(of request: URLRequest) -> Data {
        if let data = request.httpBody {
            return data
        }
        guard let stream = request.httpBodyStream else {
            return Data()
        }
        stream.open()
        defer { stream.close() }
        var data = Data()
        var buffer = [UInt8](repeating: 0, count: 4096)
        while stream.hasBytesAvailable {
            let n = stream.read(&buffer, maxLength: buffer.count)
            if n <= 0 { break }
            data.append(buffer, count: n)
        }
        return data
    }

    override class func canInit(with request: URLRequest) -> Bool { true }
    override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }

    override func startLoading() {
        // The handler gets the request with its body read, as the test saw it sent.
        let (kept, handler) = Self.lock.withLock {
            var kept = request
            kept.httpBody = Self.body(of: request)
            Self.seen.append(kept)
            return (kept, Self.handler)
        }
        do {
            guard let handler else {
                throw URLError(.cannotConnectToHost)
            }
            let (status, headers, body) = try handler(kept)
            let response = HTTPURLResponse(
                url: request.url!, statusCode: status, httpVersion: "HTTP/1.1", headerFields: headers)!
            client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
            client?.urlProtocol(self, didLoad: body)
            client?.urlProtocolDidFinishLoading(self)
        } catch {
            client?.urlProtocol(self, didFailWithError: error)
        }
    }

    override func stopLoading() {}
}
