import Foundation
import Security

enum Keychain {
    private struct Failure: LocalizedError {
        let status: OSStatus
        var errorDescription: String? { "Could not access ReelSignal’s Keychain entry (\(status))." }
    }

    static func load<Value: Decodable>(_ type: Value.Type, account: String) throws -> Value? {
        var query = item(account)
        query[kSecReturnData as String] = true
        var result: CFTypeRef?
        let status = SecItemCopyMatching(query as CFDictionary, &result)
        if status == errSecItemNotFound { return nil }
        guard status == errSecSuccess, let data = result as? Data else { throw Failure(status: status) }
        return try JSONDecoder().decode(type, from: data)
    }

    static func save<Value: Encodable>(_ value: Value, account: String) throws {
        let query = item(account)
        let attributes = [kSecValueData as String: try JSONEncoder().encode(value)]
        var status = SecItemUpdate(query as CFDictionary, attributes as CFDictionary)
        if status == errSecItemNotFound {
            status = SecItemAdd(query.merging(attributes) { _, new in new } as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw Failure(status: status) }
    }

    static func delete(account: String) throws {
        let status = SecItemDelete(item(account) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Failure(status: status) }
    }

    private static func item(_ account: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "org.valhalladev.ReelSignal",
            kSecAttrAccount as String: account
        ]
    }
}
