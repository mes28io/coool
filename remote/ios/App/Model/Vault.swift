// Where the pairing lives: the private keys (with the ids they belong to) in the iOS Keychain, this device only,
// never synced, never restored to another device; the counters (not secret) in UserDefaults.

import Foundation
import RemoteProtocol
import Security

enum Vault {
  private static let service = "sh.coool.remote"
  private static let account = "pairing"

  private static var query: [String: Any] {
    [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account,
     kSecAttrSynchronizable as String: kCFBooleanFalse!]
  }

  static func load() -> PairedMac? {
    guard let data = read(account) else { return nil }
    return try? JSONDecoder().decode(PairedMac.self, from: data)
  }

  @discardableResult
  static func save(_ m: PairedMac) -> Bool {
    guard let data = try? JSONEncoder().encode(m) else { return false }
    SecItemDelete(query as CFDictionary)
    var q = query
    q[kSecValueData as String] = data
    q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
  }

  /// The always-allow key: the Secure Enclave's own sealed form of it (useless on any other device), and the state of
  /// the faces and fingers it was made with (a hash iOS gives; a change makes the key unusable).
  struct AlwaysKey: Codable {
    var blob: Data
    var domain: Data?
  }

  static var alwaysKey: AlwaysKey? { read("always").flatMap { try? JSONDecoder().decode(AlwaysKey.self, from: $0) } }

  /// Keeps the key, or (nil) deletes it; whether it is kept.
  @discardableResult
  static func keepAlways(_ k: AlwaysKey?) -> Bool {
    var q = query
    q[kSecAttrAccount as String] = "always"
    SecItemDelete(q as CFDictionary)
    guard let k, let data = try? JSONEncoder().encode(k) else { return false }
    q[kSecValueData as String] = data
    q[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
    return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
  }

  private static func read(_ account: String) -> Data? {
    var q = query
    q[kSecAttrAccount as String] = account
    q[kSecReturnData as String] = true
    q[kSecMatchLimit as String] = kSecMatchLimitOne
    var out: CFTypeRef?
    return SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess ? out as? Data : nil
  }

  static func forget() {
    SecItemDelete(query as CFDictionary)
    keepAlways(nil)
    UserDefaults.standard.removeObject(forKey: "recvHighWater")
    UserDefaults.standard.removeObject(forKey: "sendCounter")
  }

  static var recvHighWater: UInt64 {
    get { UInt64(UserDefaults.standard.string(forKey: "recvHighWater") ?? "") ?? 0 }
    set { UserDefaults.standard.set(String(newValue), forKey: "recvHighWater") }
  }
  static var sendCounter: UInt64 {
    get { UInt64(UserDefaults.standard.string(forKey: "sendCounter") ?? "") ?? 0 }
    set { UserDefaults.standard.set(String(newValue), forKey: "sendCounter") }
  }
}
