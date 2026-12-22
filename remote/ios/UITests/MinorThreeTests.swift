// Protocol minor 3 in the app, with invented data: a request the phone can't show whole, always allow (turning it on,
// using it, and everything that can go wrong), notifications, a tapped one, and all of it with a Mac from before it.
// The Secure Enclave, Face ID's own prompt and Apple's service need a real iPhone; a software key and Demo stand in.

import XCTest

final class MinorThreeTests: XCTestCase {
  private let app = XCUIApplication()

  private func launch(_ more: [String] = []) {
    app.launchArguments = ["--reset", "--demo", "home"] + more
    app.launch()
  }

  private func any(_ id: String) -> XCUIElement { app.descendants(matching: .any).matching(identifier: id).firstMatch }
  private func has(_ id: String, _ t: TimeInterval = 10, line: UInt = #line) { XCTAssertTrue(any(id).waitForExistence(timeout: t), id, line: line) }
  private func save(_ n: String, line: UInt = #line) {
    Thread.sleep(forTimeInterval: 0.8)
    fits(app, n, line: line)
    if let dir = env["COOOL_SHOTS"] { shot(dir, "\(env["COOOL_APPEARANCE"] ?? "any")-h\(n)") }
  }

  /// The first request, opened from the home screen.
  private func request(_ more: [String], line: UInt = #line) {
    launch(more)
    has("need|1:a|chat:1|Bash", line: line)
    any("need|1:a|chat:1|Bash").tap()
    has("need.allow", 5, line: line)
  }

  private func settings(_ more: [String] = []) {
    launch(more)
    has("toolbar.settings")
    any("toolbar.settings").tap()
    has("settings.always", 5)
  }

  /// The always-allow page, from Settings.
  private func page(_ more: [String]) {
    settings(more)
    any("settings.always").tap()
  }

  private func says(_ id: String, _ words: String, _ t: TimeInterval = 6, line: UInt = #line) {
    let e = app.descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS[c] %@", words)).firstMatch
    XCTAssertTrue(e.waitForExistence(timeout: t), "\(id) doesn't say “\(words)”", line: line)
  }

  // ---------------------------------------------------------------- what a request shows

  func testACutRequestIsOpenedFirst() {
    launch(["--cut", "--open", "chat:1", "--always", "on"])
    // Its command is short and whole to look at; the Mac says there is more.
    has("dock.review")
    XCTAssertFalse(app.buttons["dock.allow"].exists)
    save("01-cut-card")
    any("dock.review").tap()
    has("need.cut", 5)
    XCTAssertTrue(any("need.cut").isHittable)
    XCTAssertTrue(app.buttons["need.allow"].isHittable && app.buttons["need.deny"].isHittable)
    XCTAssertFalse(any("need.always").exists, "a cut request offers a lasting permission")
    save("02-cut")
  }

  /// The same id and the same words, another whole request: neither answered nor signed unread.
  func testARequestThatChangesWhileItIsRead() {
    request(["--always", "on", "--swap"])
    any("need.always").tap()
    has("always.rule|0", 5)
    any("always.rule|0").tap()
    XCTAssertTrue(app.buttons["always.sign"].isEnabled)
    // The options go away by themselves, and the request says why.
    has("need.changed", 12)
    XCTAssertTrue(wait("the options gone", timeout: 4) { !self.app.buttons["always.sign"].exists })
    XCTAssertFalse(app.buttons["need.allow"].exists)
    save("28-changed-request")
    any("need.read.again").tap()
    has("need.allow", 3)
  }

  /// The Mac's reading of a request, or its risk, a moment after the request: still the one being read.
  func testWordsThatComeLate() {
    request(["--words"])
    XCTAssertFalse(any("need.risk").exists)
    has("need.risk", 10)
    XCTAssertFalse(any("need.changed").exists, "said to have changed")
    app.buttons["need.allow"].tap()
    has("chat.state", 6)
  }

  /// However long a change is, all of it can be read, and the file is named from the root.
  func testALongEditIsShownWhole() {
    launch(["--long", "--open", "chat:2"])
    has("dock.review")
    any("dock.review").tap()
    has("diff.path", 5)
    XCTAssertEqual(any("diff.path").label, "/Users/ada/code/atlas-api/services/search/src/middleware/rate_limit.rs")
    save("29-long-edit")
    var pages = 0
    while any("diff.more").exists, pages < 8 {
      for _ in 0..<40 where !any("diff.more").isHittable { app.swipeUp(velocity: 6000) }
      any("diff.more").tap()
      Thread.sleep(forTimeInterval: 1)
      pages += 1
    }
    XCTAssertEqual(pages, 5, "1,900 lines, 40 and then 400 at a time")
    says("the change", "the last thing changed", 4)
  }

  func testDetailsAreShown() {
    request([])
    for _ in 0..<4 where !(any("need.details").exists && any("need.details").isHittable) { app.swipeUp(velocity: .slow) }
    says("the request", "run_in_background", 2)
    says("the request", "120000", 2)
    save("03-details")
  }

  // ---------------------------------------------------------------- always allow

  func testAlwaysAllow() {
    request(["--always", "on"])
    save("04-need-always")
    any("need.always").tap()
    let sign = app.buttons["always.sign"]
    XCTAssertTrue(sign.waitForExistence(timeout: 5))
    XCTAssertFalse(sign.isEnabled, "something is chosen for the person")
    save("05-always-choose")
    any("always.rule|1").tap()
    XCTAssertTrue(wait("can be signed", timeout: 2) { sign.isEnabled })
    says("the rule", "This project", 2)
    says("the rule", "Bash(npm test *)", 2)
    save("06-always-chosen")
    sign.tap()
    XCTAssertTrue(wait("back in its chat, the request gone", timeout: 8) { self.any("chat.state").exists && !self.any("dock.review").exists })
  }

  func testAlwaysAllowRefusedThenCancelled() {
    // The Mac refuses, sends the request again with a new nonce, and the second try works.
    request(["--always", "on", "--sign", "changed"])
    any("need.always").tap()
    has("always.rule|0", 5)
    any("always.rule|0").tap()
    app.buttons["always.sign"].tap()
    has("always.error", 5)
    XCTAssertTrue(app.buttons["always.sign"].isEnabled, "the choice is lost")
    save("07-always-refused")
    app.buttons["always.sign"].tap()
    has("chat.state", 8)
    // Face ID put away: nothing happened, nothing is said.
    request(["--always", "on", "--sign", "cancel"])
    any("need.always").tap()
    has("always.rule|0", 5)
    any("always.rule|0").tap()
    app.buttons["always.sign"].tap()
    XCTAssertTrue(wait("ready again", timeout: 5) { self.app.buttons["always.sign"].isEnabled })
    XCTAssertFalse(any("always.error").exists)
    any("always.close").tap()
    XCTAssertTrue(wait("the request, unanswered", timeout: 4) { self.app.buttons["need.allow"].isHittable })
  }

  func testTurningItOnFromARequest() {
    request([])
    any("need.always.setup").tap()
    has("always.on", 5)
    save("08-turn-on")
    any("always.on").tap()
    has("always.code", 6)
    XCTAssertTrue(any("always.code").label.hasPrefix("Code "))
    save("09-code")
    has("always.off", 8)
    save("10-on")
    any("always.done").tap()
    has("need.always", 5)
  }

  func testTurningItOnGoesWrong() {
    page(["--enrol", "silent"])
    has("always.on", 5); any("always.on").tap()
    says("the page", "newer coool")
    save("11-no-answer")
    page(["--enrol", "refused"])
    has("always.on", 5); any("always.on").tap()
    says("the page", "can't be used")
    page(["--enrol", "locked"])
    has("always.on", 5); any("always.on").tap()
    says("the page", "locked after too many tries")
    page(["--enrol", "expired"])
    has("always.on", 5); any("always.on").tap()
    has("always.code", 6)
    says("the page", "wasn't allowed on the Mac", 8)
    // Put away: back to where it was, without a word.
    page(["--enrol", "cancel"])
    has("always.on", 5); any("always.on").tap()
    has("always.busy", 3)
    has("always.on", 6)
    XCTAssertFalse(any("always.trouble").exists)
  }

  func testWhereItStands() {
    page(["--always", "none"])
    has("always.settings", 5); save("12-no-biometrics")
    page(["--always", "changed"])
    has("always.on", 5); says("the page", "changed, so its key"); save("13-changed")
    // Restarted while the Mac was asked: the code is gone, so it starts again. (The Mac takes no second request while
    // one waits: the first is withdrawn.)
    page(["--always", "waiting"])
    has("always.on", 5); XCTAssertEqual(app.buttons["always.on"].label, "Start again"); save("14-restarted")
    any("always.on").tap()
    has("always.code", 6)
    any("always.cancel").tap()
    has("always.on", 5)
    page(["--always", "on"])
    has("always.off", 5); any("always.off").tap()
    has("always.on", 5)
  }

  // ---------------------------------------------------------------- notifications

  /// iOS's own question, if this simulator hasn't been asked before.
  private func allow() {
    let board = XCUIApplication(bundleIdentifier: "com.apple.springboard")
    let b = board.buttons["Allow"]
    if b.waitForExistence(timeout: 4) {
      if let dir = env["COOOL_SHOTS"] { shot(dir, "\(env["COOOL_APPEARANCE"] ?? "any")-h15-ios-asks") }
      b.tap()
    }
  }

  func testNotifications() {
    settings()
    XCTAssertFalse(XCUIApplication(bundleIdentifier: "com.apple.springboard").alerts.firstMatch.exists, "asked at launch")
    let on = app.switches["settings.push"]
    XCTAssertEqual(on.value as? String, "0")
    save("16-push-off")
    on.switches.firstMatch.tap()
    allow()
    has("settings.push.needs", 8)
    XCTAssertTrue(wait("on", timeout: 5) { on.value as? String == "1" })
    app.switches["settings.push.done"].switches.firstMatch.tap()
    XCTAssertTrue(wait("one of the two off", timeout: 3) { self.app.switches["settings.push.done"].value as? String == "0" })
    save("17-push-on")
    on.switches.firstMatch.tap()
    XCTAssertTrue(wait("off", timeout: 4) { on.value as? String == "0" && !self.any("settings.push.needs").exists })
  }

  func testNotificationsThatCantCome() {
    settings(["--push", "denied"])
    app.switches["settings.push"].switches.firstMatch.tap()
    has("settings.push.ios", 5)
    XCTAssertEqual(app.switches["settings.push"].value as? String, "0")
    save("18-push-denied")
    for (how, words, n) in [("unavailable", "aren't available yet", "19-push-unavailable"), ("unsigned", "This build", "20-push-unsigned"), ("offline", "no connection", "21-push-offline")] {
      settings(["--push", how])
      app.switches["settings.push"].switches.firstMatch.tap()
      allow()
      says(how, words, 8)
      save(n)
    }
  }

  func testATappedNotification() {
    launch(["--tap", "chat:4"])
    has("home.list")
    // Settings open over it: they make way.
    any("toolbar.settings").tap()
    XCTAssertTrue(wait("its chat", timeout: 8) { self.any("chat.state").exists && !self.any("settings.always").exists })
    XCTAssertTrue(app.staticTexts["Return 429 with a Retry-After header"].exists)
    // One for a chat the Mac doesn't list any more: the list.
    launch(["--open", "chat:3", "--tap", "gone"])
    XCTAssertTrue(any("chat.state").waitForExistence(timeout: 4))
    has("home.list", 8)
  }

  /// The way from iOS's banner to the app. Needs a push from outside while it waits (docs/REMOTE.md): TEST_RUNNER_COOOL_PUSH=1,
  /// then `xcrun simctl push <device> sh.coool.remote <file>` with `{"aps":{"alert":{"body":"A chat needs you"}}}`.
  func testARealBannerIsTapped() throws {
    try XCTSkipIf(env["COOOL_PUSH"] == nil, "needs a push from outside")
    settings()
    let on = app.switches["settings.push"]
    on.switches.firstMatch.tap()
    allow()
    has("settings.push.needs", 8)
    any("settings.done").tap()
    any("need|1:a|chat:1|Bash").tap()
    has("need.allow", 5)
    XCUIDevice.shared.press(.home)
    let banner = XCUIApplication(bundleIdentifier: "com.apple.springboard").descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS 'A chat needs you'")).firstMatch
    XCTAssertTrue(banner.waitForExistence(timeout: 60), "no banner")
    banner.tap()
    // It names no chat, so it leads to the list.
    has("home.list", 8)
    XCTAssertFalse(any("need.allow").exists)
  }

  // ---------------------------------------------------------------- a Mac from before (0.12.6)

  func testAnOlderMac() {
    request(["--mac", "old"])
    XCTAssertFalse(any("need.always").exists || any("need.always.setup").exists || any("need.details").exists)
    says("the request", "use coool on your Mac", 2)
    save("22-old-need")
    app.buttons["need.allow"].tap()
    has("chat.state", 6)
    settings(["--mac", "old"])
    XCTAssertFalse(app.switches["settings.push"].exists)
    says("settings", "newer coool to send notifications", 2)
    save("23-old-settings")
    any("settings.always").tap()
    says("the page", "Your Mac needs a newer coool", 4)
    XCTAssertFalse(any("always.on").exists)
    save("24-old-always")
  }

  // ---------------------------------------------------------------- pictures

  func testWhatTheAgentShowed() {
    launch(["--open", "chat:7"])
    has("chat.image|demo-shot")
    says("the last one", "agent's own screenshot", 3)
    save("25-shown-end")
    for _ in 0..<6 where !(any("chat.image|demo-movie").exists && any("chat.image|demo-movie").isHittable) { app.swipeDown(velocity: .slow) }
    XCTAssertTrue(any("chat.image|demo-movie").label.hasPrefix("Movie still"))
    XCTAssertTrue(any("chat.image|demo-changed").label.contains("changed since"))
    says("the document", "receipt.pdf", 2)
    save("26-shown")
    any("chat.image|demo-movie").tap()
    has("lightbox.caption", 4)
    save("27-movie-still")
    any("lightbox.close").tap()
  }
}
