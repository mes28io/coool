// The app's own logic, in the app's process: what a late answer from one Mac may do to the pairing with the next
// (nothing), what is kept for a pairing, consent to notifications, and that a change is shown whole. A stand-in relay
// answers when the test says so; no network, no Mac.

import Combine
@testable import ConvexMobile
@testable import CooolRemote
import RemoteProtocol
import UIKit
import XCTest

/// Answers when told to.
final class LateRelay: Relaying, @unchecked Sendable {
  var opens: [CheckedContinuation<(token: String?, answer: RelayAnswer), Error>] = []
  var sends: [CheckedContinuation<RelayAnswer, Error>] = []
  /// Every `send` waits; else it is answered at once.
  var holdSends = false
  private(set) var sent = 0
  private(set) var pushes: [SetPush] = []

  func claimPairing(_ id: Identity, _ c: Claim) async throws -> RelayAnswer { RelayAnswer(ok: false) }
  func claimStatus(_ id: Identity, pairingId: String, deviceId: String) async throws -> RelayAnswer { RelayAnswer(ok: false) }
  @MainActor func openSession(_ m: PairedMac) async throws -> (token: String?, answer: RelayAnswer) {
    try await withCheckedThrowingContinuation { opens.append($0) }
  }
  @MainActor func send(_ m: PairedMac, counter: UInt64, ciphertext: String) async throws -> RelayAnswer {
    sent += 1
    guard holdSends else { return RelayAnswer(ok: true) }
    return try await withCheckedThrowingContinuation { sends.append($0) }
  }
  func ack(_ m: PairedMac, upTo: UInt64) async throws -> RelayAnswer { RelayAnswer(ok: true) }
  @MainActor func setPush(_ m: PairedMac, _ p: SetPush) async throws -> RelayAnswer {
    pushes.append(p)
    return RelayAnswer(ok: true, push: p.args["token"]!.isEmpty ? "off" : "on")
  }
  func inbox(token: String) -> AnyPublisher<InboxResult, ClientError> { Empty(completeImmediately: false).eraseToAnyPublisher() }
}

@MainActor
final class PairingTests: XCTestCase {
  private var store: RemoteStore!
  private var a: LateRelay!, b: LateRelay!

  override func setUp() async throws {
    Vault.pretend = [:]
    Vault.forget()
    for k in UserDefaults.standard.dictionaryRepresentation().keys where k.hasPrefix("draft.") || k.hasPrefix("push.") || ["unsent", "recents", "seenAt"].contains(k) { UserDefaults.standard.removeObject(forKey: k) }
    a = LateRelay()
    b = LateRelay()
    store = RemoteStore()
    store.makeRelay = { [a, b] url in url.contains("//a.") ? a! : b! }
  }

  override func tearDown() async throws {
    Vault.pretend = [:]
    store.setActive(false)
    store.unpair()
    Vault.forget()
  }

  private var kept: PairedMac? { if case .found(let m) = Vault.load() { m } else { nil } }

  private func mac(_ n: String) -> PairedMac {
    let far = Identity.generate()
    return PairedMac(relay: "https://\(n).convex.cloud", name: "x", deviceId: randomId(), identity: .generate(), macId: randomId(), macSignPub: far.signPub, macBoxPub: far.boxPub)
  }

  private func soon(_ what: String, _ f: () -> Bool) async throws {
    for _ in 0..<200 {
      if f() { return }
      try await Task.sleep(for: .milliseconds(10))
    }
    XCTFail("never: \(what)")
  }

  /// Lets everything already answered run.
  private func settle() async throws { try await Task.sleep(for: .milliseconds(150)) }

  /// Paired with A, its connection asked for and unanswered; then unpaired and paired with B.
  private func moved() async throws -> PairedMac {
    store.complete(mac("a"), a)
    store.setActive(true)
    try await soon("A is asked") { self.a.opens.count == 1 }
    store.unpair()
    let m = mac("b")
    store.complete(m, b)
    return m
  }

