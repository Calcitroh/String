import Foundation
import Security

/// This phone's pairing with String on the PC. The token is a secret: it lives only in the Keychain.
struct Pairing: Codable, Equatable, Sendable {
    var host: String
    var port: Int
    var token: String
    var phone: String
}

protocol PairingStore: Sendable {
    func load() -> Pairing?
    func save(_ pairing: Pairing) throws
    func clear()
}

/// The pairing in the iPhone's Keychain, readable after the first unlock (so a sync can run in the background) and
/// never carried to another phone by a backup.
struct KeychainPairingStore: PairingStore {
    let service: String

    init(service: String = "string.pairing") {
        self.service = service
    }

    private var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: "pc",
        ]
    }

    func load() -> Pairing? {
        var ask = query
        ask[kSecReturnData as String] = true
        ask[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        guard SecItemCopyMatching(ask as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
            return nil
        }
        return try? JSONDecoder().decode(Pairing.self, from: data)
    }

    func save(_ pairing: Pairing) throws {
        let data = try JSONEncoder().encode(pairing)
        SecItemDelete(query as CFDictionary)
        var add = query
        add[kSecValueData as String] = data
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        let status = SecItemAdd(add as CFDictionary, nil)
        guard status == errSecSuccess else {
            throw KeychainError(status: status)
        }
    }

    func clear() {
        SecItemDelete(query as CFDictionary)
    }
}

struct KeychainError: Error {
    let status: OSStatus
}

/// A pairing kept in memory, for tests and the screenshot mockups.
final class MemoryPairingStore: PairingStore, @unchecked Sendable {
    private let lock = NSLock()
    private var kept: Pairing?

    init(_ pairing: Pairing?) {
        kept = pairing
    }

    func load() -> Pairing? {
        lock.withLock { kept }
    }

    func save(_ pairing: Pairing) throws {
        lock.withLock { kept = pairing }
    }

    func clear() {
        lock.withLock { kept = nil }
    }
}
