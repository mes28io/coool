// How what the Mac sends reads on a phone. Nothing here is on the wire: text in, text out, so it is unit tested
// (ReadingTests). The tag coool adds to a prompt for the agent taken off, Markdown as blocks (tables included), a
// tool step in plain words, a stream the Mac sends as a sliding tail put back together, and what can be said about a
// message the person sent.

import Foundation

// ---------------------------------------------------------------- the prompt's tag

/// coool starts every prompt with a line for the agent: "[Code mode]" or "[Design mode · file · selected: …]" (then,
/// in Design, a "Selection:" list). It isn't the person's text: no title, preview or bubble shows it. As the Mac's
/// `stripPreamble` (app/src/lib/design/chatContext.ts), and also when a title's newlines became spaces or it was cut.
public enum PromptTag {
  public static func strip(_ s: String) -> String { split(s) ?? s }

  /// For a title: never the tag, even when it was cut inside it (then there is no text of the person's left).
  public static func title(_ s: String) -> String {
    guard tagged(s) else { return s }
    let t = (split(s) ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
    if !t.isEmpty { return t }
    return s.hasPrefix("[Design") ? "Design chat" : ""
  }

  private static func tagged(_ s: String) -> Bool {
    for name in ["[Code mode", "[Design mode"] where s.hasPrefix(name) {
      let rest = s.dropFirst(name.count)
      if rest.isEmpty || rest.hasPrefix("]") || rest.hasPrefix(" ·") { return true }
    }
    return false
  }

  /// The text after the tag; nil if there is no whole tag (a text that only looks like one stays as it is).
  private static func split(_ s: String) -> String? {
    guard tagged(s) else { return nil }
    // The tag names layers as [id]: its end is the bracket that closes the first one.
    var depth = 0
    var end: String.Index?
    for i in s.indices {
      if s[i] == "[" { depth += 1 } else if s[i] == "]" { depth -= 1 }
      if depth == 0 { end = s.index(after: i); break }
    }
    guard let end else { return nil }
    var rest = s[end...]
    guard rest.isEmpty || rest.first?.isWhitespace == true else { return nil }
    rest = rest.drop { $0.isWhitespace }
    if s.hasPrefix("[Design"), rest.hasPrefix("Selection:\n") {
      var lines = rest.components(separatedBy: "\n").dropFirst()
      while let l = lines.first, l.hasPrefix("- ") { lines = lines.dropFirst() }
      rest = lines.joined(separator: "\n").drop { $0.isWhitespace }
    } else if s.hasPrefix("[Design"), rest.hasPrefix("Selection: - ") {
      return ""  // on one line, the list can't be told from the text
    }
    return String(rest)
  }
}

// ---------------------------------------------------------------- markdown

public enum Markdown {
  public enum Block: Hashable, Sendable {
    case heading(Int, String), bullet(String, Int), numbered(String, String, Int), quote(String), code(String, String?)
    case para(String), table([String], [[String]]), rule
  }

