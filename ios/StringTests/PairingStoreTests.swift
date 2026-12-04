@testable import StringPhone
import XCTest

final class PairingStoreTests: XCTestCase {
    private let pairing = Pairing(host: "100.101.102.103", port: 47533, token: "tok", phone: "ph1")

    func test_keychainKeepsAndForgetsThePairing() throws {
        let store = KeychainPairingStore(service: "string.tests.\(UUID().uuidString)")
        defer { store.clear() }
        XCTAssertNil(store.load())
        try store.save(pairing)
        XCTAssertEqual(store.load(), pairing)
        var again = pairing
        again.token = "tok2"
        try store.save(again)
        XCTAssertEqual(store.load()?.token, "tok2", "a second save replaces the first")
        store.clear()
        XCTAssertNil(store.load())
    }

    func test_memoryStoreForTests() throws {
        let store = MemoryPairingStore(nil)
        XCTAssertNil(store.load())
        try store.save(pairing)
        XCTAssertEqual(store.load(), pairing)
        store.clear()
        XCTAssertNil(store.load())
    }
}

final class SnapshotCacheTests: XCTestCase {
    private var folder: URL!

    override func setUp() {
        super.setUp()
        folder = FileManager.default.temporaryDirectory.appending(path: "cache-\(UUID().uuidString)")
    }

    override func tearDown() {
        try? FileManager.default.removeItem(at: folder)
        super.tearDown()
    }

    func test_keepsTheLastCopy() throws {
        let cache = SnapshotCache(folder: folder)
        XCTAssertNil(cache.load())
        let at = Date(timeIntervalSince1970: 1_764_892_800)
        try cache.save(body: Data(#"{"api":1}"#.utf8), etag: #""abc""#, at: at)
        let kept = try XCTUnwrap(SnapshotCache(folder: folder).load())
        XCTAssertEqual(kept.body, Data(#"{"api":1}"#.utf8))
        XCTAssertEqual(kept.etag, #""abc""#)
        XCTAssertEqual(kept.at, at)
    }

    /// Thousands of songs' worth of library stays out of the phone's iCloud backup.
    func test_staysOutOfTheBackup() throws {
        try SnapshotCache(folder: folder).save(body: Data("{}".utf8), etag: "e", at: Date())
        let values = try folder.resourceValues(forKeys: [.isExcludedFromBackupKey])
        XCTAssertEqual(values.isExcludedFromBackup, true)
    }

    func test_aDamagedCopyReadsAsNone() throws {
        try SnapshotCache(folder: folder).save(body: Data("{}".utf8), etag: "e", at: Date())
        for file in try FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil) {
            try Data("garbage".utf8).write(to: file)
        }
        XCTAssertNil(SnapshotCache(folder: folder).load())
    }
}
