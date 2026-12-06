@testable import StringPhone
import XCTest

final class GenresTests: XCTestCase {
    override func tearDown() {
        StubProtocol.reset()
        super.tearDown()
    }

    private func client() -> HubClient {
        HubClient(host: "100.101.102.103", port: 47533, session: StubProtocol.session())
    }

    func test_readsWhatThePCSendsWithItsETag() async throws {
        StubProtocol.answer(
            200, #"{"v":1,"genres":[{"name":"Ambient","songs":["a","b"]}]}"#, headers: ["ETag": #""g1""#])
        let got = try await client().genres(token: "tok", etag: nil)
        XCTAssertEqual(got?.0.genres.first?.name, "Ambient")
        XCTAssertEqual(got?.0.genres.first?.songs, ["a", "b"])
        XCTAssertEqual(got?.etag, #""g1""#)
        let request = try XCTUnwrap(StubProtocol.requests.first)
        XCTAssertEqual(request.url?.absoluteString, "http://100.101.102.103:47533/v1/genres")
        XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer tok")
        XCTAssertNil(request.value(forHTTPHeaderField: "If-None-Match"))
    }

    /// A PC out of reach isn't asked again on every visit to Home, and another profile's genres never show.
    @MainActor
    func test_aFailedAskWaitsAndAnotherProfilesGenresGo() async throws {
        let file = FileManager.default.temporaryDirectory.appending(path: "genres-\(UUID()).json")
        defer { try? FileManager.default.removeItem(at: file) }
        let store = GenreStore(file: file, session: StubProtocol.session())
        let home = Pairing(host: "100.101.102.103", port: 47533, token: "tok", phone: "phone-1", scope: "a")
        StubProtocol.fail(.cannotConnectToHost)
        store.refresh(pairing: home)
        for _ in 0..<500 where store.asking { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        store.refresh(pairing: home)
        XCTAssertFalse(store.asking, "a failed ask waits before the next")
        XCTAssertEqual(StubProtocol.requests.count, 1)
        StubProtocol.answer(200, #"{"v":1,"genres":[{"name":"Ambient","songs":["a"]}]}"#)
        var other = home
        other.scope = "b"
        store.refresh(pairing: other)
        for _ in 0..<500 where store.asking { try await Task.sleep(for: .milliseconds(5)) }
        XCTAssertEqual(StubProtocol.requests.count, 1)
        XCTAssertEqual(store.genres?.genres.map(\.name), ["Ambient"])
    }

    func test_noChangeIsNil() async throws {
        StubProtocol.answer(304, "")
        let got = try await client().genres(token: "tok", etag: #""g1""#)
        XCTAssertNil(got)
        XCTAssertEqual(StubProtocol.requests.first?.value(forHTTPHeaderField: "If-None-Match"), #""g1""#)
    }

    func test_onlyTheSongsThisPhoneHas() {
        let library = SampleLibrary.library
        let have = library.songs.prefix(2).map(\.id)
        let genres = Genres(v: 1, genres: [
            .init(name: "Ambient", songs: have + ["gone"]),
            .init(name: "Gone", songs: ["gone", "also gone"]),
        ])
        let playable = genres.playable(in: library)
        XCTAssertEqual(playable.map(\.name), ["Ambient"])
        XCTAssertEqual(playable.first?.songs, have)
    }

    func test_theSampleHasEnoughForMoreGenres() {
        let sample = Genres.sample(SampleLibrary.library)
        XCTAssertGreaterThan(sample.genres.count, GenreRow.shown)
        XCTAssertEqual(sample.genres.map(\.songs.count), sample.genres.map(\.songs.count).sorted(by: >))
        XCTAssertTrue(sample.genres.allSatisfy { $0.songs.count >= 5 })
    }
}