  public static func blocks(_ text: String) -> [Block] {
    var out: [Block] = []
    var para = ""
    var quote: [String] = []
    var code: [String]?
    var fence = "", lang: String?
    func flush() {
      if !para.isEmpty { out.append(.para(para)); para = "" }
      if !quote.isEmpty { out.append(.quote(quote.joined(separator: "\n"))); quote = [] }
    }
    let lines = text.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
    var i = 0
    while i < lines.count {
      let raw = lines[i]
      let line = raw.trimmingCharacters(in: .whitespaces)
      i += 1
      if code != nil {
        if line.hasPrefix(fence), line.allSatisfy({ $0 == fence.first }) {
          out.append(.code(code!.joined(separator: "\n"), lang))
          code = nil
        } else {
          code!.append(raw)
        }
        continue
      }
      if line.hasPrefix("```") || line.hasPrefix("~~~") {
        flush()
        fence = String(line.prefix { $0 == line.first })
        let l = line.dropFirst(fence.count).trimmingCharacters(in: .whitespaces)
        lang = l.isEmpty ? nil : String(l.split(separator: " ")[0])
        code = []
        continue
      }
      if line.isEmpty { flush(); continue }
      if line.hasPrefix(">") {
        if !para.isEmpty { flush() }
        quote.append(line.dropFirst().trimmingCharacters(in: .whitespaces))
        continue
      }
      if !quote.isEmpty { flush() }
      if ["---", "***", "___"].contains(line) { flush(); out.append(.rule); continue }
      let hashes = line.prefix { $0 == "#" }.count
      if (1...6).contains(hashes), line.dropFirst(hashes).hasPrefix(" ") {
        flush()
        out.append(.heading(hashes, line.dropFirst(hashes).trimmingCharacters(in: .whitespaces)))
        continue
      }
      // A table: a row of cells, then a row of dashes.
      if line.contains("|"), i < lines.count, let n = separator(lines[i]) {
        let head = cells(line)
        if head.count == n {
          flush()
          i += 1
          var rows: [[String]] = []
          while i < lines.count, lines[i].contains("|"), !lines[i].trimmingCharacters(in: .whitespaces).isEmpty {
            var r = Array(cells(lines[i]).prefix(n))
            r += Array(repeating: "", count: n - r.count)
            rows.append(r)
            i += 1
          }
          out.append(.table(head, rows))
          continue
        }
      }
      let depth = min(4, raw.prefix { $0 == " " || $0 == "\t" }.reduce(0) { $0 + ($1 == "\t" ? 2 : 1) } / 2)
      if line.hasPrefix("- ") || line.hasPrefix("* ") || line.hasPrefix("+ ") {
        flush()
        var t = String(line.dropFirst(2))
        if t.hasPrefix("[ ] ") { t = "☐ " + t.dropFirst(4) } else if t.lowercased().hasPrefix("[x] ") { t = "☑ " + t.dropFirst(4) }
        out.append(.bullet(t, depth))
        continue
      }
      if let dot = line.firstIndex(where: { $0 == "." || $0 == ")" }), !line[..<dot].isEmpty, line[..<dot].count <= 3, line[..<dot].allSatisfy(\.isNumber),
        line[line.index(after: dot)...].hasPrefix(" ") {
        flush()
        out.append(.numbered(line[..<dot] + ".", String(line[line.index(dot, offsetBy: 2)...]), depth))
        continue
      }
      // A line under a list item, indented, belongs to it.
      if para.isEmpty, raw.first?.isWhitespace == true, let last = out.last, i >= 2, !lines[i - 2].trimmingCharacters(in: .whitespaces).isEmpty {
        if case .bullet(let t, let d) = last { out[out.count - 1] = .bullet(t + " " + line, d); continue }
        if case .numbered(let n, let t, let d) = last { out[out.count - 1] = .numbered(n, t + " " + line, d); continue }
      }
      let hard = raw.hasSuffix("  ") || raw.hasSuffix("\\")
      let t = line.hasSuffix("\\") ? String(line.dropLast()) : line
      para += (para.isEmpty || para.hasSuffix("\n") ? "" : " ") + t + (hard ? "\n" : "")
    }
    if let c = code { out.append(.code(c.joined(separator: "\n"), lang)) }
    while para.hasSuffix("\n") { para.removeLast() }
    flush()
    return out
  }

  /// "|---|:--:|" -> the number of columns; nil if it isn't a table's second line.
  static func separator(_ s: String) -> Int? {
    guard s.contains("-"), s.contains("|") else { return nil }
    let c = cells(s)
    guard !c.isEmpty, c.allSatisfy({ !$0.isEmpty && $0.contains("-") && $0.allSatisfy { $0 == "-" || $0 == ":" } }) else { return nil }
    return c.count
  }

  /// A row's cells: outer pipes dropped; an escaped pipe, or one inside `code`, is text.
  static func cells(_ s: String) -> [String] {
    var out: [String] = [], cur = ""
    var code = false, escaped = false
    for ch in s.trimmingCharacters(in: .whitespaces) {
      if escaped { cur += ch == "|" ? "|" : "\\\(ch)"; escaped = false; continue }
      if ch == "\\" { escaped = true; continue }
      if ch == "`" { code.toggle() }
      if ch == "|", !code { out.append(cur); cur = "" } else { cur.append(ch) }
    }
    if escaped { cur += "\\" }
    out.append(cur)
    out = out.map { $0.trimmingCharacters(in: .whitespaces) }
    if out.first == "" { out.removeFirst() }
    if out.last == "" { out.removeLast() }
    return out
  }
}

// ---------------------------------------------------------------- steps in words

/// A tool step as a person says it: "Edited rate_limit.rs", "Running cargo test". The command itself is one tap away.
public enum StepWords {
  public enum Kind: Equatable, Sendable { case read, edit, create, command, search, web, agent, plan, browser, show, simulator, mac, other }

