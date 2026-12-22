import XCTest

extension XCTestCase {
  var env: [String: String] { ProcessInfo.processInfo.environment }

  /// Elements whose accessibility identifier starts with `prefix`.
  func elements(_ app: XCUIApplication, _ prefix: String) -> XCUIElementQuery {
    app.descendants(matching: .any).matching(NSPredicate(format: "identifier BEGINSWITH %@", prefix))
  }

  @discardableResult
  func wait(_ what: String, timeout: TimeInterval, _ f: () -> Bool) -> Bool {
    let end = Date().addingTimeInterval(timeout)
    while Date() < end {
      if f() { return true }
      RunLoop.current.run(until: Date().addingTimeInterval(0.25))
    }
    XCTFail("timed out waiting for \(what)")
    return false
  }

  /// Nothing readable or tappable may reach past the screen's sides (sideways scrolling code and tables aside, whose
  /// contents are inside a scroll view and named so).
  func fits(_ app: XCUIApplication, _ what: String, line: UInt = #line) {
    let w = app.windows.firstMatch.frame.width
    guard let tree = try? app.snapshot() else { return XCTFail("no snapshot of \(what)", line: line) }
    var wide: [String] = []
    func walk(_ e: XCUIElementSnapshot) {
      if [.keyboard, .menu, .statusBar].contains(e.elementType) { return }
      if e.identifier == "table" || e.identifier.hasPrefix("diff|") || e.identifier == "chat.assistant" { if e.frame.minX < -1 || e.frame.maxX > w + 1 { wide.append("\(e.identifier) \(e.frame)") }; return }
      // A plain scroll view's insides may be wider (code), and a pager's other pages are beside the screen.
      if e.elementType == .scrollView, e.frame.height < 140 { return }
      if [.staticText, .button, .textField, .image].contains(e.elementType), e.frame.width > 1, e.frame.minX < -1 || e.frame.maxX > w + 1 {
        wide.append("\(e.elementType.rawValue) \(e.identifier) “\(e.label.prefix(40))” \(e.frame)")
      }
      e.children.forEach(walk)
    }
    walk(tree)
    XCTAssertTrue(wide.isEmpty, "\(what) is wider than \(w): \(wide.prefix(5))", line: line)
  }

  func shot(_ dir: String?, _ name: String) {
    let s = XCUIScreen.main.screenshot()
    let a = XCTAttachment(screenshot: s)
    a.name = name
    a.lifetime = .keepAlways
    add(a)
    if let dir { try? s.pngRepresentation.write(to: URL(fileURLWithPath: dir).appending(path: "\(name).png")) }
  }
}
