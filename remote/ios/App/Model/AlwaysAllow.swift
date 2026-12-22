// "Always allow" from the phone (docs/REMOTE.md "Minor 3"): this phone's key, made in the Secure Enclave and usable only
// with Face ID or Touch ID; asking the Mac to accept it (the person compares a code and clicks there); and signing one
// of the lasting permissions the Mac offered for a request. The protocol's side is RemoteProtocol/Always.swift.

import CryptoKit
import Foundation
import LocalAuthentication
import Observation
import RemoteProtocol
import UIKit

/// The key as this file needs it: the Enclave's, or a stand-in in demo mode.
struct AlwaysSigner: Sendable {
  let publicKey: String
  let sign: @Sendable (Data, _ reason: String) throws -> Data

  init(publicKey: String, sign: @escaping @Sendable (Data, String) throws -> Data) {
    self.publicKey = publicKey
    self.sign = sign
  }

  init(_ k: AlwaysAllowKey) { self.init(publicKey: k.publicKey) { try k.sign($0, reason: $1) } }
}

@MainActor
@Observable
final class AlwaysAllow {
  enum Standing: Equatable {
    /// The Mac's coool is from before this.
    case oldMac
    case noBiometrics
    /// The key is there and can't be read just now.
    case unreadable
    case off
    /// Asking the Mac for its part.
    case asking
    /// The Face ID or Touch ID prompt is up.
    case scanning
    /// Waiting for the click on the Mac; without the code when the app was restarted since.
    case waiting(code: String?)
    case on
  }

  private enum Step: Equatable { case none, asking, scanning, waiting(String) }

  /// What went wrong, or why it went off, in a sentence.
  var trouble: String?
  private var step = Step.none
  private var state: AlwaysKeyState?
  private var signer: AlwaysSigner?
  private var bio = true
  private var unreadable = false
  @ObservationIgnored private var enrolment: AlwaysEnrolment?
  /// The key was sent, and the Mac listed the request since (so its going away means something).
  @ObservationIgnored private var sent = false
  @ObservationIgnored private var listed = false
  @ObservationIgnored private var expiry: Task<Void, Never>?
  @ObservationIgnored private unowned let store: RemoteStore

  init(_ store: RemoteStore) {
    self.store = store
    guard !store.demo else { return }
    state = UserDefaults.standard.data(forKey: "alwaysMac").flatMap { try? JSONDecoder().decode(AlwaysKeyState.self, from: $0) }
    check()
  }

  #if DEBUG
    /// The demo's Mac and a software key.
    func pretend(_ s: AlwaysSigner?, _ st: AlwaysKeyState?, bio: Bool = true) {
      signer = s
      state = st
      self.bio = bio
    }
  #endif

  // ---------------------------------------------------------------- where it stands

  var standing: Standing {
    if store.macMinor > 0, store.macMinor < 3 { return .oldMac }
    switch step {
    case .asking: return .asking
    case .scanning: return .scanning
    case .waiting(let code): return .waiting(code: code)
    case .none: break
    }
    if !bio { return .noBiometrics }
    if unreadable { return .unreadable }
    switch state?.standing(of: signer?.publicKey) ?? .off {
    case .off: return .off
    case .waiting: return .waiting(code: nil)
    case .on: return .on
    }
  }

  /// "Face ID" or "Touch ID", as this phone has it.
  static let biometry: String = {
    let c = LAContext()
    _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    return c.biometryType == .faceID ? "Face ID" : "Touch ID"
  }()

