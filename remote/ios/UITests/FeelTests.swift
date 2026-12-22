// The feel of sending and the controls of the core loop, with invented data (`--demo`): what a message says about
// itself from tap to reply (also on a slow, dead or refusing connection, `--net`), answering a request, stopping,
// queued notes, starting a chat, pictures. testSendAndStream can run under a Simulator video recording to look at it
// frame by frame.

import XCTest

final class FeelTests: XCTestCase {
  private let app = XCUIApplication()

  private func launch(_ more: [String] = []) {
    app.launchArguments = ["--reset", "--demo", "home"] + more
    app.launch()
  }

  private func any(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

  private func type(_ text: String) {
    let input = app.textFields["chat.input"]
    XCTAssertTrue(input.waitForExistence(timeout: 10))
    Thread.sleep(forTimeInterval: 1)
    input.tap()
    _ = app.keyboards.firstMatch.waitForExistence(timeout: 5)
    input.typeText(text)
    // The composer rides the keyboard: wait until Send has stayed put for a moment.
    let send = app.buttons["chat.send"]
    var last = CGRect.null
    XCTAssertTrue(wait("Send settles", timeout: 5) {
      let f = send.frame
      defer { last = f }
      return send.isHittable && f == last
    })
    Thread.sleep(forTimeInterval: 0.5)
  }

  func testSendAndStream() throws {
    launch(["--net", "paced"])
    let row = any("session|chat:4|atlas-api")
    XCTAssertTrue(any("home.list").waitForExistence(timeout: 10))
    for _ in 0..<6 where !(row.exists && row.isHittable) { app.swipeUp(velocity: .slow) }
    row.tap()
    type("Add a retry with backoff to the upload client")
    app.buttons["chat.send"].tap()
    // The bubble is there at once (sending or sent), before the Mac's copy.
    let out = elements(app, "chat.out|").firstMatch
    XCTAssertTrue(out.waitForExistence(timeout: 0.7), "no optimistic bubble")
    XCTAssertEqual((app.textFields["chat.input"].value as? String)?.contains("retry") ?? false, false, "the field still holds the text")
    XCTAssertTrue(any("chat.out.sent").waitForExistence(timeout: 3), "no Sent")
    // It settles (the Mac's copy, same row) and says the agent is on it, until the reply starts.
    XCTAssertTrue(any("chat.out.working").waitForExistence(timeout: 8), "not said to be worked on")
    let stream = any("chat.stream")
    XCTAssertTrue(stream.waitForExistence(timeout: 12))
    XCTAssertTrue(wait("the line under the message gone", timeout: 2) { !self.any("chat.out.working").exists })
    XCTAssertTrue(wait("the reply", timeout: 20) { self.app.descendants(matching: .any).matching(identifier: "chat.assistant").count >= 2 || (self.any("chat.assistant").exists && !stream.exists) })
    XCTAssertTrue(any("copy").waitForExistence(timeout: 5), "no Copy under the reply")
  }

  func testASlowSendSaysSo() {
    launch(["--open", "chat:4", "--net", "slow"])
    type("Slow one")
    app.buttons["chat.send"].tap()
    XCTAssertTrue(any("chat.out.sending").waitForExistence(timeout: 2))
    XCTAssertFalse(any("chat.out.sent").exists, "said Sent before the Mac answered")
    XCTAssertTrue(any("chat.out.slow").waitForExistence(timeout: 12))
    shot(env["COOOL_SHOTS"], "send-slow")
    XCTAssertTrue(any("chat.out.sent").waitForExistence(timeout: 10))
  }

  func testNoAnswerThenRefusedThenSent() {
    launch(["--open", "chat:4", "--net", "offline"])
    type("Lost one")
    app.buttons["chat.send"].tap()
    XCTAssertTrue(any("chat.out.failed").waitForExistence(timeout: 6))
    XCTAssertTrue(any("chat.out.failed").label.contains("didn't answer"))
    shot(env["COOOL_SHOTS"], "send-failed")
    launch(["--open", "chat:4", "--net", "fail"])
    type("Refused once")
    app.buttons["chat.send"].tap()
    XCTAssertTrue(any("chat.out.failed").waitForExistence(timeout: 6))
    any("chat.out.failed").tap()
    XCTAssertTrue(wait("sent on the second try", timeout: 8) { !self.any("chat.out.failed").exists && (self.any("chat.out.sent").exists || self.any("chat.out.working").exists) })
  }

  func testAnswerInTheChat() {
    launch(["--open", "chat:2"])
    // An edit is looked at before it is allowed.
    let review = app.buttons["dock.review"]
    XCTAssertTrue(review.waitForExistence(timeout: 10))
    XCTAssertTrue(app.buttons["dock.deny"].isHittable)
    XCTAssertTrue(app.buttons["chat.stop"].exists, "a chat that waits can't be stopped")
    review.tap()
    XCTAssertTrue(elements(app, "diff|").firstMatch.waitForExistence(timeout: 5))
    app.buttons["need.allow"].tap()
    XCTAssertTrue(wait("back in the chat, the request gone", timeout: 6) { self.any("chat.state").exists && !review.exists })
  }

  func testAnswerFromHome() {
    launch()
    XCTAssertTrue(any("need|1:a|chat:1|Bash").waitForExistence(timeout: 10))
    any("need|1:a|chat:1|Bash").tap()
    XCTAssertTrue(app.buttons["need.deny"].waitForExistence(timeout: 5))
    app.buttons["need.deny"].tap()
    XCTAssertTrue(any("chat.state").waitForExistence(timeout: 6), "not taken to its chat")
    app.navigationBars.buttons.element(boundBy: 0).tap()
    XCTAssertTrue(any("home.list").waitForExistence(timeout: 5))
    XCTAssertFalse(any("need|1:a|chat:1|Bash").exists)
  }

  func testNotesAndStop() {
    launch(["--open", "chat:3"])
    XCTAssertTrue(any("notes.strip").waitForExistence(timeout: 10))
    any("note.edit|n-demo").tap()
    XCTAssertTrue(wait("the note back in the field", timeout: 5) { ((self.app.textFields["chat.input"].value as? String) ?? "").contains("/health") })
    XCTAssertTrue(app.buttons["chat.stop"].isHittable, "no Stop while a note is written")
    app.buttons["chat.send"].tap()
    XCTAssertTrue(any("notes.strip").waitForExistence(timeout: 5))
    app.buttons["chat.stop"].tap()
    XCTAssertFalse(any("chat.error").waitForExistence(timeout: 1.5))
  }

  func testStartAChat() {
    launch()
    XCTAssertTrue(app.buttons["toolbar.new"].waitForExistence(timeout: 10))
    app.buttons["toolbar.new"].tap()
    let prompt = app.textFields["new.prompt"]
    XCTAssertTrue(prompt.waitForExistence(timeout: 5))
    let start = app.buttons["new.start"]
    XCTAssertFalse(start.isEnabled)
    XCTAssertTrue(start.label.contains("atlas-api"), "the last project isn't chosen: \(start.label)")
    prompt.tap()
    prompt.typeText("Write the changelog")
    XCTAssertTrue(start.isEnabled && start.isHittable, "Start isn't in reach over the keyboard")
    start.tap()
    XCTAssertTrue(elements(app, "chat.started|").firstMatch.waitForExistence(timeout: 6))
    XCTAssertTrue(app.staticTexts["Write the changelog"].exists, "the first message isn't shown")
  }

  func testPictures() {
    launch(["--open", "chat:7"])
    XCTAssertTrue(any("chat.image|demo-shot").waitForExistence(timeout: 10))
    for _ in 0..<6 where !(any("chat.image|demo-missing").exists && any("chat.image|demo-missing").isHittable) { app.swipeDown(velocity: .slow) }
    XCTAssertTrue(any("chat.image|demo-missing").label.contains("didn't load"))
    any("chat.image|demo-missing").tap()
    XCTAssertTrue(wait("asked again", timeout: 3) { self.any("chat.image|demo-missing").label.contains("loading") })
    for _ in 0..<5 where !(any("chat.image|demo-tall").exists && any("chat.image|demo-tall").isHittable) { app.swipeDown(velocity: .slow) }
    any("chat.image|demo-tall").tap()
    let count = any("lightbox.count")
    XCTAssertTrue(count.waitForExistence(timeout: 4))
    XCTAssertEqual(count.label, "1 of 2")
    Thread.sleep(forTimeInterval: 0.6)
    shot(env["COOOL_SHOTS"], "lightbox")
    app.swipeLeft()
    XCTAssertTrue(wait("the next picture", timeout: 4) { count.label == "2 of 2" })
    app.pinch(withScale: 2.5, velocity: 2)
    XCTAssertTrue(app.buttons["lightbox.share"].exists && app.buttons["lightbox.save"].exists)
    app.buttons["lightbox.close"].tap()
    XCTAssertTrue(app.textFields["chat.input"].waitForExistence(timeout: 4))
  }

  /// Scrolled up in a long chat there is always a way back down, and coming back to a chat keeps the place.
  func testLongChat() {
    launch(["--open", "chat:8"])
    XCTAssertTrue(any("copy").waitForExistence(timeout: 10))
    XCTAssertTrue(wait("opened at its very end", timeout: 3) { self.any("copy").frame.maxY <= self.any("chat.attach").frame.minY })
    XCTAssertFalse(any("chat.jump").exists)
    for _ in 0..<4 { app.swipeDown(velocity: .fast) }
    XCTAssertTrue(any("chat.jump").waitForExistence(timeout: 3))
    any("chat.jump").tap()
    XCTAssertTrue(wait("the end", timeout: 5) { self.any("copy").exists && !self.any("chat.jump").exists })
  }
}
