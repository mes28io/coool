// What the phone makes of the Mac's text: the prompt's tag, Markdown, steps in words, long streams, message states.

import Foundation
@testable import RemoteProtocol
import XCTest

final class ReadingTests: XCTestCase {
  func testTheTagNeverShows() {
    XCTAssertEqual(PromptTag.strip("[Code mode]\n\nFix the tests"), "Fix the tests")
    XCTAssertEqual(PromptTag.strip("[Code mode · Browser panel open]\n\nFix it"), "Fix it")
    XCTAssertEqual(PromptTag.title("[Code mode] Fix the tests"), "Fix the tests")
    let design = "[Design mode · design/app.coool-design.json · selected: [f1] \"Frame\"]\n\nSelection:\n- [f1] \"Frame\" frame 390×844 at 0,0\n\nMake the title bigger"
    XCTAssertEqual(PromptTag.strip(design), "Make the title bigger")
    XCTAssertEqual(PromptTag.title(String(design.prefix(40))), "Design chat", "cut inside the tag")
    XCTAssertEqual(PromptTag.title("[Code mode]"), "")
    // Not a tag: left alone.
    for t in ["[Design mode is fun]\n\nhi", "fix [Code mode]\n\nit", "[Code modest] x", "plain", ""] { XCTAssertEqual(PromptTag.strip(t), t); XCTAssertEqual(PromptTag.title(t), t) }
  }

  func testTables() {
    let b = Markdown.blocks("Limits:\n\n| Plan | Per minute |\n|:---|---:|\n| Free | 60 |\n| Pro | `a|b` \\| x |\n| Short |\n\nAfter")
    XCTAssertEqual(b, [.para("Limits:"), .table(["Plan", "Per minute"], [["Free", "60"], ["Pro", "`a|b` | x"], ["Short", ""]]), .para("After")])
    // A table right under a line of text, and pipes that are no table.
    XCTAssertEqual(Markdown.blocks("Here:\n|a|b|\n|-|-|"), [.para("Here:"), .table(["a", "b"], [])])
    XCTAssertEqual(Markdown.blocks("run a | b"), [.para("run a | b")])
  }

  func testATableWhoseFirstHeaderIsEmpty() {
    let b = Markdown.blocks("| | Before | Now |\n|---|---|---|\n| Taps | 3 | 1 |\n| | x | |")
    XCTAssertEqual(b, [.table(["", "Before", "Now"], [["Taps", "3", "1"], ["", "x", ""]])])
  }

  func testBlocks() {
    XCTAssertEqual(Markdown.blocks("# T\ntext\nmore  \nline\n\n- a\n  still a\n  - b\n1. one\n2) two\n> q\n> r\n---"), [
      .heading(1, "T"), .para("text more\nline"), .bullet("a still a", 0), .bullet("b", 1), .numbered("1.", "one", 0), .numbered("2.", "two", 0), .quote("q\nr"), .rule,
    ])
    XCTAssertEqual(Markdown.blocks("```swift\nlet a = 1\n\n| x |\n```\nend"), [.code("let a = 1\n\n| x |", "swift"), .para("end")])
    XCTAssertEqual(Markdown.blocks("```\nopen"), [.code("open", nil)], "a block still being written")
  }

  func testStepsInWords() {
    XCTAssertEqual(StepWords.phrase(tool: "Bash", target: "cd /x && CI=1 cargo test -p api", running: true), "Running cargo test")
    XCTAssertEqual(StepWords.phrase(tool: "Bash", target: "/usr/bin/python3 x.py", running: false), "Ran python3")
    XCTAssertEqual(StepWords.phrase(tool: "Bash", target: "for f in *; do x; done", running: false), "Ran a command")
    XCTAssertEqual(StepWords.phrase(tool: "Bash", target: "$(x)", running: false), "Ran a command")
    XCTAssertEqual(StepWords.phrase(tool: "Edit", target: "src/a.rs", running: true), "Editing a.rs")
    XCTAssertEqual(StepWords.phrase(tool: "mcp__coool-device__browser_click", target: "", running: false), "Used the Browser")
    XCTAssertEqual(StepWords.phrase(tool: "mcp__coool-device__show", target: "", running: false), "Showed a picture")
    XCTAssertEqual(StepWords.phrase(tool: "mcp__davids__scene_info", target: "", running: false), "Used scene info")
    XCTAssertEqual(StepWords.summary([("Read", "a"), ("Read", "b"), ("Bash", "ls"), ("Bash", "pwd"), ("Edit", "x/c.rs"), ("Edit", "x/c.rs")]), "Read 2 files, ran 2 commands, edited c.rs")
    XCTAssertEqual(StepWords.summary([("Grep", "a"), ("Grep", "b")]), "Searched the code")
  }

  func testALongStreamKeepsItsStart() {
    let whole = (0..<900).map { "word\($0)" }.joined(separator: " ")
    let a = String(whole.prefix(3000)), b = String(whole.prefix(3400).suffix(3000))
    XCTAssertEqual(StreamJoin.join(a, b), String(whole.prefix(3400)))
    XCTAssertEqual(StreamJoin.join("Hello", "Hello wor"), "Hello wor")
    XCTAssertEqual(StreamJoin.join("Hello", "Other"), "Other", "a new stream replaces the old one")
    XCTAssertNil(StreamJoin.join("Hello", nil))
  }

  func testMessageStages() {
    XCTAssertEqual(MessageStage.settled(state: "working", answered: false), .working)
    XCTAssertEqual(MessageStage.settled(state: "idle", answered: false), .sent)
    XCTAssertEqual(MessageStage.settled(state: "waiting", answered: false), .waitingForYou)
    XCTAssertNil(MessageStage.settled(state: "working", answered: true))
  }

  func testPicturesOfTheAgentAndTheirCaption() throws {
    let j = #"{"k":"t:1","role":"tool","tool":"x","text":"y","images":[{"key":"k1","name":"a.png","caption":"Checkout"},{"key":"k2"}],"caption":"Two screens"}"#
    let it = try JSONDecoder().decode(LiveItem.self, from: Data(j.utf8))
    XCTAssertEqual(it.caption, "Two screens")
    XCTAssertEqual(it.images?.map(\.caption), ["Checkout", nil])
    XCTAssertNil(try JSONDecoder().decode(LiveItem.self, from: Data(#"{"k":"t:1","role":"tool"}"#.utf8)).caption, "today's Mac")
  }

  func testEveryAccountKeepsItsOwnName() throws {
    let j = #"{"projects":[],"usage":{"claude":null,"codex":{"plan":"Plus","windows":[]},"opencode":{"plan":"OpenCode Go","windows":[]},"antigravity":{"windows":[]}}}"#
    let o = try JSONDecoder().decode(Overview.self, from: Data(j.utf8))
    XCTAssertEqual(Set(o.usage!.keys), ["codex", "opencode", "antigravity"])
    XCTAssertEqual(["claude", "codex", "opencode", "antigravity"].map(providerName), ["Claude", "Codex", "OpenCode", "Antigravity"])
    XCTAssertEqual(providerName("gemini"), "Gemini", "an account this app doesn't know is never called Codex")
  }
}
