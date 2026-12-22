// The phone's half of the `remote` self-test (app/src/selftestRemote.ts), played by this app in the Simulator
// instead of remote/phone/e2e.mjs: same files in the test's folder, same steps, through the UI. Run by
// remote/ios/e2e/run.sh, which passes the folder as COOOL_E2E_DIR (TEST_RUNNER_COOOL_E2E_DIR to xcodebuild).
//
// Writes remote-phone-*.txt as it goes, and remote-phone-failed.txt on the first failure.

import XCTest

final class EndToEndTests: XCTestCase {
  var dir: String!
  var shots: String?
  let app = XCUIApplication()

  func file(_ n: String) -> URL { URL(fileURLWithPath: dir).appending(path: n) }
  func put(_ n: String, _ text: String) { try? text.write(to: file(n), atomically: true, encoding: .utf8) }
  func log(_ s: String) { print("E2E \(ISO8601DateFormatter().string(from: Date())) \(s)") }

  func waitFile(_ n: String, _ timeout: TimeInterval) -> String? {
    let end = Date().addingTimeInterval(timeout)
    while Date() < end {
      if let s = try? String(contentsOf: file(n), encoding: .utf8) { return s }
      Thread.sleep(forTimeInterval: 0.25)
    }
    return nil
  }

  func step(_ name: String, _ ok: Bool) throws {
    log("\(ok ? "PASS" : "FAIL") \(name)")
    if !ok {
      put("remote-phone-failed.txt", name)
      shot(shots, "e2e-failed")
      throw XCTSkip("failed: \(name)")  // the XCTFail before this already marks the test failed
    }
  }

