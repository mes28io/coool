// Minor 3 (docs/REMOTE.md "Minor 3"): "always allow" signed by a key only Face ID or Touch ID can use, and push
// notifications. Mirrors crates/remote's proto.rs / rules.rs and remote/phone/src/protocol.mjs. No network and no UI
// of its own; `AlwaysAllowKey` is the one part that reaches the Secure Enclave (iOS shows the Face ID sheet).

import CryptoKit
import Foundation
import LocalAuthentication
import Security

// ---------------------------------------------------------------- the rules a request offers

/// One lasting permission the Mac's own approval page offers for a request, in its words.
public struct AlwaysRule: Codable, Equatable, Sendable, Identifiable {
  public var id: String
  /// "Always allow `npm test` commands in this project".
  public var label: String
  /// What it changes and where it is kept.
  public var detail: String
  /// "chat" (this chat only, nothing saved), "project" or "user" (every project).
  public var scope: String
  public var file: String?
  /// In the CLI's own syntax, when it has one.
  public var rules: [String]

  public init(id: String, label: String, detail: String, scope: String, file: String? = nil, rules: [String] = []) {
    self.id = id
    self.label = label
    self.detail = detail
    self.scope = scope
    self.file = file
    self.rules = rules
  }

  public init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    id = try c.decode(String.self, forKey: .id)
    label = try c.decode(String.self, forKey: .label)
    detail = try c.decode(String.self, forKey: .detail)
    scope = try c.decode(String.self, forKey: .scope)
    file = try c.decodeIfPresent(String.self, forKey: .file)
    rules = try c.decodeIfPresent([String].self, forKey: .rules) ?? []
  }

  public var digest: String { RemoteProtocol.digest([id, label, detail, scope, file ?? ""] + rules) }
}

extension Need {
  /// What identifies the request in an always-allow signature.
  public var digest: String { RemoteProtocol.digest([id, session, tool, summary, command ?? ""]) }
}

/// SHA-256 over the fields' own SHA-256s, so no field's content can pass for another field.
func digest(_ fields: [String]) -> String { sha256Hex(fields.map(sha256Hex).joined(separator: "\n")) }

// ---------------------------------------------------------------- what is signed

public func enrolBytes(macId: String, deviceId: String, key: String, at: Int64) -> Data {
  utf8([Remote.proto, "enrol-always", macId, deviceId, key, String(at)].joined(separator: "\n"))
}

public func alwaysBytes(macId: String, deviceId: String, need: Need, rule: AlwaysRule, nonce: String, at: Int64) -> Data {
  utf8([Remote.proto, "always-allow", macId, deviceId, need.digest, rule.digest, nonce, String(at)].joined(separator: "\n"))
}

/// The 6-digit code both ends show while an enrolment waits for the Mac's click.
public func enrolCode(macId: String, deviceId: String, key: String) -> String {
  let h = SHA256.hash(data: utf8([Remote.proto, "enrol-code", macId, deviceId, key].joined(separator: "\n")))
  return String(format: "%06u", h.prefix(4).reduce(UInt32(0)) { $0 << 8 | UInt32($1) } % 1_000_000)
}

/// An always-allow answer's fields (`Choice.always`).
public struct SignedAlways: Equatable, Sendable {
  public let rule, nonce: String
  public let at: Int64
  public let sig: String
}

/// `Command.enrolAlways`'s fields.
public struct SignedEnrol: Equatable, Sendable {
  public let key: String
  public let at: Int64
  public let sig: String
}

/// Signs with the phone's P-256 key: raw r ‖ s, 64 bytes. The app passes `AlwaysAllowKey.sign`.
public typealias P256Sign = (Data) throws -> Data

public enum AlwaysError: Error, Equatable, Sendable {
  /// The rule isn't one of this request's, or the Mac sent no nonce for it.
  case notOffered
}

/// Which key the Mac accepts (`always_key`), by SHA-256 of the public key as sent.
public struct AlwaysKeyState: Codable, Equatable, Sendable {
  public var confirmed: String?
  public var pending: String?
  /// The code to compare with the Mac's while pending.
  public var code: String?

  public init(confirmed: String? = nil, pending: String? = nil, code: String? = nil) {
    self.confirmed = confirmed
    self.pending = pending
    self.code = code
  }

  public enum Standing: Equatable, Sendable {
    /// Ask with `Command.enrolAlways`.
    case off
    /// Waiting for the click on the Mac, which shows this code.
    case waiting(code: String)
    case on
  }

  /// Where this phone's key stands. A key the Mac doesn't know (removed there, or made anew here) is off.
  public func standing(of key: String?) -> Standing {
    guard let key else { return .off }
    let h = sha256Hex(key)
    if confirmed == h { return .on }
    if pending == h, let code { return .waiting(code: code) }
    return .off
  }
}