  /// Whether the phone's biometrics can still open the key: a face or finger added or removed since it was made ends it
  /// for good (the Enclave refuses it), so it is dropped here rather than failing at the next request.
  func check() {
    guard !store.demo else { return }
    let c = LAContext()
    var e: NSError?
    let ok = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: &e)
    // Locked after too many tries: still set up.
    bio = ok || e?.code == LAError.biometryLockout.rawValue
    let k: Vault.AlwaysKey
    switch Vault.alwaysKey {
    case .found(let x): k = x
    case .none:
      unreadable = false
      return
    case .failed(let s):
      // Not the same as none: making another would end the one the Mac takes. (One that is damaged can only be replaced.)
      unreadable = signer == nil && s != errSecDecode
      return
    }
    unreadable = false
    if signer == nil { signer = (try? AlwaysAllowKey(blob: k.blob)).map(AlwaysSigner.init) }
    let now = c.evaluatedPolicyDomainState
    if (now != nil && k.domain != nil && now != k.domain) || e?.code == LAError.biometryNotEnrolled.rawValue { changed() }
  }

  private func changed() {
    Vault.keepAlways(nil)
    signer = nil
    reset()
    trouble = "The faces or fingerprints on this iPhone changed, so its key for always allow stopped working. Turn it on again to make a new one."
  }

  private func reset() {
    step = .none
    enrolment = nil
    sent = false
    listed = false
    expiry?.cancel()
  }

  // ---------------------------------------------------------------- turning it on

  func turnOn() async {
    trouble = nil
    check()
    guard bio, !unreadable, store.macMinor == 0 || store.macMinor >= 3, step == .none || isWaiting, let link = store.link else { return }
    reset()
    do {
      if signer == nil { signer = try make() }
    } catch {
      trouble = "This iPhone couldn't make a key for \(Self.biometry). Try again."
      return
    }
    guard let signer else { return }
    if state?.pending != nil {
      // One is still waiting there (asked before this app was restarted, say), and the Mac takes no second: that one is
      // withdrawn. A key in force stays.
      step = .asking
      let r = await store.perform(.cancelEnrol, timeout: 15)
      guard step == .asking, enrolment == nil else { return }
      switch r {
      case .success(let a) where a.ok: break
      case .success(let a): return fail(RemoteStore.refusal(a.error, "Your Mac refused."))
      case .failure(let x): return fail(x.localizedDescription)
      }
    }
    let e = link.beginEnrol(key: signer.publicKey)
    enrolment = e
    step = .asking
    let r = await store.perform(.enrolAlways(commit: e.commit), timeout: 15)
    // The challenge may have come first (`challenge` below goes on from there).
    guard step == .asking, enrolment == e else { return }
    switch r {
    case .success(let a) where a.ok:
      try? await Task.sleep(for: .seconds(10))
      guard step == .asking, enrolment == e else { return }
      fail("Your Mac didn't go on with it. Try again.")
    case .success(let a): fail(a.error == "rate_limited" ? "That's five tries in an hour. Try again later." : RemoteStore.refusal(a.error, "Your Mac refused."))
    case .failure(let x) where x is RemoteStore.PerformError && store.macOnline():
      fail("Your Mac didn't answer. It may need a newer coool: update it there, then try again.")
    case .failure(let x): fail(x.localizedDescription)
    }
  }

  private var isWaiting: Bool { if case .waiting = step { true } else { false } }

  private func make() throws -> AlwaysSigner {
    #if DEBUG
      if store.demo { return Demo.signer() }
    #endif
    let k = try AlwaysAllowKey.create()
    let c = LAContext()
    _ = c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil)
    // Before the Mac hears of it: a key it accepts must still be here after a restart.
    guard Vault.keepAlways(Vault.AlwaysKey(blob: k.blob, domain: c.evaluatedPolicyDomainState)) else { throw CocoaError(.fileWriteUnknown) }
    return AlwaysSigner(k)
  }

  /// The Mac's nonce: the one prompt, then the key goes, and the code is shown.
  func challenge(_ c: AlwaysChallenge) {
    guard step == .asking, let e = enrolment, e.commit == c.commit, let link = store.link, let signer else { return }
    step = .scanning
    let p = store.pairing
    Task {
      do {
        let s = try await Self.aside {
          var e = e
          return try link.finishEnrol(&e, challenge: c) { try signer.sign($0, "Turn on always allow from this iPhone") }
        }
        guard step == .scanning, enrolment == e else { return }
        sent = true
        let answer = await store.perform(.enrolAlwaysKey(s), for: p)
        // (Refused, withdrawn or unpaired meanwhile.)
        guard step == .scanning, enrolment == e else { return }
        switch answer {
        case .success(let r) where r.ok:
          // (Already accepted before: the Mac says so at once, with nothing to click.)
          if state?.standing(of: signer.publicKey) == .on { done(); return }
          step = .waiting(s.code)
          expiry = Task {
            try? await Task.sleep(for: .seconds(15 * 60))
            if !Task.isCancelled, isWaiting { fail("Nobody clicked Allow on the Mac within 15 minutes. Try again.") }
          }
        case .success(let r): fail(RemoteStore.refusal(r.error, "Your Mac refused."))
        case .failure(let x): fail(x.localizedDescription)
        }
      } catch {
        guard step == .scanning, enrolment == e else { return }
        fail(why(error))
      }
    }
  }

  /// `always_key`: which key the Mac takes, said after each snapshot and on every change.
  func take(_ s: AlwaysKeyState) {
    state = s
    if !store.demo { UserDefaults.standard.set(try? JSONEncoder().encode(s), forKey: "alwaysMac") }
    switch s.standing(of: signer?.publicKey) {
    case .on: if isWaiting { done() }
    case .waiting: if sent { listed = true }
    // (Also before the Mac's answer to the key is taken up here.)
    case .off: if listed { fail("It wasn't allowed on the Mac, or the request ran out. Nothing changed.") }
    }
  }

  private func done() {
    reset()
    trouble = nil
    UINotificationFeedbackGenerator().notificationOccurred(.success)
  }

  private func fail(_ t: String?) {
    reset()
    trouble = t
    if t != nil { UINotificationFeedbackGenerator().notificationOccurred(.error) }
  }

  /// Off, or the request withdrawn. The key goes from this phone whatever the Mac says, so nothing here can sign.
  func turnOff() async {
    reset()
    trouble = nil
    forgetKey()
    let p = store.pairing
    if case .success(let r) = await store.perform(.unenrolAlways), r.ok { return }
    guard store.pairing == p else { return }
    trouble = "It's off on this iPhone. Your Mac may still list it: you can turn it off there too, in Settings > Remote."
  }

  private func forgetKey() {
    signer = nil
    unreadable = false
    if !store.demo { Vault.keepAlways(nil) }
  }

  /// Unpaired: nothing is left of it.
  func forget() {
    reset()
    trouble = nil
    state = nil
    forgetKey()
    UserDefaults.standard.removeObject(forKey: "alwaysMac")
  }

  // ---------------------------------------------------------------- using it

  enum Outcome: Equatable { case done, cancelled, failed(String) }

  /// Signs exactly the request and rule on screen, and sends the answer at once (the Mac takes it for a minute, once).
  func answer(_ n: Need, _ rule: AlwaysRule) async -> Outcome {
    check()
    guard standing == .on, let link = store.link, let signer else { return .failed(trouble ?? (unreadable ? "This iPhone's key can't be read just now. Try again in a moment." : "Always allow isn't on for this iPhone.")) }
    let p = store.pairing
    let s: SignedAlways
    do {
      s = try await Self.aside { try link.signAlways(n, rule: rule) { try signer.sign($0, rule.label) } }
    } catch AlwaysError.notOffered {
      return .failed("Your Mac doesn't offer that for this request.")
    } catch {
      return why(error).map(Outcome.failed) ?? .cancelled
    }
    return await store.answer(n, .always(s), for: p).map(Outcome.failed) ?? .done
  }

  /// The prompt blocks until the person answers it: never on the main thread, nor on one of Swift's few.
  private static func aside<T: Sendable>(_ f: @escaping @Sendable () throws -> T) async throws -> T {
    try await withCheckedThrowingContinuation { c in
      DispatchQueue.global(qos: .userInitiated).async { c.resume(with: Result(catching: f)) }
    }
  }

  /// Why the prompt gave no signature; nil when the person (or iOS) put it away.
  private func why(_ e: Error) -> String? {
    let n = e as NSError
    let la = n.domain == LAError.errorDomain ? n : n.userInfo[NSUnderlyingErrorKey] as? NSError
    if la?.domain == LAError.errorDomain, let c = la.flatMap({ LAError.Code(rawValue: $0.code) }) {
      switch c {
      case .userCancel, .appCancel, .systemCancel, .userFallback: return nil
      case .biometryLockout: return "\(Self.biometry) is locked after too many tries. Lock the iPhone, unlock it with its passcode, then try again."
      case .authenticationFailed: return "\(Self.biometry) didn't recognise you. Try again."
      default: break
      }
    }
    check()
    return trouble ?? "\(Self.biometry) couldn't be used for that. Try again. If you added a face or finger lately, turn always allow off and on in Settings."
  }
}