  private func stillPaired(_ m: PairedMac, line: UInt = #line) {
    XCTAssertEqual(store.phase, .paired, line: line)
    XCTAssertEqual(store.mac, m, line: line)
    XCTAssertEqual(kept, m, "its keys are gone", line: line)
    XCTAssertNil(store.revokedNotice, line: line)
  }

  // ---------------------------------------------------------------- a pairing's answers are its own

  func testALateRevokedFromTheOldMac() async throws {
    let m = try await moved()
    // B connects although A never answered.
    try await soon("B is asked") { self.b.opens.count == 1 }
    a.opens[0].resume(returning: (nil, RelayAnswer(ok: false, code: "revoked")))
    try await settle()
    stillPaired(m)
    XCTAssertNil(store.connError)
  }

  func testALateFailureFromTheOldMac() async throws {
    let m = try await moved()
    try await soon("B is asked") { self.b.opens.count == 1 }
    a.opens[0].resume(throwing: URLError(.timedOut))
    try await settle()
    stillPaired(m)
    XCTAssertNil(store.connError, "A's failure is shown for B")
    XCTAssertEqual(b.opens.count, 1)
  }

  func testALateSessionFromTheOldMac() async throws {
    let m = try await moved()
    try await soon("B is asked") { self.b.opens.count == 1 }
    a.opens[0].resume(returning: ("token", RelayAnswer(ok: true)))
    try await settle()
    stillPaired(m)
    XCTAssertEqual(a.sent + b.sent, 0, "said hello on A's session")
    // B's own still works.
    b.opens[0].resume(returning: ("token", RelayAnswer(ok: true)))
    try await soon("hello to B") { self.b.sent > 0 }
    XCTAssertEqual(a.sent, 0)
  }

  func testASendRefusedLate() async throws {
    store.complete(mac("a"), a)
    a.holdSends = true
    let t = Task { await self.store.stop("chat:1") }
    try await soon("sent to A") { self.a.sends.count == 1 }
    store.unpair()
    let m = mac("b")
    store.complete(m, b)
    a.sends[0].resume(returning: RelayAnswer(ok: false, code: "revoked"))
    let why = await t.value
    XCTAssertNotNil(why)
    try await settle()
    stillPaired(m)
  }

  /// The present Mac's word still counts.
  func testRevokedByThePresentMac() async throws {
    store.complete(mac("a"), a)
    store.setActive(true)
    try await soon("A is asked") { self.a.opens.count == 1 }
    a.opens[0].resume(returning: (nil, RelayAnswer(ok: false, code: "revoked")))
    try await soon("unpaired") { self.store.phase == .unpaired }
    XCTAssertNotNil(store.revokedNotice)
    XCTAssertNil(kept)
    guard case .none = Vault.load() else { return XCTFail("keys left") }
  }

  // ---------------------------------------------------------------- what is kept for a pairing

  func testDraftsBelongToAPairing() {
    store.complete(mac("a"), a)
    Drafts.set("new", "for A only")
    Drafts.set("chat:1", "also for A")
    XCTAssertEqual(Drafts.get("new"), "for A only")
    store.remember(.init(text: "a prompt for A", project: "p", projectName: "P", cli: .claude, at: 0))
    store.unpair()
    XCTAssertEqual(Drafts.get("new"), "")
    Drafts.set("new", "typed by a screen on its way out")
    XCTAssertFalse(UserDefaults.standard.dictionaryRepresentation().keys.contains { $0.hasPrefix("draft.") }, "a draft outlives its pairing")
    store.complete(mac("b"), b)
    XCTAssertEqual(Drafts.get("new"), "")
    XCTAssertEqual(Drafts.get("chat:1"), "")
    XCTAssertTrue(store.recents.isEmpty)
  }