  public static func kind(_ tool: String?) -> Kind {
    let t = (tool ?? "").lowercased()
    switch t {
    case "read", "view", "read_file": return .read
    case "edit", "multiedit", "str_replace_based_edit_tool", "apply_patch", "patch", "notebookedit": return .edit
    case "write": return .create
    case "bash", "shell", "exec_command", "local_shell", "command_execution": return .command
    case "grep", "glob", "search", "ls", "find", "toolsearch": return .search
    case "webfetch", "websearch", "web_search": return .web
    case "task", "agent": return .agent
    case "todowrite", "exitplanmode", "update_plan": return .plan
    default: break
    }
    let name = t.hasPrefix("mcp__coool-device__") ? String(t.dropFirst("mcp__coool-device__".count)) : t
    if name == "show" { return .show }
    if name.hasPrefix("browser_") { return .browser }
    if name.hasPrefix("mac_") { return .mac }
    if name.hasPrefix("sim_") || t.hasPrefix("mcp__coool-device__") { return .simulator }
    return .other
  }

  /// "Edit · src/a.rs" -> ("Edit", "src/a.rs").
  public static func split(_ s: String) -> (tool: String, target: String) {
    guard let r = s.range(of: " · ") else { return (s, "") }
    return (String(s[..<r.lowerBound]), String(s[r.upperBound...]))
  }

  /// One step: what it does now, or did.
  public static func phrase(tool: String?, target: String, running: Bool) -> String {
    func v(_ now: String, _ then: String) -> String { running ? now : then }
    let file = fileName(target)
    switch kind(tool) {
    case .read: return v("Reading", "Read") + " " + (file ?? "a file")
    case .edit: return v("Editing", "Edited") + " " + (file ?? "files")
    case .create: return v("Writing", "Wrote") + " " + (file ?? "a file")
    case .command: return v("Running", "Ran") + " " + (program(target) ?? "a command")
    case .search: return v("Searching the code", "Searched the code")
    case .web: return v("Looking on the web", "Looked on the web")
    case .agent: return v("Agent: ", "Agent: ") + (target.isEmpty ? "working" : target)
    case .plan: return v("Updating its plan", "Updated its plan")
    case .browser: return v("Using the Browser", "Used the Browser")
    case .show: return v("Showing a picture", "Showed a picture")
    case .simulator: return v("Using the iPhone simulator", "Used the iPhone simulator")
    case .mac: return v("Using the sandbox Mac", "Used the sandbox Mac")
    case .other:
      let name = (tool ?? "").components(separatedBy: "__").last?.replacingOccurrences(of: "_", with: " ") ?? ""
      return name.isEmpty ? v("Working", "Did a step") : v("Using ", "Used ") + name
    }
  }

  /// A run of steps as one line: "Read 3 files, ran 2 commands, edited rate_limit.rs".
  public static func summary(_ steps: [(tool: String?, target: String)]) -> String {
    if steps.count == 1 { return phrase(tool: steps[0].tool, target: steps[0].target, running: false) }
    var order: [Kind] = [], by: [Kind: [(tool: String?, target: String)]] = [:]
    for s in steps {
      let k = kind(s.tool)
      if let i = order.firstIndex(where: { $0 == k }) { by[order[i]]?.append(s) } else { order.append(k); by[k] = [s] }
    }
    var parts: [String] = []
    for k in order {
      let ss = by[k] ?? []
      let files = Set(ss.map(\.target)).count
      switch k {
      case _ where ss.count == 1: parts.append(phrase(tool: ss[0].tool, target: ss[0].target, running: false))
      case .read: parts.append(files == 1 ? "Read \(fileName(ss[0].target) ?? "a file")" : "Read \(files) files")
      case .edit: parts.append(files == 1 ? "Edited \(fileName(ss[0].target) ?? "a file")" : "Edited \(files) files")
      case .create: parts.append("Wrote \(files) file\(files == 1 ? "" : "s")")
      case .command: parts.append("Ran \(ss.count) commands")
      case .agent: parts.append("Used \(ss.count) agents")
      case .show: parts.append("Showed \(ss.count) pictures")
      case .other: parts.append("Used \(ss.count) tools")
      default: parts.append(phrase(tool: ss[0].tool, target: "", running: false))
      }
    }
    return parts.enumerated().map { i, p in i == 0 ? p : p.prefix(1).lowercased() + p.dropFirst() }.joined(separator: ", ")
  }

