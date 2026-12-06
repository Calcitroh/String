@testable import StringPhone
import XCTest

/// Navidrome on the phone: Subsonic's token login, plain words when it says no or doesn't answer, and songs and
/// covers that land whole or not at all.
final class NavidromeClientTests: XCTestCase {
    private let login = NavidromeLogin(address: "100.64.0.1:4533", user: "ana", password: "sesame")
    private let folder = FileManager.default.temporaryDirectory.appending(path: "navidrome-\(UUID().uuidString)")
    private static let ok = #"{"subsonic-response":{"status":"ok","version":"1.16.1"}}"#
    private static let json = ["Content-Type": "application/json"]

    override func tearDown() {
        StubProtocol.reset()
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    private func client(salt: @escaping @Sendable () -> String = { "c19b2d" }) throws -> NavidromeClient {
        try NavidromeClient(login: login, session: StubProtocol.session(), salt: salt)
    }

    private func items(_ request: URLRequest) -> [String: String] {
        let items = request.url.flatMap { URLComponents(url: $0, resolvingAgainstBaseURL: false)?.queryItems } ?? []
        return Dictionary(items.map { ($0.name, $0.value ?? "") }, uniquingKeysWith: { first, _ in first })
    }

    /// A closure passed in throws `any Error` (Swift doesn't infer a typed throw for it); the client's are
    /// NavidromeErrors.
    private func error(_ work: () async throws -> Void) async -> NavidromeError? {
        do {
            try await work()
            return nil
        } catch {
            return error as? NavidromeError
        }
    }

    /// Subsonic's own example: the password "sesame" with the salt "c19b2d" makes the token
    /// 26719a1196d2a940705a59634eb18eab. The password itself never travels.
    func test_signsInWithASaltedToken() async throws {
        StubProtocol.answer(200, Self.ok, headers: Self.json)
        try await client().ping()
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.url?.host(), "100.64.0.1")
        XCTAssertEqual(request.url?.port, 4533)
        XCTAssertEqual(request.url?.path(), "/rest/ping")
        XCTAssertEqual(
            items(request),
            ["u": "ana", "t": "26719a1196d2a940705a59634eb18eab", "s": "c19b2d", "v": "1.16.1", "c": "String", "f": "json"])
        XCTAssertFalse(request.url?.absoluteString.contains("sesame") ?? true)
    }

    func test_eachCallHasAFreshSalt() async throws {
        StubProtocol.answer(200, Self.ok, headers: Self.json)
        let client = try NavidromeClient(login: login, session: StubProtocol.session())
        try await client.ping()
        try await client.ping()
        let salts = StubProtocol.requests.map { items($0)["s"] ?? "" }
        XCTAssertEqual(salts.count, 2)
        XCTAssertNotEqual(salts[0], salts[1])
        XCTAssertGreaterThanOrEqual(salts[0].count, 6)
    }

    func test_aWrongPasswordInPlainWords() async {
        StubProtocol.answer(
            200, #"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":40,"message":"Wrong username or password"}}}"#,
            headers: Self.json)
        let e = await error { try await self.client().ping() }
        XCTAssertEqual(e, .refused)
        XCTAssertEqual(e?.words, "Navidrome didn't take that user and password.")
    }

    func test_nothingListeningInPlainWords() async {
        StubProtocol.fail(.cannotConnectToHost)
        let e = await error { try await self.client().ping() }
        XCTAssertEqual(e, .notAnswering)
        XCTAssertEqual(e?.words, "Navidrome isn't answering on your PC.")
    }

    /// The first fill asks for Wi-Fi only: on mobile data iOS refuses the call, and the phone says it's waiting.
    func test_mobileDataWaitsForWiFi() async {
        StubProtocol.answer { _ in
            throw URLError(
                .notConnectedToInternet,
                userInfo: [NSURLErrorNetworkUnavailableReasonKey: URLError.NetworkUnavailableReason.expensive.rawValue])
        }
        let e = await error { try await self.client().ping() }
        XCTAssertEqual(e, .needsWiFi)
        XCTAssertEqual(e?.words, "Waiting for Wi-Fi to bring your songs over.")
    }

    func test_aSongIsMovedIntoPlaceWhole() async throws {
        let tone = try StubProtocol.tone("opus")
        StubProtocol.answer { _ in (200, ["Content-Type": "audio/ogg"], tone) }
        let file = folder.appending(path: "songs/one.opus")
        try await client().download(id: "nd0001", to: file)
        XCTAssertEqual(try Data(contentsOf: file), tone)
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.url?.path(), "/rest/download")
        XCTAssertEqual(items(request)["id"], "nd0001")
    }

    /// Navidrome answers a refused download with Subsonic's error in JSON, not the song: nothing is written, and a
    /// file already there stays as it was.
    func test_aRefusedDownloadLeavesTheFileAlone() async throws {
        let file = folder.appending(path: "songs/one.opus")
        try FileManager.default.createDirectory(at: file.deletingLastPathComponent(), withIntermediateDirectories: true)
        try Data("the old copy".utf8).write(to: file)
        StubProtocol.answer(
            200, #"{"subsonic-response":{"status":"failed","version":"1.16.1","error":{"code":70,"message":"Song not found"}}}"#,
            headers: Self.json)
        let e = await error { try await self.client().download(id: "nd9999", to: file) }
        XCTAssertEqual(e, .failed(70, "Song not found"))
        XCTAssertEqual(try Data(contentsOf: file), Data("the old copy".utf8))
    }

    func test_nonAudioAndEmptySuccessResponsesLeaveTheDestinationUntouched() async throws {
        let file = folder.appending(path: "song.flac")
        let client = try client()
        for (type, body) in [("text/html", "<html>Sign in"), ("audio/flac", ""),
                             ("application/octet-stream", "<html>Proxy"), ("audio/flac", "fLaC broken")] {
            StubProtocol.answer(200, body, headers: ["Content-Type": type])
            let failure = await error { try await client.download(id: "x", to: file) }
            XCTAssertEqual(failure, .unexpected(200))
            XCTAssertFalse(FileManager.default.fileExists(atPath: file.path))
        }
    }

    func test_aCoverAtTheSizeAskedFor() async throws {
        StubProtocol.answer(200, "made-up picture", headers: ["Content-Type": "image/jpeg"])
        let file = folder.appending(path: "covers/al-1.jpg")
        try await client().coverArt(id: "al-1", size: 600, to: file)
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.url?.path(), "/rest/getCoverArt")
        XCTAssertEqual(items(request)["id"], "al-1")
        XCTAssertEqual(items(request)["size"], "600")
        XCTAssertEqual(try Data(contentsOf: file), Data("made-up picture".utf8))
    }

    func test_theAddressAsPeopleTypeIt() {
        let cases = [
            ("100.64.0.1:4533", "http://100.64.0.1:4533"), ("http://my-pc:4533/", "http://my-pc:4533"),
            (" https://music.example/navidrome ", "https://music.example/navidrome"),
        ]
        for (typed, base) in cases {
            XCTAssertEqual(NavidromeClient.base(typed)?.absoluteString, base, typed)
        }
        XCTAssertNil(NavidromeClient.base(""))
        XCTAssertNil(NavidromeClient.base("ftp://my-pc"))
    }

    func test_theLoginIsKeptInTheKeychain() throws {
        let store = KeychainNavidromeLoginStore(service: "string.test.navidrome.\(UUID().uuidString)")
        defer { store.clear() }
        XCTAssertNil(store.load())
        try store.save(login)
        XCTAssertEqual(store.load(), login)
        store.clear()
        XCTAssertNil(store.load())
    }
}