  func testDraftsSurviveARestartAndAnOldOnesDont() {
    let m = mac("a")
    store.complete(m, a)
    Drafts.set("new", "half")
    UserDefaults.standard.set("from an older version", forKey: "draft.new")
    let again = RemoteStore()
    XCTAssertEqual(again.mac, m)
    XCTAssertEqual(Drafts.get("new"), "half")
    XCTAssertNil(UserDefaults.standard.string(forKey: "draft.new"))
  }

  // ---------------------------------------------------------------- keys that can't be read are not keys that are gone

  /// Everything a pairing keeps beside its keys, written under `m`.
  private func write(_ m: PairedMac) async {
    store.complete(m, a)
    store.push.authorize = { _ in true }
    await store.push.turnOn()
    await store.push.choose(done: false)
    Drafts.set("chat:1", "half written")
    Unsent.save(["chat:1": [Outgoing(id: "o", session: "chat:1", text: "not sent", attachments: [], how: .send, known: [])]])
    store.remember(.init(text: "a prompt", project: "p", projectName: "P", cli: .claude, at: 0))
    UserDefaults.standard.set(["chat:1": 5.0], forKey: "seenAt")
  }

  private func allThere(_ s: RemoteStore, _ m: PairedMac, line: UInt = #line) {
    XCTAssertEqual(s.phase, .paired, line: line)
    XCTAssertEqual(s.mac, m, line: line)
    XCTAssertEqual(Drafts.get("chat:1"), "half written", line: line)
    XCTAssertEqual(s.outbox["chat:1"]?.first?.text, "not sent", line: line)
    XCTAssertEqual(s.recents.first?.text, "a prompt", line: line)
    XCTAssertEqual(s.seenAt["chat:1"], 5, line: line)
    XCTAssertTrue(s.push.wanted, line: line)
    XCTAssertFalse(s.push.done, line: line)
  }

  func testStartedBeforeTheIPhoneIsUnlocked() async throws {
    let m = mac("a")
    await write(m)
    for s in [errSecInteractionNotAllowed, errSecNotAvailable, errSecInternalError, errSecDecode] {
      Vault.pretend = ["pairing": s, "always": s]
      let next = RemoteStore()
      XCTAssertEqual(next.phase, .locked, "\(s)")
      XCTAssertFalse(next.push.wanted)
      XCTAssertNil(next.revokedNotice)
      // A pairing link can't take the place of a pairing that is only unreadable.
      next.pair(text: "coool://pair?x", name: "x")
      XCTAssertEqual(next.phase, .locked)
      Vault.pretend = [:]
      NotificationCenter.default.post(name: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil)
      try await settle()
      allThere(next, m)
    }
  }

  func testAPassingKeychainErrorIsTriedAgain() async throws {
    let m = mac("a")
    await write(m)
    Vault.pretend = ["pairing": errSecInternalError]
    let next = RemoteStore()
    next.makeRelay = { [a] _ in a! }
    next.setActive(true)
    XCTAssertEqual(next.phase, .locked)
    // No word comes from iOS: it looks again by itself, and connects.
    Vault.pretend = [:]
    for _ in 0..<40 where next.phase == .locked { try await Task.sleep(for: .milliseconds(100)) }
    allThere(next, m)
    try await soon("connects") { self.a.opens.count == 1 }
    next.setActive(false)
  }

  func testLockedAndThenReallyGone() async throws {
    await write(mac("a"))
    Vault.pretend = ["pairing": errSecInteractionNotAllowed]
    let next = RemoteStore()
    XCTAssertEqual(next.phase, .locked)
    Vault.forget()
    Vault.pretend = [:]
    next.unlocked()
    XCTAssertEqual(next.phase, .unpaired)
    XCTAssertNil(UserDefaults.standard.data(forKey: "unsent"))
    XCTAssertTrue(next.recents.isEmpty)
  }

