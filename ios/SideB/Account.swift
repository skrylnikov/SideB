import Foundation
import Security

enum Account {
  private static let key: [String: Any] = [
    kSecClass as String: kSecClassGenericPassword,
    kSecAttrService as String: "dev.dskr.sideb.session",
    kSecAttrAccount as String: "owner",
  ]
  private static func read() -> [String: String]? {
    var query = key
    query[kSecReturnData as String] = true
    var item: CFTypeRef?
    guard SecItemCopyMatching(query as CFDictionary, &item) == errSecSuccess,
      let data = item as? Data
    else { return nil }
    return try? JSONDecoder().decode([String: String].self, from: data)
  }
  static func restore(address: String) -> String? { read()?[address] }
  static func password(address: String) -> String? {
    guard address.lowercased().hasPrefix("https://"), let values = read(), values[address] != nil
    else { return nil }
    return values["password"]
  }
  static func clear() { SecItemDelete(key as CFDictionary) }
  static func save(address: String, token: String, password: String? = nil) -> Bool {
    var values = [address: token]
    if address.lowercased().hasPrefix("https://") { values["password"] = password }
    guard let data = try? JSONEncoder().encode(values) else { return false }
    let attributes: [String: Any] = [
      kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
      kSecValueData as String: data,
    ]
    let result = SecItemUpdate(key as CFDictionary, attributes as CFDictionary)
    if result == errSecItemNotFound {
      return SecItemAdd(key.merging(attributes) { _, v in v } as CFDictionary, nil) == errSecSuccess
    }
    return result == errSecSuccess
  }
}