extension Link {
  /// Asks for the signature (Face ID) over exactly this request and rule as shown. Send the answer at once: the Mac
  /// takes it for 60 seconds, once.
  public func signAlways(_ need: Need, rule: AlwaysRule, at: Int64 = nowMs(), sign: P256Sign) throws -> SignedAlways {
    guard need.always.contains(rule), let nonce = need.alwaysNonce else { throw AlwaysError.notOffered }
    let sig = try sign(alwaysBytes(macId: mac.macId, deviceId: mac.deviceId, need: need, rule: rule, nonce: nonce, at: at))
    return SignedAlways(rule: rule.id, nonce: nonce, at: at, sig: B64U.encode(sig))
  }

  /// `key`: `AlwaysAllowKey.publicKey`.
  public func enrolAlways(key: String, at: Int64 = nowMs(), sign: P256Sign) throws -> SignedEnrol {
    SignedEnrol(key: key, at: at, sig: B64U.encode(try sign(enrolBytes(macId: mac.macId, deviceId: mac.deviceId, key: key, at: at))))
  }

  /// The opaque name a chat has in a push notification.
  public func pushRef(_ session: String) -> String { hex(hmac(keys.push, session).prefix(16)) }

  /// The chat a tapped notification is about, among the ones the phone knows; nil: open the list.
  public func session(forPush ref: String?, among ids: some Sequence<String>) -> String? {
    guard let ref, isId(ref) else { return nil }
    return ids.first { pushRef($0) == ref }
  }
}

// ---------------------------------------------------------------- the Secure Enclave key

/// The key that signs always-allow answers. It is made in the Secure Enclave and can't leave it; every use needs Face
/// ID or Touch ID with the faces and fingers enrolled when it was made (adding one makes it unusable; there is no
/// passcode fallback). Then make a new one and enrol that: the Mac asks again.
public struct AlwaysAllowKey: Sendable {
  /// The Enclave's own sealed form, useless on any other device. Keep it in the Keychain beside the pairing.
  public let blob: Data
  /// The 65-byte public point, base64url: what the Mac is given.
  public let publicKey: String

  public static var isAvailable: Bool {
    SecureEnclave.isAvailable && LAContext().canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
  }

  public static func create() throws -> AlwaysAllowKey {
    var error: Unmanaged<CFError>?
    guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenUnlockedThisDeviceOnly, [.privateKeyUsage, .biometryCurrentSet], &error) else {
      throw error!.takeRetainedValue() as Error
    }
    let k = try SecureEnclave.P256.Signing.PrivateKey(compactRepresentable: false, accessControl: access)
    return AlwaysAllowKey(blob: k.dataRepresentation, publicKey: B64U.encode(k.publicKey.x963Representation))
  }

  /// A key made earlier; throws when this device can't open it any more.
  public init(blob: Data) throws {
    let k = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob)
    self.init(blob: blob, publicKey: B64U.encode(k.publicKey.x963Representation))
  }

  private init(blob: Data, publicKey: String) {
    self.blob = blob
    self.publicKey = publicKey
  }

  /// Shows Face ID with `reason` (say what the rule covers) and signs. Blocks until the person answers: call it off
  /// the main thread. One authentication, one signature.
  public func sign(_ bytes: Data, reason: String) throws -> Data {
    let ctx = LAContext()
    ctx.localizedReason = reason
    ctx.localizedFallbackTitle = ""
    ctx.touchIDAuthenticationAllowableReuseDuration = 0
    let k = try SecureEnclave.P256.Signing.PrivateKey(dataRepresentation: blob, authenticationContext: ctx)
    return try k.signature(for: bytes).rawRepresentation
  }
}

// ---------------------------------------------------------------- push notifications

/// Which of Apple's services a token belongs to: `sandbox` for a build signed for development, `production` for
/// TestFlight and the App Store.
public enum PushEnv: String, Sendable, Equatable { case sandbox, production }

/// The relay's `setPush` request: `fields` in the order it signs them, `args` by name.
public struct SetPush: Equatable, Sendable {
  public let fields: [String]
  public let args: [String: String]

  /// `token`: what `didRegisterForRemoteNotificationsWithDeviceToken` gave; nil turns notifications off.
  public init(_ mac: PairedMac, token: Data?, env: PushEnv) {
    let t = token.map { hex($0) } ?? ""
    fields = [mac.macId, mac.deviceId, t, env.rawValue]
    args = ["macId": mac.macId, "deviceId": mac.deviceId, "token": t, "env": env.rawValue]
  }
}

/// The chat's opaque id in a notification's `userInfo` (key `c`), for `Link.session(forPush:among:)`.
public func pushChat(_ userInfo: [AnyHashable: Any]) -> String? {
  (userInfo["c"] as? String).flatMap { isId($0) ? $0 : nil }
}