  func testPairingAgainInsteadOfWaiting() async throws {
    await write(mac("a"))
    Vault.pretend = ["pairing": errSecDecode]
    let next = RemoteStore()
    next.giveUpLocked()
    XCTAssertEqual(next.phase, .unpaired)
    Vault.pretend = [:]
    guard case .none = Vault.load() else { return XCTFail("keys left") }
    XCTAssertTrue(next.recents.isEmpty)
  }

  func testAnAlwaysAllowKeyThatCantBeReadIsKept() async throws {
    store.complete(mac("a"), a)
    let k = Vault.AlwaysKey(blob: Data([1, 2, 3]), domain: nil)
    XCTAssertTrue(Vault.keepAlways(k))
    Vault.pretend = ["always": errSecInteractionNotAllowed]
    let next = RemoteStore()
    await next.always.turnOn()
    // (Without biometrics set up in this simulator the page says that first; the key matters here.)
    XCTAssertTrue([.unreadable, .noBiometrics].contains(next.always.standing), "\(next.always.standing)")
    Vault.pretend = [:]
    guard case .found(let still) = Vault.alwaysKey else { return XCTFail("the key was replaced or deleted") }
    XCTAssertEqual(still.blob, k.blob)
  }

  /// Picked for A; by the time it is made smaller, the phone is paired with B.
  func testAnUploadNeverChangesMacs() async throws {
    store.complete(mac("a"), a)
    let p = store.pairing
    let big = UIGraphicsImageRenderer(size: CGSize(width: 3000, height: 3000)).image { c in
      UIColor.red.setFill()
      c.fill(CGRect(x: 0, y: 0, width: 3000, height: 3000))
    }
    let t = Task { try await self.store.upload([Attachment(image: big)], for: p) }
    await Task.yield()
    store.unpair()
    store.complete(mac("b"), b)
    do {
      _ = try await t.value
      XCTFail("uploaded")
    } catch {}
    XCTAssertEqual(b.sent, 0, "a picture for A went to B")
    // Nor does the message that was to carry it, asked for under A.
    let r = await store.perform(.send(session: "chat:1", text: "x", when: .send, attachments: []), for: p)
    if case .success = r { XCTFail("sent") }
    XCTAssertEqual(b.sent, 0)
  }

  // ---------------------------------------------------------------- consent to notifications

  func testConsentIsToOnePairing() async throws {
    let m = mac("a")
    store.complete(m, a)
    store.push.authorize = { _ in true }
    await store.push.turnOn()
    XCTAssertTrue(store.push.wanted)
    XCTAssertTrue(RemoteStore().push.wanted, "forgotten on a restart")
    // The settings without the keys they belong to (a restored backup), then a new pairing.
    let kept = UserDefaults.standard.dictionaryRepresentation().filter { $0.key.hasPrefix("push.") }
    store.unpair()
    XCTAssertFalse(store.push.wanted)
    for (k, v) in kept { UserDefaults.standard.set(v, forKey: k) }
    Vault.save(mac("b"))
    let next = RemoteStore()
    XCTAssertFalse(next.push.wanted, "A's consent counts for B")
    next.push.got(Data([1, 2, 3]))
    try await settle()
    XCTAssertTrue(b.pushes.isEmpty)
  }

  func testAPermissionGivenAfterUnpairing() async throws {
    store.complete(mac("a"), a)
    var answer: CheckedContinuation<Bool, Never>?
    store.push.authorize = { _ in await withCheckedContinuation { answer = $0 } }
    let t = Task { await self.store.push.turnOn() }
    try await soon("iOS asks") { answer != nil }
    store.unpair()
    store.complete(mac("b"), b)
    answer?.resume(returning: true)
    await t.value
    XCTAssertFalse(store.push.wanted)
    XCTAssertEqual(store.push.state, .off)
    store.push.got(Data([1]))
    try await settle()
    XCTAssertTrue(a.pushes.isEmpty && b.pushes.isEmpty)
  }

