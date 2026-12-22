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

  /// What a look in the Keychain found. "Not there" is only ever iOS's own word for it (errSecItemNotFound): before the
  /// iPhone is unlocked, or on a passing error, the item can't be read and is still there.
  enum Read<T> {
    case found(T)
    case none
    case failed(OSStatus)
  }

  static func load() -> Read<PairedMac> { decode(account) }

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

  static var alwaysKey: Read<AlwaysKey> { decode("always") }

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

  /// (errSecDecode: it is there, and isn't what this app writes.)
  private static func decode<T: Decodable>(_ account: String) -> Read<T> {
    switch read(account) {
    case .found(let d): (try? JSONDecoder().decode(T.self, from: d)).map(Read.found) ?? .failed(errSecDecode)
    case .none: .none
    case .failed(let s): .failed(s)
    }
  }

  #if DEBUG
    /// Tests: what the Keychain answers instead, by account.
    static var pretend: [String: OSStatus] = [:]
  #endif

  private static func read(_ account: String) -> Read<Data> {
    #if DEBUG
      if let s = pretend[account] { return .failed(s) }
    #endif
    var q = query
    q[kSecAttrAccount as String] = account
    q[kSecReturnData as String] = true
    q[kSecMatchLimit as String] = kSecMatchLimitOne
    var out: CFTypeRef?
    switch SecItemCopyMatching(q as CFDictionary, &out) {
    case errSecSuccess: return (out as? Data).map(Read.found) ?? .failed(errSecDecode)
    case errSecItemNotFound: return .none
    case let s: return .failed(s)
    }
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
