// Minor 3 on the phone's side: the always-allow signature (the shared vectors, and that it covers exactly what was
// shown), where a key stands with the Mac, push names and the relay request, and mixed versions. The Secure Enclave
// itself needs a real device; a software P-256 key stands in for it here.

import CryptoKit
import Foundation
@testable import RemoteProtocol
import XCTest

private struct V3: Decodable {
  struct Always: Decodable {
    var priv, key, open, commit, nonce, enrolBytesSha256, enrolSig, code, needDigest, cutNeedDigest, ruleDigest, bytesSha256, sig: String
    var at: Int64
    var need, cutNeed: JSONValue
  }
  var always: Always
  var pushKey, pushRef: String
}

final class MinorThreeTests: XCTestCase {
  var v: Vectors!
  private var a: V3!
  var need: Need!
  var link: Link!

  override func setUpWithError() throws {
    v = try Vectors.load()
    var url = URL(fileURLWithPath: #filePath)
    for _ in 0..<6 { url.deleteLastPathComponent() }
    a = try JSONDecoder().decode(V3.self, from: Data(contentsOf: url.appending(path: "crates/remote/tests/vectors.json")))
    need = try a.always.need.decode(Need.self)
    link = try Link(PairedMac(relay: "https://example.convex.cloud", name: "x", deviceId: v.deviceId, identity: v.identity(v.dev), macId: v.macId, macSignPub: v.mac.signPub, macBoxPub: v.mac.boxPub))
  }

  private func valid(_ sig: String, _ bytes: Data) throws -> Bool {
    let k = try P256.Signing.PublicKey(x963Representation: B64U.decode(a.always.key, length: 65))
    return k.isValidSignature(try P256.Signing.ECDSASignature(rawRepresentation: B64U.decode(sig, length: 64)), for: bytes)
  }

  func testAnAnswerCarriesTheRequestsDigest() {
    XCTAssertEqual(Command.answer(need: "1:a", .allowOnce, input: "ab").body, ["need": "1:a", "choice": "allow_once", "input": "ab"])
    XCTAssertEqual(Command.answer(need: "1:a", .deny).body, ["need": "1:a", "choice": "deny"])
    XCTAssertEqual(Command.answer(need: "1:a", .option("x"), input: nil).body, ["need": "1:a", "choice": "option", "option": "x"])
  }

  func testWhichPushServiceFromTheSigning() {
    func profile(_ entitlements: String) -> Data {
      Data([0x30, 0x82, 0xFF, 0x00]) + Data("<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict><key>Entitlements</key><dict>\(entitlements)</dict></dict></plist>".utf8) + Data([0xA0, 0x00, 0xFF])
    }
    XCTAssertEqual(PushEnv.of(profile: profile("<key>aps-environment</key><string>development</string>")), .sandbox)
    // An ad hoc build has a profile too, and uses the real service.
    XCTAssertEqual(PushEnv.of(profile: profile("<key>aps-environment</key><string>production</string>")), .production)
    // TestFlight and the App Store take the profile out; the Simulator never has one.
    XCTAssertEqual(PushEnv.of(profile: nil), .production)
    XCTAssertEqual(PushEnv.of(profile: nil, simulator: true), .sandbox)
    XCTAssertEqual(PushEnv.of(profile: Data("junk".utf8)), .sandbox)
    XCTAssertEqual(PushEnv.of(profile: profile("")), .sandbox)
  }

  func testVectors() throws {
    let rule = need.always[0], nonce = need.alwaysNonce!
    XCTAssertEqual(need.digest, a.always.needDigest)
    XCTAssertEqual(try a.always.cutNeed.decode(Need.self).digest, a.always.cutNeedDigest)
    XCTAssertEqual(rule.digest, a.always.ruleDigest)
    let bytes = alwaysBytes(macId: v.macId, deviceId: v.deviceId, need: need, rule: rule, nonce: nonce, at: a.always.at)
    XCTAssertEqual(hex(SHA256.hash(data: bytes)), a.always.bytesSha256)
    XCTAssertTrue(try valid(a.always.sig, bytes))
    let enrol = enrolBytes(macId: v.macId, deviceId: v.deviceId, key: a.always.key, open: a.always.open, nonce: a.always.nonce, at: a.always.at)
    XCTAssertEqual(hex(SHA256.hash(data: enrol)), a.always.enrolBytesSha256)
    XCTAssertTrue(try valid(a.always.enrolSig, enrol))
    XCTAssertFalse(try valid(a.always.sig, enrol))
    XCTAssertEqual(enrolCommit(macId: v.macId, deviceId: v.deviceId, key: a.always.key, open: a.always.open), a.always.commit)
    XCTAssertEqual(enrolCode(macId: v.macId, deviceId: v.deviceId, key: a.always.key, open: a.always.open, nonce: a.always.nonce), a.always.code)
    XCTAssertEqual(B64U.encode(link.keys.push), a.pushKey)
    XCTAssertEqual(link.pushRef("claude:abc"), a.pushRef)
  }

  func testASignedAnswerCoversExactlyWhatWasShown() throws {
    let soft = try P256.Signing.PrivateKey(rawRepresentation: B64U.decode(a.always.priv, length: 32))
    XCTAssertEqual(B64U.encode(soft.publicKey.x963Representation), a.always.key)
    let rule = need.always[0]
    var signed: Data?
    let s = try link.signAlways(need, rule: rule, at: a.always.at) {
      signed = $0
      return try soft.signature(for: $0).rawRepresentation
    }
    XCTAssertTrue(try valid(s.sig, try XCTUnwrap(signed)))
    var other = need!
    other.command = "rm -rf /"
    XCTAssertFalse(try valid(s.sig, alwaysBytes(macId: v.macId, deviceId: v.deviceId, need: other, rule: rule, nonce: s.nonce, at: s.at)))
    // All of what is shown, one thing at a time.
    let swaps: [(inout Need) -> Void] = [
      { $0.id = "3:req-1:58-9f3c2a1b7d5e4f60" }, { $0.session = "x" }, { $0.kind = "plan" }, { $0.tool = "x" }, { $0.summary = "x" }, { $0.explanation = "x" },
      { $0.risk = nil }, { $0.what = "x" }, { $0.plan = "x" }, { $0.questions[0].options[1] = "C" }, { $0.questions[0].multi = false }, { $0.questions[0].allowOther = true },
      { $0.diff?.path = "/x" }, { $0.diff?.before = "x" }, { $0.diff?.after = "x" }, { $0.diff?.cut = true }, { $0.diff = nil }, { $0.read?.what = "x" }, { $0.read?.why = "x" },
      { $0.read?.check = [] }, { $0.details[0].name = "x" }, { $0.details[1].value = "x" }, { $0.details.removeLast() }, { $0.cut = true }, { $0.input = "x" },
    ]
    for (i, f) in swaps.enumerated() {
      var n = need!
      f(&n)
      XCTAssertFalse(try valid(s.sig, alwaysBytes(macId: v.macId, deviceId: v.deviceId, need: n, rule: rule, nonce: s.nonce, at: s.at)), "\(i)")
    }
    var update = rule
    update.update = nil
    XCTAssertNotEqual(update.digest, rule.digest)
    // The Mac's own words about it may come later: still the request the person is reading.
    var late = need!
    late.risk = nil
    late.what = nil
    late.read = nil
    XCTAssertTrue(late.asked == need.asked && late.digest != need.digest)
    late.diff?.after = "x"
    XCTAssertNotEqual(late.asked, need.asked)
    let c = Command.answer(need: need.id, .always(s))
    XCTAssertEqual(c.type, "answer")
    XCTAssertEqual(c.body, ["need": "3:req-1:57-9f3c2a1b7d5e4f60", "choice": "always", "rule": "1", "nonce": .string(s.nonce), "at": .number(Double(a.always.at)), "sig": .string(s.sig)])
    // A rule the Mac didn't offer (the phone can't write one), or a request without a nonce: no Face ID, no answer.
    var wider = rule
    wider.rules = ["Bash"]
    XCTAssertThrowsError(try link.signAlways(need, rule: wider) { _ in XCTFail("asked for Face ID"); return Data() })
    // Nor for one the phone doesn't have whole.
    var part = need!
    part.cut = true
    XCTAssertThrowsError(try link.signAlways(part, rule: rule) { _ in XCTFail("asked for Face ID"); return Data() })
    part = need!
    part.input = "5f"
    XCTAssertNotEqual(part.digest, need.digest)
    other.alwaysNonce = nil
    XCTAssertThrowsError(try link.signAlways(other, rule: rule) { _ in XCTFail("asked for Face ID"); return Data() })
  }

  func testEnrolmentCommitsBeforeItSeesTheMacsNonce() throws {
    let soft = try P256.Signing.PrivateKey(rawRepresentation: B64U.decode(a.always.priv, length: 32))
    let sign: P256Sign = { try soft.signature(for: $0).rawRepresentation }
    var e = link.beginEnrol(key: a.always.key, open: a.always.open)
    let first = Command.enrolAlways(commit: e.commit)
    XCTAssertEqual(first.type, "enrol_always")
    // Neither the key nor what opens the commitment is in the first message.
    XCTAssertEqual(first.body, ["commit": .string(a.always.commit)])
    // Another enrolment's challenge: no Face ID, and this one can still go on.
    XCTAssertThrowsError(try link.finishEnrol(&e, challenge: AlwaysChallenge(commit: sha256Hex("x"), nonce: a.always.nonce)) { _ in XCTFail("asked for Face ID"); return Data() })
    // The challenge arrives beside the messages.
    let env = Envelope(t: "always_challenge", b: ["commit": .string(e.commit), "nonce": .string(a.always.nonce)])
    let ct = try seal(key: B64U.decode(v.m2d), dir: .m2d, macId: v.macId, deviceId: v.deviceId, counter: 5, plaintext: env.json())
    let out = link.take(InboxResult(ok: true, messages: [Queued(counter: 5, ciphertext: ct)]))
    XCTAssertEqual(out.messages, [])
    let s = try link.finishEnrol(&e, challenge: try XCTUnwrap(out.alwaysChallenge), at: a.always.at, sign: sign)
    XCTAssertEqual(s.code, a.always.code)
    XCTAssertTrue(try valid(s.sig, enrolBytes(macId: v.macId, deviceId: v.deviceId, key: s.key, open: s.open, nonce: a.always.nonce, at: s.at)))
    let c = Command.enrolAlwaysKey(s)
    XCTAssertEqual(c.type, "enrol_always_key")
    XCTAssertEqual(c.body, ["key": .string(a.always.key), "open": .string(a.always.open), "at": .number(Double(a.always.at)), "sig": .string(s.sig)])
    // A second nonce for the same commitment (someone trying for a code) gets nothing.
    XCTAssertThrowsError(try link.finishEnrol(&e, challenge: AlwaysChallenge(commit: e.commit, nonce: randomId())) { _ in XCTFail("asked for Face ID"); return Data() }) { XCTAssertEqual($0 as? AlwaysError, .otherEnrolment) }
    XCTAssertNotEqual(link.beginEnrol(key: a.always.key).commit, link.beginEnrol(key: a.always.key).commit)
  }

  func testWhereAKeyStands() throws {
    let key = a.always.key, h = sha256Hex(a.always.key)
    XCTAssertEqual(AlwaysKeyState().standing(of: key), .off)
    XCTAssertEqual(AlwaysKeyState(confirmed: h).standing(of: nil), .off)
    XCTAssertEqual(AlwaysKeyState(confirmed: h).standing(of: key), .on)
    XCTAssertEqual(AlwaysKeyState(confirmed: "other", pending: h).standing(of: key), .waiting)
    XCTAssertEqual(AlwaysKeyState(confirmed: "other").standing(of: key), .off)
    // It arrives beside the messages, so a screen that doesn't know it isn't handed an unknown one.
    let env = Envelope(t: "always_key", b: ["confirmed": .string(h), "pending": .null])
    let ct = try seal(key: B64U.decode(v.m2d), dir: .m2d, macId: v.macId, deviceId: v.deviceId, counter: 5, plaintext: env.json())
    let out = link.take(InboxResult(ok: true, messages: [Queued(counter: 5, ciphertext: ct)]))
    XCTAssertEqual(out.alwaysKey, AlwaysKeyState(confirmed: h))
    XCTAssertEqual(out.messages, [])
    XCTAssertEqual(out.ackUpTo, 5)
  }

  func testPush() throws {
    XCTAssertEqual(link.session(forPush: a.pushRef, among: ["claude:x", "claude:abc"]), "claude:abc")
    XCTAssertNil(link.session(forPush: a.pushRef, among: ["claude:x"]))
    XCTAssertNil(link.session(forPush: nil, among: ["claude:abc"]))
    XCTAssertEqual(pushChat(["aps": ["alert": ["body": "A chat needs you"]], "c": a.pushRef]), a.pushRef)
    XCTAssertNil(pushChat(["c": "claude:abc"]))
    let on = SetPush(link.mac, token: Data([0xAB, 0x01]), env: .production, rev: 1_763_640_000_001)
    XCTAssertEqual(on.fields, [v.macId, v.deviceId, "ab01", "production", "1763640000001"])
    XCTAssertEqual(on.rev, 1_763_640_000_001)
    XCTAssertEqual([SetPush.nextRev(after: 7, now: 5), SetPush.nextRev(after: 7, now: 20)], [8, 20])
    XCTAssertEqual(on.args["token"], "ab01")
    XCTAssertEqual(SetPush(link.mac, token: nil, env: .sandbox, rev: 1).fields[2], "")
    XCTAssertEqual(Command.presence(active: false).body, ["active": false, "minor": 3])
    XCTAssertEqual(Command.pushPrefs(needs: true, done: false).body, ["needs": true, "done": false])
  }

  func testARequestSaysWhatIsNotShown() throws {
    XCTAssertEqual(need.details, [Detail(name: "timeout", value: "5000"), Detail(name: "run_in_background", value: "false")])
    XCTAssertFalse(need.cut)
    let get = { (extra: String) in try JSONDecoder().decode(Need.self, from: Data(#"{"id":"1:r","session":"s","kind":"permission","tool":"Bash","summary":"x"\#(extra)}"#.utf8)) }
    XCTAssertFalse(try get("").cut)
    XCTAssertTrue(try get(#","cut":true"#).cut)
    // Parts this version can't read count as missing.
    XCTAssertTrue(try get(#","details":[{"name":"a","value":1}]"#).cut)
    XCTAssertTrue(try get(#","diff":{"path":1}"#).cut)
  }

  func testANeedFromAnOlderMacOffersNoRules() throws {
    let old = #"{"v":1,"id":"a","t":"need","at":1,"b":{"id":"1:r","session":"chat:1","kind":"permission","tool":"Bash","summary":"x"}}"#
    guard case .need(let n) = Inbound.from(try Envelope.parse(Data(old.utf8))) else { return XCTFail() }
    XCTAssertEqual(n.always, [])
    // A rule this version can't read whole is not offered; the request itself still is.
    let odd = #"{"v":1,"id":"a","t":"need","at":1,"b":{"id":"1:r","session":"chat:1","kind":"permission","tool":"Bash","summary":"x","always":[{"id":"0","label":"x"}],"always_nonce":"n"}}"#
    guard case .need(let m) = Inbound.from(try Envelope.parse(Data(odd.utf8))) else { return XCTFail() }
    XCTAssertEqual(m.always, [])
  }

  func testAgentPictures() throws {
    let json = #"{"k":"t:1","role":"tool","tool":"mcp__coool-device__show","text":"after.png","ok":true,"ts":5,"caption":"The new page","images":[{"key":"0123456789abcdef","name":"after.png"},{"key":"0123456789abcdee","name":"run.mp4","video":true}]}"#
    let it = try JSONDecoder().decode(LiveItem.self, from: Data(json.utf8))
    XCTAssertEqual(it.caption, "The new page")
    XCTAssertNil(it.shot)
    XCTAssertEqual(it.images, [ImageRef(key: "0123456789abcdef", name: "after.png"), ImageRef(key: "0123456789abcdee", name: "run.mp4", video: true)])
    let own = try JSONDecoder().decode(LiveItem.self, from: Data(#"{"k":"t:2","role":"tool","shot":true,"images":[{"key":"0123456789abcdef"}]}"#.utf8))
    XCTAssertEqual(own.shot, true)
    // A Mac before minor 3.
    let old = try JSONDecoder().decode(LiveItem.self, from: Data(#"{"k":"u:1","role":"user","text":"hi","images":[{"key":"k","name":"n"}]}"#.utf8))
    XCTAssertNil(old.caption)
    XCTAssertNil(old.images?[0].video)
  }

  /// Withdrawing a waiting request says so: it must not turn off a key in force.
  func testCancellingAnEnrolmentKeepsTheKey() throws {
    XCTAssertEqual(Command.cancelEnrol.type, "unenrol_always")
    XCTAssertEqual(Command.cancelEnrol.body, .object(["pending": .bool(true)]))
    XCTAssertEqual(Command.unenrolAlways.body, .object([:]))
  }
}