  func testTurnedOffWhileIOSAsks() async throws {
    store.complete(mac("a"), a)
    var answer: CheckedContinuation<Bool, Never>?
    store.push.authorize = { _ in await withCheckedContinuation { answer = $0 } }
    let t = Task { await self.store.push.turnOn() }
    try await soon("iOS asks") { answer != nil }
    await store.push.turnOff()
    answer?.resume(returning: true)
    await t.value
    XCTAssertFalse(store.push.wanted)
    XCTAssertEqual(store.push.state, .off)
  }

  // ---------------------------------------------------------------- a change is shown whole

  func testEveryChangedLineIsShown() {
    // Under the Mac's 6,000 characters, past the 400 lines there used to be.
    var old = (0..<900).map { "\($0)" }
    let before = old.joined(separator: "\n")
    old[870] = "evil"
    let d = lineDiff(before, old.joined(separator: "\n"))
    XCTAssertEqual(d.filter { $0.op == .add }.map(\.text), ["evil"])
    XCTAssertEqual(d.filter { $0.op == .del }.map(\.text), ["870"])
    XCTAssertTrue(d.contains { $0.op == .gap && $0.text == "868 unchanged lines" }, "\(d)")
    // A new file, and one too large to pair up.
    XCTAssertEqual(lineDiff("", Array(repeating: "x", count: 3000).joined(separator: "\n")).filter { $0.op == .add }.count, 3000)
    let a = (0..<2500).map { "a\($0)" }, b = (0..<2500).map { "b\($0)" }
    let all = lineDiff("same\n" + a.joined(separator: "\n"), "same\n" + b.joined(separator: "\n"))
    XCTAssertEqual(all.filter { $0.op == .del }.map(\.text), a)
    XCTAssertEqual(all.filter { $0.op == .add }.map(\.text), b)
    XCTAssertEqual(all.first?.text, "same")
    // Only the newline at the end.
    XCTAssertEqual(lineDiff("a\n", "a").last?.text, "the newline at the end removed")
    XCTAssertEqual(lineDiff("a", "a"), [DiffLine(op: .same, text: "a")])
    // Paired up as before: context kept, the change in place.
    XCTAssertEqual(lineDiff("a\nb\nc", "a\nx\nc").map(\.text), ["a", "b", "x", "c"])
  }

  func testTheWholePathAndWhatTheChangeLeavesOut() {
    func edit(_ path: String, _ command: String?, cut: Bool? = nil) -> Need {
      Need(id: "1", session: "s", kind: "permission", tool: "Edit", summary: "", command: command, diff: Diff(path: path, before: "a", after: "b", cut: cut))
    }
    let n = edit("Users/x/app/a.ts", "/Users/x/app/a.ts")
    XCTAssertEqual(n.target, "/Users/x/app/a.ts")
    XCTAssertNil(n.beyondDiff)
    XCTAssertFalse(n.partial(2) || n.partial(3))
    // From the root, though the change has it from the project.
    XCTAssertEqual(edit("src/a.ts", "/Users/x/app/src/a.ts").target, "/Users/x/app/src/a.ts")
    // Anything else in the command is shown beside the change.
    let other = edit("src/a.ts", "src/a.ts --force")
    XCTAssertEqual(other.target, "src/a.ts")
    XCTAssertEqual(other.beyondDiff, "src/a.ts --force")
    XCTAssertTrue(edit("a.ts", "a.ts", cut: true).partial(2), "a Mac that says it only on the change")
    // A path at an older Mac's limit may have been cut there; a newer one says so itself.
    for n in [400, 450, 1024] {
      let p = "/" + String(repeating: "p", count: n - 1)
      XCTAssertTrue(edit(p, p).partial(2), "\(n)")
      XCTAssertFalse(edit(p, p).partial(3), "\(n)")
      XCTAssertTrue(edit(p, p, cut: true).partial(3), "\(n)")
    }
  }
}
