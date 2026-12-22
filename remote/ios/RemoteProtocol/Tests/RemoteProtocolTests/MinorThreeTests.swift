// Minor 3 on the phone's side: the always-allow signature (the shared vectors, and that it covers exactly what was
// shown), where a key stands with the Mac, push names and the relay request, and mixed versions. The Secure Enclave
// itself needs a real device; a software P-256 key stands in for it here.

import CryptoKit
import Foundation
@testable import RemoteProtocol
import XCTest

private struct V3: Decodable {
  struct Always: Decodable {
    var priv, key, enrolBytesSha256, enrolSig, code, needDigest, ruleDigest, bytesSha256, sig: String
    var at: Int64
    var need: JSONValue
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

  func testVectors() throws {
    let rule = need.always[0], nonce = need.alwaysNonce!
    XCTAssertEqual(need.digest, a.always.needDigest)
    XCTAssertEqual(rule.digest, a.always.ruleDigest)
    let bytes = alwaysBytes(macId: v.macId, deviceId: v.deviceId, need: need, rule: rule, nonce: nonce, at: a.always.at)
    XCTAssertEqual(hex(SHA256.hash(data: bytes)), a.always.bytesSha256)
    XCTAssertTrue(try valid(a.always.sig, bytes))
    let enrol = enrolBytes(macId: v.macId, deviceId: v.deviceId, key: a.always.key, at: a.always.at)
    XCTAssertEqual(hex(SHA256.hash(data: enrol)), a.always.enrolBytesSha256)
    XCTAssertTrue(try valid(a.always.enrolSig, enrol))
    XCTAssertFalse(try valid(a.always.sig, enrol))
    XCTAssertEqual(enrolCode(macId: v.macId, deviceId: v.deviceId, key: a.always.key), a.always.code)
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
    let c = Command.answer(need: need.id, .always(s))
    XCTAssertEqual(c.type, "answer")
    XCTAssertEqual(c.body, ["need": "3:req-1", "choice": "always", "rule": "1", "nonce": .string(s.nonce), "at": .number(Double(a.always.at)), "sig": .string(s.sig)])
    // A rule the Mac didn't offer (the phone can't write one), or a request without a nonce: no Face ID, no answer.
    var wider = rule
    wider.rules = ["Bash"]
    XCTAssertThrowsError(try link.signAlways(need, rule: wider) { _ in XCTFail("asked for Face ID"); return Data() })
    other.alwaysNonce = nil
    XCTAssertThrowsError(try link.signAlways(other, rule: rule) { _ in XCTFail("asked for Face ID"); return Data() })
    let e = try link.enrolAlways(key: a.always.key, at: a.always.at) { try soft.signature(for: $0).rawRepresentation }
    XCTAssertEqual(Command.enrolAlways(e).type, "enrol_always")
    XCTAssertEqual(Command.enrolAlways(e).body["key"], .string(a.always.key))
  }

  func testWhereAKeyStands() throws {
    let key = a.always.key, h = sha256Hex(a.always.key)
    XCTAssertEqual(AlwaysKeyState().standing(of: key), .off)
    XCTAssertEqual(AlwaysKeyState(confirmed: h).standing(of: nil), .off)
    XCTAssertEqual(AlwaysKeyState(confirmed: h).standing(of: key), .on)
    XCTAssertEqual(AlwaysKeyState(confirmed: "other", pending: h, code: "255604").standing(of: key), .waiting(code: "255604"))
    XCTAssertEqual(AlwaysKeyState(confirmed: "other").standing(of: key), .off)
    // It arrives beside the messages, so a screen that doesn't know it isn't handed an unknown one.
    let env = Envelope(t: "always_key", b: ["confirmed": .string(h), "pending": .null, "code": .null])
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
    let on = SetPush(link.mac, token: Data([0xAB, 0x01]), env: .production)
    XCTAssertEqual(on.fields, [v.macId, v.deviceId, "ab01", "production"])
    XCTAssertEqual(on.args["token"], "ab01")
    XCTAssertEqual(SetPush(link.mac, token: nil, env: .sandbox).fields[2], "")
    XCTAssertEqual(Command.presence(active: false).body, ["active": false, "minor": 3])
    XCTAssertEqual(Command.pushPrefs(needs: true, done: false).body, ["needs": true, "done": false])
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
}