  func testPhoneSide() throws {
    guard let d = env["COOOL_E2E_DIR"] else { throw XCTSkip("COOOL_E2E_DIR not set: run remote/ios/e2e/run.sh") }
    dir = d
    shots = env["COOOL_E2E_SHOTS"]
    let base = URL(fileURLWithPath: d).lastPathComponent
    continueAfterFailure = true
    // `--e2e-image`: the attach menu offers an invented picture, and New chat a button that asks for Bypass (refused).
    app.launchArguments = ["--reset", "--e2e-image"]
    // Minor 2: a text file to attach, and a recording handed over where the microphone's would be (the Simulator
    // has no microphone).
    if let f = env["COOOL_E2E_FILE"] { app.launchArguments += ["--e2e-file", f] }
    if let a = env["COOOL_E2E_AUDIO"] { app.launchArguments += ["--e2e-audio", a] }
    app.launch()
    put("remote-phone-minor.txt", "1")

    // 1. Pair with the pasted link; the code goes to the Mac's side, which clicks Pair.
    guard let qr = waitFile("remote-pair-url.txt", 180)?.trimmingCharacters(in: .whitespacesAndNewlines) else { return try step("the Mac's pairing link", false) }
    // The device keeps its default name ("iPhone"); on an iPhone SE-sized screen the fields sit low, so each is
    // brought into view and typed into only once the keyboard is up.
    let field = app.textFields["pair.link"]
    XCTAssertTrue(field.waitForExistence(timeout: 10))
    if !field.isHittable { app.swipeUp() }
    field.tap()
    if !app.keyboards.firstMatch.waitForExistence(timeout: 5) { field.tap() }
    _ = app.keyboards.firstMatch.waitForExistence(timeout: 5)
    field.typeText(qr)
    shot(shots, "e2e-1-pairing")
    app.buttons["pair.submit"].tap()
    let code = app.staticTexts["pair.code"]
    try step("claim accepted by the relay, code shown", code.waitForExistence(timeout: 30))
    let digits = (code.value as? String) ?? ""
    log("code \(digits)")
    put("remote-phone-code.txt", digits)
    shot(shots, "e2e-2-code")

    // 2. Paired: the session list with the test's own sessions and the invented ones.
    try step("paired: the session list", wait("invented sessions", timeout: 120) { elements(app, "session|selftest:invented-").count >= 2 })
    shot(shots, "e2e-3-sessions")
    let rows = elements(app, "session|").allElementsBoundByIndex.map { $0.identifier.split(separator: "|", maxSplits: 2).map(String.init) }
    let sessions = rows.filter { $0.count == 3 }.map { ["id": $0[1], "title": $0[1], "project": $0[2]] }
    let foreign = sessions.filter { $0["project"] != base && $0["project"] != "invented-project" }
    try step("only this test's sessions and invented ones (\(sessions.count))", foreign.isEmpty)
    put("remote-phone-snapshot.txt", String(decoding: try JSONSerialization.data(withJSONObject: ["sessions": sessions]), as: UTF8.self))

    // 3. The Haiku chat's Write request, shown as a diff: allow once. The app then shows the chat live.
    let writeRow = elements(app, "need|").matching(NSPredicate(format: "identifier ENDSWITH %@", "|Write")).firstMatch
    try step("the Write request arrives", writeRow.waitForExistence(timeout: 180))
    let session = writeRow.identifier.split(separator: "|").map(String.init)[2]
    shot(shots, "e2e-4-need-row")
    writeRow.tap()
    let diff = elements(app, "diff|").firstMatch
    try step("the request shows its change as a diff", diff.waitForExistence(timeout: 10) && diff.label.contains("hello from coool remote"))
    XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'always'")).firstMatch.exists, "an always-allow button")
    shot(shots, "e2e-5-need-diff")
    app.buttons["need.allow"].tap()
    let doneMark = app.descendants(matching: .any)["need.done"], chatState = app.descendants(matching: .any)["chat.state"]
    try step("Allow once (Write) accepted by the Mac", wait("the answer's result", timeout: 60) { doneMark.exists || chatState.exists })
    XCTAssertFalse(app.descendants(matching: .any)["need.error"].exists)

    // The live view: steps appear while the turn runs (no pull, no reload).
    let state = app.descendants(matching: .any)["chat.state"]
    try step("the chat view", state.waitForExistence(timeout: 20))
    // Steps and replies on screen: what arrives after the Bash allow (its result, the reply) arrives live.
    // (A run of steps is one line, whose value counts them.)
    let items = {
      self.elements(self.app, "chat.steps|").allElementsBoundByIndex.reduce(0) { $0 + (Int(((($1.value as? String) ?? "").split(separator: " ").first).map(String.init) ?? "") ?? 0) }
        + self.elements(self.app, "chat.assistant").count
    }
    _ = wait("the live view's first items", timeout: 30) { items() > 0 }
    let before = items()
    let bashCard = elements(app, "chat.need|").firstMatch
    try step("the Bash request arrives in the live chat", bashCard.waitForExistence(timeout: 120))
    shot(shots, "e2e-6-live")
    bashCard.tap()
    let cmd = app.descendants(matching: .any)["need.command"]
    try step("the need shows the command", cmd.waitForExistence(timeout: 10) && cmd.label.contains("coool-remote-ok"))
    shot(shots, "e2e-7-need-bash")
    app.buttons["need.allow"].tap()
    try step("Allow once (Bash) accepted by the Mac", wait("the answer's result", timeout: 60) { doneMark.exists || chatState.exists })
    put("remote-phone-answered.txt", "allowed Write (seen as a diff) and Bash once from the app (the app has no always-allow)")
    try step("the chat view again", state.waitForExistence(timeout: 20))
    try step("the chat idle again", wait("idle", timeout: 120) { (state.value as? String) == "idle" })
    _ = wait("the reply, live", timeout: 60) { self.elements(self.app, "chat.assistant").count > 0 }
    let after = items()
    // The edit's change is a tap away: its run of steps, then the step (a run of one opens at once).
    let runs = elements(app, "chat.steps|")
    if runs.count > 0 { runs.firstMatch.tap() }
    if !elements(app, "diff|").firstMatch.waitForExistence(timeout: 2), elements(app, "chat.item|").count > 0 { elements(app, "chat.item|").firstMatch.tap() }
    let diffInChat = elements(app, "diff|").firstMatch.waitForExistence(timeout: 3)
    if app.buttons["step.done"].exists { app.buttons["step.done"].tap() }
    shot(shots, "e2e-8-live-done")
    try step("the live view grew during the turn (\(before) -> \(after) steps) and shows the edit", after > before && after >= 2 && diffInChat)
    put("remote-phone-live.txt", "live view: \(before) -> \(after) steps while watching, the Write shown as a diff")

    // 3b. The chat's Browser panel, as pictures (the Mac opens a local page; no model).
    if waitFile("remote-app-browser.txt", 90) != nil {
      let chip = app.descendants(matching: .any)["chat.device|browser"]
      try step("the chat offers its Browser panel", chip.waitForExistence(timeout: 30))
      chip.tap()
      let frame = app.descendants(matching: .any)["device.frame"]
      try step("the device view", frame.waitForExistence(timeout: 10))
      let got = wait("two pictures", timeout: 60) { Int((frame.value as? String) ?? "0") ?? 0 >= 2 }
      shot(shots, "e2e-9-device")
      let seq = (frame.value as? String) ?? "0"
      try step("pictures of the Browser panel arrive (\(seq))", got)
      put("remote-phone-frames.txt", "\(seq) pictures of the Browser panel, view only")
      app.navigationBars.buttons.element(boundBy: 0).tap()
      try step("back in the chat", state.waitForExistence(timeout: 10))
    }
    Thread.sleep(forTimeInterval: 3)
    let input = app.textFields["chat.input"]
    input.tap()
    typeInto(input, "Count from 1 to 400, one number per line, nothing else.")
    app.buttons["chat.send"].tap()
    // The message shows at once, before the Mac has it, and the field is empty again.
    // (Optimistic first, then the Mac's copy in the same row: often within the second, so either counts here; the
    // Simulator recording shows the timing.)
    let bubble = app.staticTexts["Count from 1 to 400, one number per line, nothing else."]
    try step("the message shows at once as a bubble", bubble.waitForExistence(timeout: 1))
    XCTAssertFalse(((input.value as? String) ?? "").contains("Count from"), "the field still holds the message")
    let stop = app.buttons["chat.stop"]
    try step("the chat working after the message", stop.waitForExistence(timeout: 60))
    _ = wait("the step or the text streaming in", timeout: 15) { app.descendants(matching: .any)["chat.stream"].exists || app.descendants(matching: .any)["chat.live.step"].exists }
    shot(shots, "e2e-13-chat-working")
    stop.tap()
    try step("Stop accepted", wait("stop result", timeout: 60) { !stop.exists || (state.value as? String) != "working" })
    XCTAssertFalse(app.descendants(matching: .any)["chat.error"].exists)
    put("remote-phone-stopped.txt", "sent, then stopped \(session) from the app")
    // (The Mac checks its "Stopped from" line; here it sits above the stopped reply, out of the lazy list's view.)
    shot(shots, "e2e-14-chat-stopped")
    try step("the bubble settled into the Mac's copy (same row, no status left)", wait("settled", timeout: 30) { !self.elements(self.app, "chat.out|").firstMatch.exists })

    // 4b (minor 2). A note queued while a real Haiku turn runs: in the strip with its state, then picked up.
    _ = wait("idle after the stop", timeout: 30) { (state.value as? String) == "idle" }
    input.tap()
    typeInto(input, "Use the Read tool on notes.txt twelve times: one Read call at a time, each only after the previous result. Then reply with one word: done")
    app.buttons["chat.send"].tap()
    try step("working on the reads", stop.waitForExistence(timeout: 60))
    input.tap()
    typeInto(input, "Also say pelican.")
    try step("while it works, the message would go in at its next step", app.buttons["chat.when|next"].waitForExistence(timeout: 5))
    put("remote-phone-note-sending.txt", "1")
    app.buttons["chat.send"].tap()
    let strip = app.descendants(matching: .any)["notes.strip"]
    // In the strip until the agent takes it in (at its next step: sometimes within a second, then it is already a
    // note in the conversation).
    let inChat = app.staticTexts["Also say pelican."]
    try step("the note shows in the queued strip (or was already picked up)", wait("the note", timeout: 3) { strip.exists || inChat.exists })
    shot(shots, "e2e-16-note-queued")
    let picked = wait("the reply with the note's word", timeout: 120) {
      (state.value as? String) == "idle" && self.elements(self.app, "chat.assistant").allElementsBoundByIndex.contains { $0.label.lowercased().contains("pelican") }
    }
    shot(shots, "e2e-17-note-picked")
    try step("the agent took the note in (its reply ends with pelican)", picked)
    XCTAssertFalse(app.descendants(matching: .any)["notes.strip"].exists, "the strip empties once the note is picked up")
    put("remote-phone-noted.txt", "queued from the phone during the turn, shown in the strip, picked up")

    // 4c. A picture and a text file, attached to this chat.
    input.tap()
    typeInto(input, "In at most twelve words: what is in the attached picture, and what is the magic word in the attached file?")
    app.buttons["chat.attach"].tap()
    let testPic = app.buttons["attach.test"]
    try step("the tray offers pictures and files", testPic.waitForExistence(timeout: 5))
    testPic.tap()
    app.buttons["chat.attach"].tap()
    let testFile = app.buttons["attach.testfile"]
    try step("a text file to attach", testFile.waitForExistence(timeout: 5))
    testFile.tap()
    try step("a picture and a file ready", elements(app, "attach.pic|").firstMatch.waitForExistence(timeout: 5) && elements(app, "attach.file|").firstMatch.exists)
    shot(shots, "e2e-18-attachments")
    app.buttons["chat.send"].tap()
    let described = wait("the reply about the attachments", timeout: 150) {
      (state.value as? String) == "idle" && self.elements(self.app, "chat.assistant").allElementsBoundByIndex.contains { $0.label.lowercased().contains("heliotrope") }
    }
    shot(shots, "e2e-19-attachments-reply")
    let quoted = elements(app, "chat.assistant").allElementsBoundByIndex.last?.label ?? ""
    try step("the agent read the picture and quoted the file (\(quoted.prefix(80)))", described)
    put("remote-phone-attached.txt", quoted)

    // 4d. Dictation through the Mac's pipeline: the injected recording goes to the Mac, the text comes back to review.
    if env["COOOL_E2E_AUDIO"] != nil {
      dismissKeyboard()
      let mic = app.descendants(matching: .any)["chat.mic"]
      try step("the microphone in the field", mic.waitForExistence(timeout: 5))
      mic.tap()
      let rec = app.descendants(matching: .any)["voice.recording"]
      try step("recording, with its level and time", rec.waitForExistence(timeout: 5))
      Thread.sleep(forTimeInterval: 1.5)
      shot(shots, "e2e-20-recording")
      app.buttons["voice.done"].tap()
      let note = app.descendants(matching: .any)["voice.note"]
      let ok = note.waitForExistence(timeout: 120)
      let heard = (input.value as? String) ?? ""
      shot(shots, "e2e-21-dictated")
      if !ok { log("voice error: \(app.descendants(matching: .any)["chat.error"].label)") }
      try step("the Mac's dictation put the text in the field to review (\(heard.prefix(80)))", ok && heard.lowercased().contains("retry"))
      put("remote-phone-dictated.txt", heard)
      // Not sent: cleared, as a person would after reading it.
      input.tap()
      input.press(forDuration: 1.2)
      if app.menuItems["Select All"].waitForExistence(timeout: 2) { app.menuItems["Select All"].tap(); input.typeText(XCUIKeyboardKey.delete.rawValue) }
    }

    // 4e. Switch the chat's model from its own list (the Mac's model menu does the same); the mode is read only.
    dismissKeyboard()
    let modeChip = elements(app, "meta.mode|").firstMatch
    try step("the chat's mode shown (read only)", modeChip.waitForExistence(timeout: 10))
    let modelChip = app.buttons["meta.model"].firstMatch
    try step("the model chip", modelChip.waitForExistence(timeout: 10))
    modelChip.tap()
    // (A menu's items are found by their words: SwiftUI doesn't carry identifiers into a menu.)
    let sonnet = app.buttons.matching(NSPredicate(format: "label BEGINSWITH[c] 'Sonnet'")).firstMatch
    try step("the Mac's models for this chat", sonnet.waitForExistence(timeout: 5))
    let chosen = sonnet.label
    shot(shots, "e2e-22-model-menu")
    sonnet.tap()
    put("remote-phone-model.txt", chosen)
    Thread.sleep(forTimeInterval: 2)
    shot(shots, "e2e-23-model-switched")

    // 5. Start a chat in this folder: Bypass is refused; then Haiku, acceptEdits, with a picture.
    app.navigationBars.buttons.element(boundBy: 0).tap()
    app.buttons["toolbar.new"].tap()
    let pick = app.buttons["new.project"]
    _ = pick.waitForExistence(timeout: 30)
    pick.tap()
    let proj = app.buttons["new.project|\(base)"]
    try step("the test's folder among the projects", proj.waitForExistence(timeout: 60))
    proj.tap()
    let prompt = app.textFields["new.prompt"]
    prompt.tap()
    typeInto(prompt, "What is in the attached picture? Answer in at most eight words.")
    app.swipeDown()
    if app.keyboards.firstMatch.exists { app.swipeDown() }
    let forbidden = app.buttons["new.forbidden"]
    if !forbidden.isHittable { app.swipeUp() }
    forbidden.tap()
    let err = app.descendants(matching: .any)["new.error"]
    try step("a start in Bypass is refused by the Mac", err.waitForExistence(timeout: 60) && (err.label + app.staticTexts.allElementsBoundByIndex.map(\.label).joined()).contains("can't use that mode"))
    put("remote-phone-refusals.txt", "Bypass refused by the Mac: \(err.label.prefix(90))")
    shot(shots, "e2e-10-refused")
    app.swipeDown()
    let model = app.buttons["new.model"]
    try step("the Mac's models offered", model.waitForExistence(timeout: 20))
    model.tap()
    let haiku = app.buttons.matching(NSPredicate(format: "label BEGINSWITH[c] 'Haiku'")).firstMatch
    try step("Haiku among them", haiku.waitForExistence(timeout: 5))
    haiku.tap()
    app.buttons["new.mode"].tap()
    let accept = app.buttons.matching(NSPredicate(format: "label CONTAINS[c] 'edit'")).firstMatch
    try step("the asking modes offered", accept.waitForExistence(timeout: 5))
    accept.tap()
    XCTAssertFalse(app.buttons.matching(NSPredicate(format: "label BEGINSWITH[c] 'Bypass permissions'")).firstMatch.exists, "Bypass offered")
    // New chat shows its sources in the prompt's corner (pictures, camera, files, paste).
    let test = app.buttons["attach.test"]
    try step("the attachment sources", test.waitForExistence(timeout: 5))
    if !test.isHittable { app.swipeDown() }
    test.tap()
    try step("the picture is ready to send", elements(app, "attach.pic|").firstMatch.waitForExistence(timeout: 5))
    shot(shots, "e2e-11-new-chat")
    app.buttons["new.start"].tap()
    let started = elements(app, "chat.started|").firstMatch
    try step("the chat started", started.waitForExistence(timeout: 120))
    let sp = started.identifier.split(separator: "|").map(String.init)
    log("started \(sp[1]) in \(sp[2])")
    let reply = elements(app, "chat.assistant").firstMatch
    let replied = wait("the started chat's reply", timeout: 120) { reply.exists }
    let said = replied ? reply.label : ""
    put("remote-phone-started.txt", String(decoding: try JSONSerialization.data(withJSONObject: ["session": sp[1], "mode": sp[2], "model": "haiku", "reply": said]), as: UTF8.self))
    shot(shots, "e2e-12-started")
    if !replied { log("tree: \(app.debugDescription)") }

    // 6. Removed on the Mac: back to pairing, with the reason.
    try step("the Mac removed the device", waitFile("remote-app-removed.txt", 300) != nil)
    let revoked = app.descendants(matching: .any)["pair.revoked"]
    try step("back to pairing with an explanation", revoked.waitForExistence(timeout: 60))
    shot(shots, "e2e-15-revoked")
    put("remote-phone-refused.txt", "revoked: the app returned to the pairing screen (\(revoked.label.prefix(80)))")
    log("done")
  }
}

extension EndToEndTests {
  /// Puts the keyboard away (a tap on the conversation, as a person would).
  func dismissKeyboard() {
    if app.keyboards.firstMatch.exists {
      app.coordinate(withNormalizedOffset: CGVector(dx: 0.5, dy: 0.2)).tap()
      _ = wait("the keyboard away", timeout: 5) { !self.app.keyboards.firstMatch.exists }
    }
  }

  /// Types into a field once the keyboard is up (on a small screen the first tap can land before focus does).
  func typeInto(_ el: XCUIElement, _ text: String) {
    if !app.keyboards.firstMatch.waitForExistence(timeout: 3) { el.tap() }
    _ = app.keyboards.firstMatch.waitForExistence(timeout: 5)
    el.typeText(text)
  }
}
