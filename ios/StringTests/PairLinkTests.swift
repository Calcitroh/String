@testable import StringPhone
import XCTest

final class PairLinkTests: XCTestCase {
    func test_readsTheLinkInStringsQRCode() throws {
        let link = PairLink.parse(try XCTUnwrap(URL(string: "string-phone://pair?h=100.101.102.103&p=47533&c=ABCD2345")))
        XCTAssertEqual(link, PairLink(host: "100.101.102.103", port: 47533, code: "ABCD2345"))
        let six = PairLink.parse(try XCTUnwrap(URL(string: "string-phone://pair?h=fd7a:115c:a1e0::1&p=47533&c=ABCD2345")))
        XCTAssertEqual(six?.host, "fd7a:115c:a1e0::1")
    }

    func test_refusesLinksThatArentPairing() throws {
        for text in [
            "https://pair?h=100.101.102.103&p=47533&c=ABCD2345",
            "string-phone://other?h=100.101.102.103&p=47533&c=ABCD2345",
            "string-phone://pair?h=100.101.102.103&p=47533",
            "string-phone://pair?p=47533&c=ABCD2345",
            "string-phone://pair?h=100.101.102.103&p=0&c=ABCD2345",
            "string-phone://pair?h=100.101.102.103&p=70000&c=ABCD2345",
            "string-phone://pair?h=100.101.102.103&p=47533&c=ABCD1234",
            "string-phone://pair?h=100.101.102.103&p=47533&c=ABCD234",
        ] {
            XCTAssertNil(PairLink.parse(try XCTUnwrap(URL(string: text))), text)
        }
    }

    func test_aLinkHandedOverAtLaunch() {
        let link = "string-phone://pair?h=127.0.0.1&p=47533&c=ABCD2345"
        XCTAssertEqual(
            PairLink.from(arguments: ["StringPhone", "-open", link]),
            PairLink(host: "127.0.0.1", port: 47533, code: "ABCD2345"))
        XCTAssertNil(PairLink.from(arguments: ["StringPhone"]))
        XCTAssertNil(PairLink.from(arguments: ["StringPhone", "-open"]))
        XCTAssertNil(PairLink.from(arguments: ["StringPhone", "-open", "https://example.com/pair"]))
    }

    func test_readsTheCodeAsPeopleTypeIt() {
        XCTAssertEqual(
            PairLink.typed(address: "100.101.102.103", code: "abcd 2345"),
            PairLink(host: "100.101.102.103", port: 47533, code: "ABCD2345"))
        XCTAssertEqual(
            PairLink.typed(address: " 100.101.102.103:47600 ", code: "ABCD-2345"),
            PairLink(host: "100.101.102.103", port: 47600, code: "ABCD2345"))
        XCTAssertEqual(PairLink.typed(address: "[fd7a:115c:a1e0::1]:47533", code: "ABCD2345")?.host, "fd7a:115c:a1e0::1")
        XCTAssertNil(PairLink.typed(address: "100.101.102.103", code: "ABCD-1234"), "1 is not in String's codes")
        XCTAssertNil(PairLink.typed(address: "100.101.102.103", code: "ABC"))
        XCTAssertNil(PairLink.typed(address: "", code: "ABCD2345"))
        XCTAssertNil(PairLink.typed(address: "100.101.102.103:port", code: "ABCD2345"))
    }

    func test_invalidHostsAreRejectedByTypedAddressesLinksAndStoredPairings() async throws {
        for host in ["a:b:c", "host/path", "host@other", "a..b", "10.200.10.999", "bad host", "-host"] {
            XCTAssertNil(PairLink.typed(address: host, code: "ABCD2345"), host)
            var link = URLComponents(string: "string-phone://pair")!
            link.queryItems = ["h": host, "p": "47533", "c": "ABCD2345"].map { URLQueryItem(name: $0.key, value: $0.value) }
            XCTAssertNil(PairLink.parse(try XCTUnwrap(link.url)), host)
            do throws(HubError) {
                _ = try await HubClient(host: host, port: 47533, session: StubProtocol.session()).snapshot(token: "t", etag: nil)
                XCTFail("Invalid host accepted")
            } catch {
                guard case .refused = error else { return XCTFail("Unexpected error for invalid address") }
            }
        }
    }

    func test_shownAsTheStringShowsIt() {
        XCTAssertEqual(PairLink(host: "h", port: 1, code: "ABCD2345").shownCode, "ABCD-2345")
    }

    /// A link from the QR code fills the Pair screen's boxes the way a person would type them, and reads back the same.
    func test_theAddressAsAPersonTypesIt() {
        let links = [
            PairLink(host: "100.64.0.1", port: 47533, code: "ABCD2345"),
            PairLink(host: "100.64.0.1", port: 5000, code: "ABCD2345"),
            PairLink(host: "fd7a:115c:a1e0::1", port: 5000, code: "ABCD2345"),
            PairLink(host: "fd7a:115c:a1e0::1", port: 47533, code: "ABCD2345"),
        ]
        XCTAssertEqual(links.map(\.shownAddress),
                       ["100.64.0.1", "100.64.0.1:5000", "[fd7a:115c:a1e0::1]:5000", "fd7a:115c:a1e0::1"])
        for link in links {
            XCTAssertEqual(PairLink.typed(address: link.shownAddress, code: link.shownCode), link)
        }
    }
}
