// Every screen with invented data (`--demo`, debug builds), for the screenshots in the docs and for review.
// COOOL_SHOTS (TEST_RUNNER_COOOL_SHOTS) is where the PNGs go; COOOL_APPEARANCE names them (dark / light: the
// Simulator's appearance is set from outside with `simctl ui <device> appearance`). On every screen nothing may be
// wider than the phone (Support.swift `fits`), so these run without COOOL_SHOTS too.

import XCTest

final class ScreenshotTests: XCTestCase {
  private var app: XCUIApplication!
  private var part = ""

  private func open(_ screen: String, _ more: [String] = []) {
    app = XCUIApplication()
    app.launchArguments = ["--reset", "--demo", screen] + more
    app.launch()
  }

  private func any(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }

  private func has(_ id: String, _ t: TimeInterval = 10, line: UInt = #line) { XCTAssertTrue(any(id).waitForExistence(timeout: t), id, line: line) }

  private func back() {
    app.navigationBars.buttons.element(boundBy: 0).tap()
    Thread.sleep(forTimeInterval: 0.6)
  }

  private func save(_ n: String, line: UInt = #line) {
    Thread.sleep(forTimeInterval: 0.8)
    fits(app, n, line: line)
    if let dir = env["COOOL_SHOTS"] { shot(dir, "\(env["COOOL_APPEARANCE"] ?? "any")-\(part)\(n)") }
  }

  /// Scrolls the list until the element can be tapped.
  private func reveal(_ id: String) -> XCUIElement {
    for _ in 0..<8 where !(any(id).exists && any(id).isHittable) { app.swipeUp(velocity: .slow) }
    return any(id)
  }

  func testPairing() {
    part = "a"
    open("pairing"); has("pair.scan"); save("1-pairing")
    open("revoked"); has("pair.revoked"); save("2-revoked")
    open("code"); has("pair.code"); save("3-code")
    open("locked"); has("locked.again"); XCTAssertFalse(any("pair.scan").exists); save("4-locked")
  }

  func testHome() {
    part = "b"
    open("home"); has("home.list"); save("1-home")
    app.swipeUp(); save("2-home-more")
    reveal("usage|claude").tap()
    XCTAssertTrue(app.navigationBars["Usage"].waitForExistence(timeout: 3))
    save("3-usage")
    app.buttons["Done"].tap()
    // Each account under its own name.
    app.swipeUp()
    for (k, n) in [("claude", "Claude"), ("codex", "Codex"), ("opencode", "OpenCode"), ("antigravity", "Antigravity")] {
      XCTAssertTrue(reveal("usage|\(k)").label.hasPrefix(n), k)
    }
    save("4-home-end")
    for _ in 0..<6 where !any("project|atlas-api").isHittable { app.swipeDown(velocity: .slow) }
    any("project|atlas-api").tap()
    has("project.page"); save("5-project")
    open("offline"); has("home.offline"); save("6-offline")
    open("nointernet"); has("home.offline"); save("7-no-internet")
    open("empty"); has("empty.new"); save("8-empty")
    open("connecting"); has("home.loading"); save("9-connecting")
  }

  func testNeeds() {
    part = "c"
    open("home")
    for (id, n) in [("need|1:a|chat:1|Bash", "1-command"), ("need|2:e|chat:2|Edit", "2-edit"), ("need|5:b|chat:5|Question", "3-question"), ("need|6:p|chat:6|ExitPlanMode", "4-plan")] {
      XCTAssertTrue(any(id).waitForExistence(timeout: 10))
      reveal(id).tap()
      XCTAssertTrue(app.buttons[n == "3-question" ? "need.answer" : "need.allow"].waitForExistence(timeout: 5))
      if n == "3-question" { app.buttons["need.option|CloudKit"].tap() }
      save(n)
      if n == "4-plan" {
        app.buttons["need.keep"].tap()
        XCTAssertTrue(app.textFields["need.note"].waitForExistence(timeout: 3) || app.textViews["need.note"].exists)
        save("5-plan-note")
      }
      back()
    }
  }

  func testChats() {
    part = "d"
    open("home", ["--open", "chat:4"]); has("chat.input"); save("1-idle")
    open("home", ["--open", "chat:3"]); has("chat.activity"); save("2-working")
    // The steps: one quiet line, a tap for each, a tap for the command.
    let run = elements(app, "chat.steps|").firstMatch
    run.tap()
    has("chat.item|t1", 3); save("3-steps-open")
    any("chat.item|t1").tap()
    has("step.text", 3); save("4-step")
    any("step.done").tap()
    any("chat.activity").tap()
    XCTAssertTrue(app.navigationBars["This turn"].waitForExistence(timeout: 3)); save("5-turn")
    app.buttons["Done"].firstMatch.tap()
    any("chat.device|browser").tap()
    has("device.frame", 5); save("6-device")
    open("home", ["--open", "chat:2"]); has("dock.review"); save("7-need-docked")
    open("home", ["--open", "chat:8"]); has("table"); save("8-long")
    app.swipeDown(); save("9-table")
    open("home", ["--open", "chat:7"]); has("chat.image|demo-tall2"); save("10-pictures")
    app.swipeDown(); save("11-pictures-top")
    open("home", ["--open", "codex:9"]); has("chat.outside.new"); save("12-outside")
    open("offline", ["--open", "chat:5"]); has("chat.waiting"); save("13-waiting-for-mac")
  }

  func testNewChatAndSettings() {
    part = "e"
    open("home")
    has("toolbar.new"); any("toolbar.new").tap()
    has("new.prompt", 5); save("1-new-chat")
    app.swipeDown(velocity: .slow)
    any("new.project").tap()
    has("new.project|storefront-with-a-long-project-name", 5); save("2-project")
    any("new.project|storefront-with-a-long-project-name").tap()
    XCTAssertTrue(app.buttons["new.start"].waitForExistence(timeout: 3)); save("3-new-chat-chosen")
    app.buttons["Cancel"].tap()
    app.buttons["toolbar.settings"].tap()
    has("settings.push", 5); save("4-settings")
    _ = reveal("settings.details"); has("settings.unpair", 2); save("4b-settings-end")
    any("settings.details").tap()
    XCTAssertTrue(app.navigationBars["About and privacy"].waitForExistence(timeout: 3)); save("5-details")
  }

  /// The composer's states (minor 2) at this Simulator's size and appearance.
  func testComposer() {
    part = "f"
    func chat(_ id: String, _ compose: String? = nil) { open("home", ["--open", id] + (compose.map { ["--compose", $0] } ?? [])) }
    chat("chat:4"); has("chat.input")
    app.buttons["chat.attach"].tap(); has("attach.library", 5); save("01-tray")
    any("tray.commands").tap(); XCTAssertTrue(app.searchFields.firstMatch.waitForExistence(timeout: 5)); save("02-commands")
    chat("chat:4"); has("meta.model"); app.buttons["meta.model"].firstMatch.tap(); save("03-model-menu")
    chat("chat:4"); has("meta.mode|default"); any("meta.mode|default").tap(); save("04-mode")
    chat("chat:4"); has("meta.context"); any("meta.context").tap(); has("context.summary", 5); save("05-context")
    chat("chat:3", "text"); has("chat.when|next"); XCTAssertTrue(app.buttons["chat.stop"].exists, "Stop goes away with a note half written"); save("06-note")
    chat("chat:4", "attachments"); has("attach.file|2"); save("07-attachments")
    chat("chat:4", "slash"); has("chat.input"); app.textFields["chat.input"].tap(); has("slash.list", 5); save("08-slash")
    chat("chat:4", "recording"); has("voice.recording"); save("09-recording")
    chat("chat:4", "transcribing"); has("voice.transcribing"); save("10-transcribing")
    chat("chat:4", "error"); has("error.dismiss"); save("11-error")
    any("error.dismiss").tap()
    XCTAssertTrue(wait("the error gone", timeout: 3) { !self.any("chat.error").exists })
    chat("chat:4"); has("chat.input"); app.textFields["chat.input"].tap(); save("12-keyboard")
  }

  /// The largest text most people pick, and an accessibility size: nothing cut at the edges.
  func testLargeType() {
    for (size, n) in [("UICTContentSizeCategoryXXXL", "xxxl"), ("UICTContentSizeCategoryAccessibilityL", "ax")] {
      part = "g-\(n)-"
      let a = ["-UIPreferredContentSizeCategoryName", size]
      open("home", a); has("home.list"); save("1-home")
      _ = reveal("usage|claude"); save("2-usage")
      open("home", ["--open", "chat:3"] + a); has("chat.input"); save("3-chat")
      open("home", ["--open", "chat:2"] + a); has("dock.review"); save("4-need")
      open("home", ["--open", "chat:8"] + a); has("chat.input"); save("5-table")
      open("home", a); has("toolbar.new"); any("toolbar.new").tap(); has("new.prompt", 5); save("6-new-chat")
    }
  }
}
