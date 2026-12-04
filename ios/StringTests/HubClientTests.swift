@testable import StringPhone
import XCTest

final class HubClientTests: XCTestCase {
    override func tearDown() {
        StubProtocol.reset()
        super.tearDown()
    }

    private func client(host: String = "100.101.102.103") -> HubClient {
        HubClient(host: host, port: 47533, session: StubProtocol.session())
    }

    /// A closure passed in throws `any Error` (Swift doesn't infer a typed throw for it); the client's are HubErrors.
    private func error(_ work: () async throws -> Void) async -> HubError? {
        do {
            try await work()
            return nil
        } catch {
            return error as? HubError
        }
    }

    func test_pairSendsTheCodeAndKeepsTheToken() async throws {
        StubProtocol.answer(200, #"{"token":"tok","phone":"ph1"}"#)
        let paired = try await client().pair(code: "ABCD2345", name: "iPhone")
        XCTAssertEqual(paired, Paired(token: "tok", phone: "ph1"))
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.httpMethod, "POST")
        XCTAssertEqual(request.url?.absoluteString, "http://100.101.102.103:47533/v1/pair")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Content-Type"), "application/json")
        let body = try JSONSerialization.jsonObject(with: StubProtocol.body(of: request)) as? [String: String]
        XCTAssertEqual(body, ["code": "ABCD2345", "name": "iPhone"])
    }

    func test_pairRefusedInStringsWords() async {
        StubProtocol.answer(403, #"{"error":"That code has run out. Make a new one in String."}"#)
        let e = await error { _ = try await self.client().pair(code: "ABCD2345", name: "iPhone") }
        XCTAssertEqual(e, .refused("That code has run out. Make a new one in String."))
    }

    func test_snapshotCarriesTheTokenAndVersion() async throws {
        StubProtocol.answer(200, #"{"api":1}"#, headers: ["ETag": #""abc""#])
        let fetched = try await client().snapshot(token: "tok", etag: #""old""#)
        XCTAssertEqual(fetched, .new(Data(#"{"api":1}"#.utf8), etag: #""abc""#))
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.httpMethod, "GET")
        XCTAssertEqual(request.url?.absoluteString, "http://100.101.102.103:47533/v1/snapshot")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer tok")
        XCTAssertEqual(request.value(forHTTPHeaderField: "If-None-Match"), #""old""#)
    }

    func test_snapshotUnchanged() async throws {
        StubProtocol.answer(304)
        let fetched = try await client().snapshot(token: "tok", etag: #""abc""#)
        XCTAssertEqual(fetched, .unchanged)
    }

    func test_eachAnswerInPlainTerms() async {
        let cases: [(Int, HubError)] = [(401, .unpaired), (503, .notReady), (500, .unexpected(500)), (404, .unexpected(404))]
        for (status, expected) in cases {
            StubProtocol.answer(status)
            let e = await error { _ = try await self.client().snapshot(token: "tok", etag: nil) }
            XCTAssertEqual(e, expected, "status \(status)")
        }
    }

    /// A refused connection means the PC answered but String isn't listening; no answer at all means the PC or
    /// Tailscale is off.
    func test_connectionTroubleTellsStringClosedFromPCAway() async {
        let cases: [(URLError.Code, HubError)] = [
            (.cannotConnectToHost, .stringClosed), (.timedOut, .unreachable), (.notConnectedToInternet, .unreachable),
            (.networkConnectionLost, .unreachable), (.cannotFindHost, .unreachable),
        ]
        for (code, expected) in cases {
            StubProtocol.fail(code)
            let e = await error { _ = try await self.client().snapshot(token: "tok", etag: nil) }
            XCTAssertEqual(e, expected, "\(code)")
        }
    }

    /// A call the app cut short isn't a connection problem to tell the person about.
    func test_aCancelledCallIsNotTrouble() async {
        StubProtocol.fail(.cancelled)
        let e = await error { _ = try await self.client().snapshot(token: "tok", etag: nil) }
        XCTAssertEqual(e, .cancelled)
    }

    func test_ipv6AddressInBrackets() async throws {
        StubProtocol.answer(304)
        _ = try await client(host: "fd7a:115c:a1e0::1").snapshot(token: "tok", etag: nil)
        XCTAssertEqual(StubProtocol.requests.first?.url?.absoluteString, "http://[fd7a:115c:a1e0::1]:47533/v1/snapshot")
    }
}
