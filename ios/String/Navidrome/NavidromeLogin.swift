import Foundation
import Security

/// The Navidrome login the songs come from, as the person typed it in Settings.
struct NavidromeLogin: Codable, Equatable, Sendable {
    var address: String
    var user: String
    var password: String
}

/// The Navidrome login in the iPhone's Keychain, readable after the first unlock (so downloads can run in the
/// background) and never carried to another phone by a backup.
struct KeychainNavidromeLoginStore: Sendable {
    let service: String

    init(service: String = "string.navidrome") {
        self.service = service
    }

    private var query: [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: service,
            kSecAttrAccount as String: "navidrome",
        ]
    }

    func load() -> NavidromeLogin? {
        var ask = query
        ask[kSecReturnData as String] = true
        ask[kSecMatchLimit as String] = kSecMatchLimitOne
        var found: CFTypeRef?
        guard SecItemCopyMatching(ask as CFDictionary, &found) == errSecSuccess, let data = found as? Data else {
            return nil
        }
        return try? JSONDecoder().decode(NavidromeLogin.self, from: data)
    }

    func save(_ login: NavidromeLogin) throws {
        let data = try JSONEncoder().encode(login)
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
