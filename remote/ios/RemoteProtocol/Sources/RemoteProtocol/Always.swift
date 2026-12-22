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
  /// The digest of the exact update the Mac's CLI gets when this is chosen. Nothing to show; signed with the rest.
  public var update: String?

  public init(id: String, label: String, detail: String, scope: String, file: String? = nil, rules: [String] = [], update: String? = nil) {
    self.id = id
    self.label = label
    self.detail = detail
    self.scope = scope
    self.file = file
    self.rules = rules
    self.update = update
  }

  public init(from decoder: Decoder) throws {
    let c = try decoder.container(keyedBy: CodingKeys.self)
    id = try c.decode(String.self, forKey: .id)
    label = try c.decode(String.self, forKey: .label)
    detail = try c.decode(String.self, forKey: .detail)
    scope = try c.decode(String.self, forKey: .scope)
    file = try c.decodeIfPresent(String.self, forKey: .file)
    rules = try c.decodeIfPresent([String].self, forKey: .rules) ?? []
    update = try c.decodeIfPresent(String.self, forKey: .update)
  }

  public var digest: String { RemoteProtocol.digest([id, label, detail, scope, file ?? "", update ?? ""] + rules) }
}

extension Need {
  /// What an always-allow signature says of the request: all the phone shows of it, and `input` for what it is on the
  /// Mac. Worked out from the fields as received, so what the person read is what the Mac checks. A field shown
  /// later belongs here too, on both ends.
  public var digest: String { digest(withWords: true) }

  /// The request itself, without the Mac's own words about it (`what`, `risk`, `read`), which can come a moment after
  /// it: the same until another request takes its place. For "is this still what I was reading?".
  public var asked: String { digest(withWords: false) }

  private func digest(withWords w: Bool) -> String {
    func flag(_ b: Bool) -> String { b ? "1" : "" }
    let asks = questions.map { RemoteProtocol.digest([$0.question, flag($0.multi), flag($0.allowOther)] + $0.options) }
    let change = diff.map { RemoteProtocol.digest([$0.path, $0.before, $0.after, flag($0.cut == true)]) } ?? ""
    let read = w ? self.read.map { RemoteProtocol.digest([$0.what, $0.why] + $0.check) } ?? "" : ""
    let more = details.map { RemoteProtocol.digest([$0.name, $0.value]) }
    let head = [id, session, kind, tool, summary, command ?? "", explanation ?? ""]
    let words = [w ? risk ?? "" : "", w ? what ?? "" : "", plan ?? ""]
    let parts = [RemoteProtocol.digest(asks), change, read, RemoteProtocol.digest(more), flag(cut), input ?? ""]
    return RemoteProtocol.digest(head + words + parts)
  }
}

/// SHA-256 over the fields' own SHA-256s, so no field's content can pass for another field.
func digest(_ fields: [String]) -> String { sha256Hex(fields.map(sha256Hex).joined(separator: "\n")) }

// ---------------------------------------------------------------- what is signed

/// The commitment to a new key the phone sends first. `open` (32 random hex digits) and the key follow once the Mac's
/// nonce is here, so neither end can choose its part of the code knowing the other's.
public func enrolCommit(macId: String, deviceId: String, key: String, open: String) -> String {
  sha256Hex([Remote.proto, "enrol-commit", macId, deviceId, key, open].joined(separator: "\n"))
}

public func enrolBytes(macId: String, deviceId: String, key: String, open: String, nonce: String, at: Int64) -> Data {
  utf8([Remote.proto, "enrol-always", macId, deviceId, key, open, nonce, String(at)].joined(separator: "\n"))
}

public func alwaysBytes(macId: String, deviceId: String, need: Need, rule: AlwaysRule, nonce: String, at: Int64) -> Data {
  utf8([Remote.proto, "always-allow", macId, deviceId, need.digest, rule.digest, nonce, String(at)].joined(separator: "\n"))
}

/// The 6-digit code each end works out and shows while an enrolment waits for the Mac's click.
public func enrolCode(macId: String, deviceId: String, key: String, open: String, nonce: String) -> String {
  let h = SHA256.hash(data: utf8([Remote.proto, "enrol-code", macId, deviceId, key, open, nonce].joined(separator: "\n")))
  return String(format: "%06u", h.prefix(4).reduce(UInt32(0)) { $0 << 8 | UInt32($1) } % 1_000_000)
}

/// An always-allow answer's fields (`Choice.always`).
public struct SignedAlways: Equatable, Sendable {
  public let rule, nonce: String
  public let at: Int64
  public let sig: String
}

/// An enrolment this phone began (`Link.beginEnrol`): send `Command.enrolAlways(commit)`, and give the Mac's answer to
/// `Link.finishEnrol`. Keep it in memory only; if anything goes wrong, begin another.
public struct AlwaysEnrolment: Equatable, Sendable {
  public let key, commit: String
  let open: String
  var used = false
}

/// The Mac's answer to `enrol_always` (`InboxOutcome.alwaysChallenge`).
public struct AlwaysChallenge: Codable, Equatable, Sendable {
  public var commit, nonce: String

  public init(commit: String, nonce: String) {
    self.commit = commit
    self.nonce = nonce
  }
}