  static func fileName(_ target: String) -> String? {
    let n = target.split(separator: "/").last.map(String.init) ?? ""
    return n.isEmpty ? nil : n
  }

  /// The program a command runs ("cd x && cargo test -p api" -> "cargo test"): enough to know, not the whole line.
  static func program(_ cmd: String) -> String? {
    let quiet: Set<String> = ["cd", "export", "source", "set", "echo", "sleep", "mkdir", "true"]
    let withVerb: Set<String> = ["git", "npm", "pnpm", "yarn", "bun", "cargo", "swift", "docker", "gh", "go", "make", "pod", "brew", "uv", "npx"]
    let wrap: Set<String> = ["sudo", "nice", "time", "env", "exec", "nohup"]
    let parts = cmd.replacingOccurrences(of: "&&", with: "\n").replacingOccurrences(of: ";", with: "\n").components(separatedBy: "\n")
    for p in parts {
      var w = p.split(separator: " ").map(String.init)
      while let f = w.first, wrap.contains(f) || f.contains("=") || f.hasPrefix("-") || Int(f) != nil { w.removeFirst() }
      guard let f = w.first?.split(separator: "/").last.map(String.init), !quiet.contains(f) else { continue }
      guard !["for", "while", "if", "until", "case", "function"].contains(f) else { return nil }
      guard f.count <= 24, f.allSatisfy({ $0.isLetter || $0.isNumber || "-_.+".contains($0) }) else { return nil }
      if withVerb.contains(f), w.count > 1, w[1].count <= 20, w[1].allSatisfy({ $0.isLetter || "-:".contains($0) }), !w[1].hasPrefix("-") { return "\(f) \(w[1])" }
      return f
    }
    return nil
  }
}

// ---------------------------------------------------------------- the stream

/// The Mac sends the text being written as its newest 3000 characters: past that the start slides away. This keeps the
/// whole of it, so a long reply doesn't lose its beginning (or an open code block) while it is written.
public enum StreamJoin {
  public static func join(_ old: String?, _ new: String?) -> String? {
    guard let new, !new.isEmpty else { return new }
    guard let old, !old.isEmpty, !new.hasPrefix(old), new.unicodeScalars.count >= 2900 else { return new }
    let probe = String(new.prefix(120))
    guard let r = old.range(of: probe, options: .backwards) else { return new }
    // What follows the probe must agree with what was there already.
    let kept = old[r.lowerBound...]
    return new.hasPrefix(kept) ? String(old[..<r.lowerBound]) + new : new
  }
}

// ---------------------------------------------------------------- what can be said about a sent message

/// The line under the person's newest message. Only what is known: "Sent" once the Mac answered that it took it (or
/// its own copy is in the chat), "working" only when the Mac says the chat works on it.
public enum MessageStage: Equatable, Sendable {
  case sending
  /// Still no answer after a while.
  case slow
  case failed(String)
  case sent
  case working
  case waitingForYou

  /// For a message the Mac has a copy of. `answered`: something of the agent's (a step, a reply, a stream) follows it.
  public static func settled(state: String?, answered: Bool) -> MessageStage? {
    if answered { return nil }
    switch state {
    case "working": return .working
    case "waiting": return .waitingForYou
    default: return .sent
    }
  }
}

/// An account's own name (the overview's usage key): one this app doesn't know keeps its key, never another's name.
public func providerName(_ p: String) -> String {
  switch p {
  case "claude": "Claude"
  case "codex": "Codex"
  case "opencode": "OpenCode"
  case "antigravity": "Antigravity"
  default: p.prefix(1).uppercased() + p.dropFirst()
  }
}