/// `Command.enrolAlwaysKey`'s fields, and the code to show beside "confirm it on your Mac". Worked out here: the Mac
/// never sends one, and the person compares the two.
public struct SignedEnrol: Equatable, Sendable {
  public let key, open: String
  public let at: Int64
  public let sig, code: String
}

/// Signs with the phone's P-256 key: raw r ‖ s, 64 bytes. The app passes `AlwaysAllowKey.sign`.
public typealias P256Sign = (Data) throws -> Data

public enum AlwaysError: Error, Equatable, Sendable {
  /// The rule isn't one of this request's, the Mac sent no nonce for it, or the phone doesn't have the whole request.
  case notOffered
  /// The Mac's answer isn't to this enrolment, or this one had its answer already: begin another.
  case otherEnrolment
}

/// Which key the Mac accepts (`always_key`), by SHA-256 of the public key as sent.
public struct AlwaysKeyState: Codable, Equatable, Sendable {
  public var confirmed: String?
  public var pending: String?

  public init(confirmed: String? = nil, pending: String? = nil) {
    self.confirmed = confirmed
    self.pending = pending
  }

  public enum Standing: Equatable, Sendable {
    /// Ask with `Link.beginEnrol`.
    case off
    /// Waiting for the click on the Mac (15 minutes): show `SignedEnrol.code`. Without it any more (the app was
    /// restarted), begin another enrolment.
    case waiting
    case on
  }

  /// Where this phone's key stands. A key the Mac doesn't know (removed there, or made anew here) is off.
  public func standing(of key: String?) -> Standing {
    guard let key else { return .off }
    let h = sha256Hex(key)
    if confirmed == h { return .on }
    if pending == h { return .waiting }
    return .off
  }
}

extension Link {
  /// Asks for the signature (Face ID) over exactly this request and rule as shown. Send the answer at once: the Mac
  /// takes it for 60 seconds, once.
  public func signAlways(_ need: Need, rule: AlwaysRule, at: Int64 = nowMs(), sign: P256Sign) throws -> SignedAlways {
    guard !need.cut, need.input != nil, need.always.contains(rule), let nonce = need.alwaysNonce else { throw AlwaysError.notOffered }
    let sig = try sign(alwaysBytes(macId: mac.macId, deviceId: mac.deviceId, need: need, rule: rule, nonce: nonce, at: at))
    return SignedAlways(rule: rule.id, nonce: nonce, at: at, sig: B64U.encode(sig))
  }

  /// Step 1 of asking the Mac to accept a key; `key`: `AlwaysAllowKey.publicKey`. No Face ID yet.
  public func beginEnrol(key: String) -> AlwaysEnrolment { beginEnrol(key: key, open: randomId()) }

  func beginEnrol(key: String, open: String) -> AlwaysEnrolment {
    AlwaysEnrolment(key: key, commit: enrolCommit(macId: mac.macId, deviceId: mac.deviceId, key: key, open: open), open: open)
  }

  /// Step 2, on the Mac's `always_challenge` (it waits two minutes): asks for the one signature (Face ID). Send the
  /// result at once with `Command.enrolAlwaysKey` and show its `code`. An enrolment takes one challenge, whatever
  /// comes of it.
  public func finishEnrol(_ e: inout AlwaysEnrolment, challenge c: AlwaysChallenge, at: Int64 = nowMs(), sign: P256Sign) throws -> SignedEnrol {
    guard !e.used, c.commit == e.commit, isId(c.nonce) else { throw AlwaysError.otherEnrolment }
    e.used = true
    let sig = try sign(enrolBytes(macId: mac.macId, deviceId: mac.deviceId, key: e.key, open: e.open, nonce: c.nonce, at: at))
    return SignedEnrol(key: e.key, open: e.open, at: at, sig: B64U.encode(sig), code: enrolCode(macId: mac.macId, deviceId: mac.deviceId, key: e.key, open: e.open, nonce: c.nonce))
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

/// The relay's `setPush` request: `fields` in the order it signs them, and the arguments by name: `args`, and `rev`,
/// which goes as a number (a `Double` to Convex; an `Int64` there is another type, which the relay refuses).
public struct SetPush: Equatable, Sendable {
  public let fields: [String]
  public let args: [String: String]
  public let rev: Double

  /// `token`: what `didRegisterForRemoteNotificationsWithDeviceToken` gave; nil turns notifications off. `rev`: from
  /// `nextRev`, saved before it is sent. The relay refuses (`superseded`) any but the newest, so an "on" held back on
  /// its way can't undo a later "off". Only the very same request may be sent again under one `rev`.
  public init(_ mac: PairedMac, token: Data?, env: PushEnv, rev: Int64) {
    let t = token.map { hex($0) } ?? ""
    self.rev = Double(rev)
    fields = [mac.macId, mac.deviceId, t, env.rawValue, String(rev)]
    args = ["macId": mac.macId, "deviceId": mac.deviceId, "token": t, "env": env.rawValue]
  }

  /// The revision for the next change: above the last one used with this Mac, and above any lost one by the clock.
  public static func nextRev(after last: Int64, now: Int64 = nowMs()) -> Int64 { max(last + 1, now) }
}

/// The chat's opaque id in a notification's `userInfo` (key `c`), for `Link.session(forPush:among:)`.
public func pushChat(_ userInfo: [AnyHashable: Any]) -> String? {
  (userInfo["c"] as? String).flatMap { isId($0) ? $0 : nil }
}
