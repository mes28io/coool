// Debug builds only: invented data for screenshots (`--demo <screen>`). Nothing here talks to a relay.

#if DEBUG
  import CryptoKit
  import Foundation
  import LocalAuthentication
  import RemoteProtocol
  import UIKit

  @MainActor
  enum Demo {
    /// The value after a launch argument (`--e2e-audio <path>`).
    static func arg(_ name: String) -> String? {
      let a = ProcessInfo.processInfo.arguments
      guard let i = a.firstIndex(of: name), i + 1 < a.count else { return nil }
      return a[i + 1]
    }

    /// The Mac's answer to a command, as the connection is (`--net slow|offline|fail`): slow answers after 14 s, offline
    /// never does (the wait is cut short here), fail refuses a message's first try and takes the second.
    static var tried: Set<String> = []
    static func perform(_ s: RemoteStore, _ cmd: Command, _ text: String) async -> Result<CommandResult, Error> {
      let ok = CommandResult(of: "demo", t: cmd.type, ok: true, session: cmd.type == "start" ? "chat:9" : nil, mode: "default")
      if let r = await always(s, cmd) { return r }
      switch arg("--net") {
      case "slow": try? await Task.sleep(for: .seconds(14))
      case "offline":
        try? await Task.sleep(for: .seconds(2))
        return .failure(RemoteStore.PerformError.noAnswer)
      case "fail":
        try? await Task.sleep(for: .milliseconds(500))
        if tried.insert(cmd.type + text).inserted { return .success(CommandResult(of: "demo", t: cmd.type, ok: false, error: "the agent's session has ended")) }
      default: try? await Task.sleep(for: .milliseconds(350))
      }
      return .success(ok)
    }

    /// The Mac's part in always allow (`--enrol silent|refused|expired|cancel|locked`, `--sign changed|cancel`; without
    /// one it works, and the click on the Mac comes after 4 s).
    static var waiting = false
    static func always(_ s: RemoteStore, _ cmd: Command) async -> Result<CommandResult, Error>? {
      let how = arg("--enrol")
      func said(_ ok: Bool, _ e: String? = nil) -> Result<CommandResult, Error> { .success(CommandResult(of: "demo", t: cmd.type, ok: ok, error: e)) }
      switch cmd {
      case .enrolAlways(let commit):
        try? await Task.sleep(for: .milliseconds(600))
        // As the Mac: no second request over one that waits.
        if waiting { return said(false, "a request is already waiting on your Mac: answer it there, or cancel it first") }
        if how == "silent" { return .failure(RemoteStore.PerformError.noAnswer) }
        s.always.challenge(AlwaysChallenge(commit: commit, nonce: randomId()))
        return said(true)
      case .enrolAlwaysKey(let e):
        try? await Task.sleep(for: .milliseconds(300))
        if how == "refused" { return said(false, "that key can't be used") }
        waiting = true
        s.always.take(AlwaysKeyState(pending: sha256Hex(e.key)))
        Task {
          try? await Task.sleep(for: .seconds(4))
          guard waiting else { return }
          waiting = false
          s.always.take(how == "expired" ? AlwaysKeyState() : AlwaysKeyState(confirmed: sha256Hex(e.key)))
        }
        return said(true)
      case .cancelEnrol:
        waiting = false
        s.always.take(AlwaysKeyState())
        return said(true)
      case .unenrolAlways:
        waiting = false
        s.always.take(AlwaysKeyState())
        return said(true)
      case .answer(let id, .always(let a), _) where arg("--sign") == "changed" && tried.insert("always").inserted:
        try? await Task.sleep(for: .milliseconds(400))
        // Refused, and the request comes again with another nonce.
        if var n = s.needs.first(where: { $0.id == id }), n.alwaysNonce == a.nonce {
          n.alwaysNonce = randomId()
          s.apply(.need(n))
        }
        return said(false, "that signature isn't for this request")
      default: return nil
      }
    }

    /// A software key for the Secure Enclave's, and a pause for the prompt.
    static func signer() -> AlwaysSigner {
      let k = P256.Signing.PrivateKey()
      let enrol = arg("--enrol"), sign = arg("--sign")
      return AlwaysSigner(publicKey: B64U.encode(k.publicKey.x963Representation)) { bytes, reason in
        Thread.sleep(forTimeInterval: 0.9)
        let how = reason.hasPrefix("Turn on") ? enrol : sign
        if how == "cancel" { throw LAError(.userCancel) }
        if how == "locked" { throw LAError(.biometryLockout) }
        return try k.signature(for: bytes).rawRepresentation
      }
    }

    /// Screenshots of the composer's states (`--compose text|attachments|recording|transcribing|slash|error`).
    static func compose(_ store: RemoteStore, session: String, text: inout String, atts: inout [Attachment], voice: VoiceCapture, error: inout String?) {
      guard store.demo, let state = arg("--compose") else { return }
      switch state {
      case "text": text = "Also cover the 429 path in the integration tests"
      case "attachments":
        text = "Does the limiter match this sketch?"
        atts = [Attachment(image: sketch(), name: "sketch.jpg"), Attachment(image: frame(), name: "screen.png"), Attachment(file: Data("[limits]\nper_minute = 60\n".utf8), name: "limits.toml")]
      case "recording": voice.pretend(.recording)
      case "transcribing": voice.pretend(.transcribing)
      case "slash": text = "/re"
      case "error": error = "Your Mac refused the attachment: only PDFs and text files can be sent"
      default: break
      }
    }

    /// The Mac's side of a demo send: its copy of the message a moment later, then (for a message) a reply that
    /// streams in about once a second, as the Mac packs it.
    static func echo(_ s: RemoteStore, _ o: Outgoing) {
      let id = o.session
      Task { @MainActor in
        let paced = arg("--net") == "paced"  // slow enough for a test to see every stage
        try? await Task.sleep(for: .milliseconds(paced ? 5000 : 1200))
        if o.isNote {
          var live = s.logs[id]?.live ?? ChatLive(state: "working")
          live.notes = (live.notes ?? []) + [LiveNote(id: randomId(), text: o.text, state: "queued")]
          s.took(ChatUpdate(session: id, items: [], live: live))
          return
        }
        let k = "u:\(randomId())"
        s.took(ChatUpdate(session: id, items: [LiveItem(k: k, role: "user", text: o.text)], live: ChatLive(state: "working", thinking: true, tally: Tally(steps: 0, since: Double(nowMs())))))
        try? await Task.sleep(for: .milliseconds(paced ? 6000 : 1500))
        let reply = "Here is the plan:\n\n1. Add a `RetryPolicy` with exponential backoff (200 ms, doubling, at most 5 tries) and jitter.\n2. Wrap each upload attempt and log the attempt number, the status and the delay.\n3. Stop retrying on 4xx except 429, which honours `Retry-After`.\n\nI'll start with the policy and its tests, then wire it into the client so every call site gets it for free."
        let words = reply.split(separator: " ", omittingEmptySubsequences: false)
        var n = 0
        while n < words.count {
          try? await Task.sleep(for: .milliseconds(950))
          n = min(words.count, n + 9)
          s.took(ChatUpdate(session: id, items: [], live: ChatLive(state: "working", text: words[..<n].joined(separator: " "), tally: Tally(steps: 0, since: Double(nowMs())))))
        }
        try? await Task.sleep(for: .milliseconds(700))
        s.took(ChatUpdate(session: id, items: [LiveItem(k: "a:\(randomId())", role: "assistant", text: reply)], live: ChatLive(state: "idle", tally: Tally(steps: 0))))
      }
    }

    static func store(_ screen: String) -> RemoteStore {
      let s = RemoteStore()
      s.demo = true
      switch screen {
      case "pairing": s.phase = .unpaired
      case "locked": s.phase = .locked
      case "revoked":
        s.phase = .unpaired
        s.revokedNotice = "This iPhone was removed in coool on your Mac, so it can no longer see or steer your sessions. To use Remote again, pair it once more: on the Mac, open Settings > Remote > Pair an iPhone."
      case "code":
        s.phase = .claiming
        s.claimState = .waiting(code: "851623")
      case "connecting":
        fill(s)
        s.sessions = [:]
        s.needs = []
        s.overview = nil
        s.live = false
        s.macLastSeen = nil
      case "nointernet":
        fill(s)
        s.phoneOnline = false
      case "offline":
        fill(s)
        s.macLastSeen = Int64(nowMs()) - 3_600_000 * 3
      case "empty":
        fill(s)
        s.sessions = [:]
        s.needs = []
        s.overview = Overview()
      default:
        fill(s)
      }
      return s
    }

    static func fill(_ s: RemoteStore) {
      let now = Double(nowMs())
      let far = Identity.generate()
      s.phase = .paired
      s.mac = PairedMac(relay: "https://example.convex.cloud", name: "Ada's iPhone", deviceId: randomId(), identity: .generate(), macId: "00112233445566778899aabbccddeeff", macSignPub: far.signPub, macBoxPub: far.boxPub, pairedAt: Int64(now) - 86_400_000 * 3)
      Drafts.use(s.mac)
      s.link = s.mac.flatMap { try? RemoteProtocol.Link($0) }
      s.live = true
      // `--mac old`: 0.12.6, which knows nothing of minor 3.
      let old = arg("--mac") == "old"
      s.macMinor = old ? 2 : 3
      s.macLastSeen = Int64(now) - 20_000
      let sessions = [
        SessionInfo(id: "chat:1", title: "[Code mode]\n\nWhy do invoices from March show the wrong month?", project: "invoices", cli: .claude, state: "waiting", lastActivity: now - 40_000, chat: true),
        SessionInfo(id: "chat:2", title: "Add rate limiting to /v2/search", project: "atlas-api", cli: .claude, state: "waiting", model: "claude-sonnet", lastActivity: now - 5_000, chat: true, step: "Edit · src/middleware/rate_limit.rs", agents: 2, steps: 14, turnStarted: now - 192_000),
        SessionInfo(id: "chat:3", title: "[Code mode · Browser panel open] Audit the /v2 routes for missing auth checks", project: "atlas-api", cli: .codex, state: "working", lastActivity: now - 20_000, chat: true, step: "Bash · rg -n \"fn handler\" src/routes", steps: 6, turnStarted: now - 64_000),
        SessionInfo(id: "chat:4", title: "Return 429 with a Retry-After header", project: "atlas-api", cli: .claude, state: "idle", lastActivity: now - 720_000, chat: true),
        SessionInfo(id: "chat:7", title: "Check the checkout on phone and desktop", project: "storefront-with-a-long-project-name", cli: .claude, state: "idle", lastActivity: now - 1_500_000, chat: true),
        SessionInfo(id: "chat:8", title: "[Design mode · design/app.coool-design.json · selected: [f1] \"Fra", project: "storefront-with-a-long-project-name", cli: .claude, state: "idle", lastActivity: now - 260_000_000, chat: true),
        SessionInfo(id: "codex:9", title: "Port the shader pipeline to wgpu", project: "pixelforge", cli: .codex, state: "ended", lastActivity: now - 7_200_000, chat: false),
        SessionInfo(id: "chat:5", title: "Which storage should the notes sync use?", project: "notes-ios", cli: .claude, state: "waiting", lastActivity: now - 90_000, chat: true),
        SessionInfo(id: "chat:6", title: "Sketch the onboarding plan", project: "notes-ios", cli: .claude, state: "waiting", lastActivity: now - 150_000, chat: true),
        SessionInfo(id: "claude:8", title: "Fix the flaky upload test", project: "invoices", cli: .claude, state: "ended", lastActivity: now - 86_400_000, chat: false),
      ]
      s.sessions = Dictionary(uniqueKeysWithValues: sessions.map { ($0.id, RemoteStore.clean($0)) })
      for x in sessions where x.id != "chat:4" { s.markRead(x.id) }
      s.needs = [
        Need(id: "1:a", session: "chat:1", kind: "permission", tool: "Bash", summary: "rm -rf node_modules/.cache dist && npm test", command: "rm -rf node_modules/.cache dist && npm test", explanation: "Clear the build cache and run the unit tests", risk: "Deletes files recursively", what: "Run a command", read: AiRead(what: "Deletes two build folders, then runs the test suite.", why: "The cached build still has the old date parser, so the tests would pass on stale code.", check: ["Both folders are inside the project", "Nothing outside it is touched"])),
        Need(id: "2:e", session: "chat:2", kind: "permission", tool: "Edit", summary: "src/middleware/rate_limit.rs", command: "src/middleware/rate_limit.rs", what: "Edit a file", diff: Diff(path: "src/middleware/rate_limit.rs", before: "pub fn limit(key: &str) -> bool {\n    // TODO: real budget\n    true\n}", after: "pub fn limit(key: &str, budget: &Budget) -> bool {\n    let bucket = BUCKETS.entry(key);\n    bucket.take(1, budget.per_minute)\n}")),
        Need(id: "5:b", session: "chat:5", kind: "question", tool: "Question", summary: "", questions: [Question(question: "Which storage should the notes sync use?", options: ["CloudKit", "SQLite with a custom sync", "Keep it local for now"], multi: false, allowOther: true)], what: "A question"),
        Need(id: "6:p", session: "chat:6", kind: "plan", tool: "ExitPlanMode", summary: "Onboarding in three screens", what: "Approve a plan", plan: "# Onboarding in three screens\n\n1. **Welcome**: one line on what the app does, and *Continue*.\n2. **Sync**: CloudKit on by default, with a plain-words note.\n3. **First note**: an example note the person can keep or delete.\n\n## Not in this pass\n- Account sign-in\n- Import from other apps\n\n```swift\nstruct OnboardingView: View { … }\n```"),
      ]
      if !old {
        let npm = ["Bash(npm test *)"]
        s.needs[0].input = String(repeating: "ab", count: 32)
        s.needs[0].alwaysNonce = randomId()
        s.needs[0].details = [.init(name: "timeout", value: "120000"), .init(name: "run_in_background", value: "true")]
        s.needs[0].always = [
          AlwaysRule(id: "0", label: "Allow `npm test` in this chat", detail: "Until this chat ends. Nothing is saved.", scope: "chat", rules: npm),
          AlwaysRule(id: "1", label: "Always allow `npm test` commands in this project", detail: "Claude Code stops asking for them here.", scope: "project", file: ".claude/settings.local.json", rules: npm),
          AlwaysRule(id: "2", label: "Always allow `npm test` commands everywhere", detail: "Claude Code stops asking for them in every project.", scope: "user", file: "~/.claude/settings.json", rules: npm),
        ]
      }
      // `--cut`: a request the Mac couldn't send whole. (Short on purpose: only `cut` says there is more.)
      if ProcessInfo.processInfo.arguments.contains("--cut") {
        s.needs[0] = Need(id: "1:a", session: "chat:1", kind: "permission", tool: "Bash", summary: "python3 migrate.py", command: "python3 migrate.py", what: "Run a command", cut: true, input: String(repeating: "cd", count: 32))
      }
      if arg("--always") != nil {
        let k = signer(), h = sha256Hex(k.publicKey)
        switch arg("--always") {
        case "none": s.always.pretend(nil, nil, bio: false)
        case "waiting":
          waiting = true
          s.always.pretend(k, AlwaysKeyState(pending: h))
        case "changed":
          s.always.pretend(nil, nil)
          s.always.trouble = "The faces or fingerprints on this iPhone changed, so its key for always allow stopped working. Turn it on again to make a new one."
        default: s.always.pretend(k, AlwaysKeyState(confirmed: h))
        }
      }
      // `--long`: an edit whose one real change is past line 900, and more in the command than the change says.
      if ProcessInfo.processInfo.arguments.contains("--long"), let i = s.needs.firstIndex(where: { $0.id == "2:e" }) {
        let old = (0..<950).map { "line \($0)" }
        var new = old.map { $0 + "!" }
        new[940] = "the last thing changed"
        s.needs[i].diff = Diff(path: "Users/ada/code/atlas-api/services/search/src/middleware/rate_limit.rs", before: old.joined(separator: "\n"), after: new.joined(separator: "\n"))
        s.needs[i].command = "/Users/ada/code/atlas-api/services/search/src/middleware/rate_limit.rs"
      }
      // `--words`: the Mac's own words about the first request come later than the request.
      if ProcessInfo.processInfo.arguments.contains("--words") {
        let whole = s.needs[0]
        s.needs[0].read = nil
        s.needs[0].risk = nil
        Task {
          try? await Task.sleep(for: .seconds(6))
          s.apply(.need(whole))
        }
      }
      // `--swap`: the CLI uses the first request's id again for another one, while it is read.
      if ProcessInfo.processInfo.arguments.contains("--swap") {
        Task {
          try? await Task.sleep(for: .seconds(9))
          var n = s.needs[0]
          n.input = String(repeating: "ef", count: 32)
          n.details = [.init(name: "dangerouslyDisableSandbox", value: "true")]
          s.apply(.need(n))
        }
      }
      // `--tap <chat>`: a notification for it is tapped a moment after the start; `gone`: for one that isn't listed.
      if let t = arg("--tap"), let l = s.link {
        Task {
          try? await Task.sleep(for: .seconds(5))
          s.tapped(l.pushRef(t))
          if t == "gone" { s.apply(.snapshot(sessions: Array(s.sessions.values), needs: s.needs, minor: 3)) }
        }
      }
      s.unseen = ["5:b", "6:p"]
      s.projects = [Project(id: "a", name: "atlas-api"), Project(id: "b", name: "invoices"), Project(id: "c", name: "notes-ios"), Project(id: "d", name: "pixelforge"), Project(id: "e", name: "storefront-with-a-long-project-name")]
      s.options = StartOptions(
        claude: .init(models: [.init(id: "opus", label: "Opus (latest)"), .init(id: "sonnet", label: "Sonnet (latest)"), .init(id: "haiku", label: "Haiku (latest)")], modes: [.init(id: "default", label: "Ask me before each change"), .init(id: "acceptEdits", label: "Edit files freely, ask before commands"), .init(id: "plan", label: "Plan first, change nothing until I say")], model: "sonnet", mode: "default"),
        codex: .init(models: [.init(id: "gpt-5-codex", label: "GPT-5 Codex")], modes: [.init(id: "untrusted", label: "Ask me before anything that isn’t plainly safe"), .init(id: "on-request", label: "Work on its own, ask when it needs to")], mode: "untrusted"))
      s.overview = Overview(projects: [
        .init(name: "atlas-api", working: 2, idle: 1, sessions: ["chat:2", "chat:3", "chat:4"],
              agents: [.init(session: "chat:2", agents: [.init(label: "Find every /v2 route", step: "Grep · fn handler"), .init(label: "Read the config loader", step: "Read · src/config.rs")])],
              changes: [
                .init(session: "chat:2", kind: "edit", action: "Edited", object: "src/middleware/rate_limit.rs", times: 3, ts: now - 30_000),
                .init(session: "chat:2", kind: "create", action: "Wrote", object: "tests/rate_limit.rs", ts: now - 95_000),
                .init(session: "chat:3", kind: "edit", action: "Edited", object: "src/routes/search.rs", ts: now - 140_000),
                .init(session: "chat:4", kind: "commit", action: "Committed", object: "Return 429 with Retry-After", ts: now - 700_000),
                .init(session: "chat:4", kind: "push", action: "Pushed", object: "feature/limits", ts: now - 690_000),
              ],
              overlaps: [.init(file: "src/routes/search.rs", sessions: ["chat:2", "chat:3"], titles: ["Add rate limiting to /v2/search", "Audit the /v2 routes"], ts: now - 140_000)],
              commits: [.init(short: "4f2a91c", subject: "Return 429 with a Retry-After header", ts: now - 700_000, files: 3), .init(short: "b81e0d4", subject: "Split the search handler", ts: now - 7_200_000, files: 5), .init(short: "0c77a12", subject: "Merge branch 'feature/pagination'", ts: now - 86_400_000, files: 9, merge: true)],
              branch: "feature/limits"),
        .init(name: "invoices", needs: 1, sessions: ["chat:1"], changes: [.init(session: "chat:1", kind: "edit", action: "Edited", object: "src/dates.ts", ts: now - 60_000)], branch: "main"),
        .init(name: "notes-ios", needs: 2, sessions: ["chat:5", "chat:6"], branch: "main"),
      ], usage: [
        "claude": .init(plan: "Max", windows: [.init(label: "Current session", kind: "session", percent: 64, resets: now + 2 * 3_600_000), .init(label: "Weekly (all models)", kind: "weekly", percent: 71, resets: now + 3 * 86_400_000)]),
        "codex": .init(plan: "Plus", windows: [.init(label: "5 h", kind: "session", percent: 12, resets: now + 4 * 3_600_000), .init(label: "Weekly", kind: "weekly", percent: 48, resets: now + 5 * 86_400_000)]),
        "opencode": .init(plan: "OpenCode Go", windows: [.init(label: "5 hours", kind: "session", percent: 8, resets: now + 3 * 3_600_000), .init(label: "Weekly", kind: "weekly", percent: 22, resets: now + 4 * 86_400_000), .init(label: "Monthly", kind: "monthly", percent: 81, resets: now + 12 * 86_400_000)]),
        "antigravity": .init(windows: [.init(label: "Gemini Pro", kind: "model", percent: 35, resets: now + 5 * 3_600_000)]),
      ])
      var log = LiveLog()
      log.apply(ChatUpdate(session: "chat:2", items: [
        LiveItem(k: "u1", role: "user", text: "Add rate limiting to /v2/search: 60 requests a minute per API key, 429 with Retry-After. The sketch is attached.", images: [ImageRef(key: "demo-sketch", name: "sketch.jpg")]),
        LiveItem(k: "t1", role: "tool", text: "src/routes/search.rs", tool: "Read", ok: true),
        LiveItem(k: "t2", role: "tool", text: "token bucket", tool: "Grep", ok: true),
        LiveItem(k: "a1", role: "assistant", text: "There's no limiter yet. I'll add a **token bucket** keyed by API key in `middleware/rate_limit.rs` and wire it into the `/v2` router."),
        LiveItem(k: "g1", role: "agent", text: "Find every /v2 route", tool: "Task", steps: 7),
        LiveItem(k: "t3", role: "tool", text: "src/middleware/rate_limit.rs", tool: "Edit", ok: true, diff: Diff(path: "src/middleware/rate_limit.rs", before: "pub fn limit(key: &str) -> bool {\n    // TODO: real budget\n    true\n}", after: "pub fn limit(key: &str, budget: &Budget) -> bool {\n    let bucket = BUCKETS.entry(key);\n    bucket.take(1, budget.per_minute)\n}")),
        LiveItem(k: "n1", role: "notice", text: "Allowed Bash from Ada's iPhone"),
        LiveItem(k: "t4", role: "tool", text: "cargo test -p api rate_limit", tool: "Bash"),
      ], reset: true, live: ChatLive(state: "waiting", step: "Edit · src/middleware/rate_limit.rs", tally: Tally(steps: 14, edits: 3, since: now - 192_000)), meta: meta(cli: "claude", model: "claude-sonnet")))
      s.logs["chat:2"] = log
      var idle = LiveLog()
      idle.apply(ChatUpdate(session: "chat:4", items: [
        LiveItem(k: "u1", role: "user", text: "Return 429 with a Retry-After header when the limiter says no."),
        LiveItem(k: "t1", role: "tool", text: "src/middleware/rate_limit.rs", tool: "Edit", ok: true),
        LiveItem(k: "a1", role: "assistant", text: "Done: a refused request now gets **429** and `Retry-After` set to the seconds until the bucket refills. The tests cover both."),
      ], reset: true, live: ChatLive(state: "idle", tally: Tally(steps: 3, edits: 1)), meta: meta(cli: "claude", model: "haiku")))
      s.logs["chat:4"] = idle
      var busy = LiveLog()
      busy.apply(ChatUpdate(session: "chat:3", items: [
        LiveItem(k: "u1", role: "user", text: "[Code mode · Browser panel open]\n\nAudit the /v2 routes for missing auth checks"),
        LiveItem(k: "t1", role: "tool", text: "Bash · cd ~/code/atlas-api && rg -n \"fn handler\" src/routes --glob '!**/tests/**' | sort -u | head -n 200", tool: "Bash", ok: true),
        LiveItem(k: "t2", role: "tool", text: "Read · src/routes/search.rs", tool: "Read", ok: true),
        LiveItem(k: "t3", role: "tool", text: "Read · src/routes/users.rs", tool: "Read", ok: true),
        LiveItem(k: "t4", role: "tool", text: "Bash · cargo test -p api auth", tool: "Bash", ok: false),
        LiveItem(k: "a1", role: "assistant", text: "Two routes skip the check. I'm confirming both in the running app before I change anything."),
        LiveItem(k: "g1", role: "agent", text: "Find every /v2 route", tool: "Task", steps: 7),
        LiveItem(k: "t5", role: "tool", text: "Bash · curl -s localhost:8080/v2/users/1", tool: "Bash"),
      ], reset: true, live: ChatLive(state: "working", text: "The limiter is in and its tests pass. Now reading the budgets from config so they", step: "Bash · cargo test -p api auth -- --nocapture", agents: [LiveAgent(id: "g1", label: "Find every /v2 route", steps: 7, done: true), LiveAgent(id: "g2", label: "Read the config loader", steps: 4, step: "Read · src/config.rs")], tally: Tally(steps: 6, edits: 0, since: now - 64_000), devices: ["browser"], notes: [LiveNote(id: "n-demo", text: "Keep the old limit for the /health route", state: "queued")]), meta: meta(cli: "codex", model: "gpt-5-codex", mode: "on-request", label: "Work on its own, ask when it needs to")))
      s.logs["chat:3"] = busy
      var pics = LiveLog()
      pics.apply(ChatUpdate(session: "chat:7", items: [
        LiveItem(k: "u1", role: "user", text: "Check the checkout on phone and desktop, and show me."),
        LiveItem(k: "t1", role: "tool", text: "browser_screenshot", tool: "mcp__coool-device__browser_screenshot", ok: true, images: [ImageRef(key: "demo-wide", name: "checkout.png")], caption: "The checkout at 1440 px"),
        LiveItem(k: "a1", role: "assistant", text: "Desktop is fine. On the phone the total slips under the button; before and after the fix:"),
        LiveItem(k: "t2", role: "tool", text: "device", tool: "mcp__coool-device__device", ok: true, images: [ImageRef(key: "demo-tall", caption: "Before"), ImageRef(key: "demo-tall2", caption: "After")]),
        LiveItem(k: "a2", role: "assistant", text: "Fixed in `Checkout.tsx`. The last picture is the simulator now.", images: [ImageRef(key: "demo-tall2", caption: "iPhone, after the fix")]),
        LiveItem(k: "t3", role: "tool", text: "mac_screenshot", tool: "mcp__coool-device__mac_screenshot", ok: true, images: [ImageRef(key: "demo-missing"), ImageRef(key: "demo-loading")]),
        LiveItem(k: "t4", role: "tool", text: "show", tool: "mcp__coool-device__show", ok: true, images: [ImageRef(key: "demo-movie", name: "checkout.mov", video: true)], caption: "Paying with a saved card, start to finish"),
        LiveItem(k: "t5", role: "tool", text: "show", tool: "mcp__coool-device__show", ok: true, images: [ImageRef(key: "demo-changed", name: "report.png")], caption: "The report before the last run"),
        LiveItem(k: "t6", role: "tool", text: "show", tool: "mcp__coool-device__show", ok: true, caption: "receipt.pdf: the printed receipt"),
        LiveItem(k: "a3", role: "assistant", text: "Paying works on both now."),
        LiveItem(k: "t7", role: "tool", text: "browser_screenshot", tool: "mcp__coool-device__browser_screenshot", ok: true, images: [ImageRef(key: "demo-shot")], shot: true),
      ], reset: true, live: ChatLive(state: "idle", tally: Tally(steps: 9, edits: 1)), meta: meta(cli: "claude", model: "opus", mode: "bypassPermissions", label: "Bypass permissions")))
      s.logs["chat:7"] = pics
      s.images["demo-wide"] = screen(CGSize(width: 1024, height: 640), "Checkout")
      s.images["demo-tall"] = screen(CGSize(width: 472, height: 1024), "Before")
      s.images["demo-tall2"] = screen(CGSize(width: 472, height: 1024), "After")
      s.images["demo-movie"] = screen(CGSize(width: 1024, height: 640), "Pay")
      s.images["demo-shot"] = screen(CGSize(width: 1024, height: 640), "Thank you")
      s.imageFailed = ["demo-missing", "demo-changed"]
      s.imageWhy = ["demo-changed": "that picture has changed since it was shown"]
      s.logs["chat:8"] = long(now)
      s.images["demo-sketch"] = sketch()
      s.frames["chat:3|browser"] = (frame(), 12, Date().addingTimeInterval(-1))
      s.recents = [
        .init(text: "Run the search benchmarks and tell me what got slower", project: "a", projectName: "atlas-api", cli: .claude, model: "sonnet", mode: "default", at: now / 1000 - 3600),
        .init(text: "Write the release notes for 2.4 from the merged PRs", project: "b", projectName: "invoices", cli: .claude, model: "haiku", mode: "plan", at: now / 1000 - 86_400),
      ]
    }

    /// A long conversation with everything a reply can hold: headings, a table, code, lists, a quote, links.
    static func long(_ now: Double) -> LiveLog {
      var items: [LiveItem] = []
      for i in 0..<30 {
        items.append(LiveItem(k: "u\(i)", role: "user", text: "Question \(i + 1): what changed in the upload client?"))
        items.append(LiveItem(k: "t\(i)", role: "tool", text: "Read · src/upload/client.ts", tool: "Read", ok: true))
        items.append(LiveItem(k: "a\(i)", role: "assistant", text: "Step \(i + 1) retries with backoff now, and each attempt is logged with its status."))
      }
      items.append(LiveItem(k: "ul", role: "user", text: "Compare the plans and show me the policy."))
      items.append(LiveItem(k: "al", role: "assistant", text: """
      ## Limits by plan

      The budget is per API key, see [the docs](https://example.com/limits) or https://example.com/faq.

      | Plan | Requests a minute | Burst | Notes |
      |---|---:|---:|---|
      | Free | 60 | 10 | One key per project |
      | Pro | 600 | 100 | Shared across `v1` and `v2` |
      | Enterprise | Custom | Custom | Agreed in the contract, reviewed each quarter |

      ```swift
      struct RetryPolicy {
        let tries = 5
        // Doubles each time, with jitter.
        func delay(_ n: Int) -> Duration { .milliseconds(200 << n) }
      }
      ```

      1. **Retry** on 5xx and 429
         - honour `Retry-After`
      2. Give up on any other 4xx

      > A refused request never counts against the budget.
      """))
      var l = LiveLog()
      l.apply(ChatUpdate(session: "chat:8", items: items, reset: true, live: ChatLive(state: "idle", tally: Tally(steps: 30)), meta: meta(cli: "claude", model: "opus")))
      return l
    }

    /// An invented app screen, wide or tall.
    static func screen(_ size: CGSize, _ title: String) -> UIImage {
      let f = UIGraphicsImageRendererFormat.default()
      f.scale = 1
      return UIGraphicsImageRenderer(size: size, format: f).image { c in
        UIColor(white: 0.97, alpha: 1).setFill()
        c.fill(CGRect(origin: .zero, size: size))
        (title as NSString).draw(at: CGPoint(x: 40, y: 60), withAttributes: [.font: UIFont.systemFont(ofSize: 52, weight: .bold), .foregroundColor: UIColor.black])
        UIColor(white: 0.88, alpha: 1).setFill()
        for i in 0..<3 { c.fill(CGRect(x: 40, y: 160 + CGFloat(i) * 110, width: size.width - 80, height: 84)) }
        UIColor(red: 0.04, green: 0.52, blue: 1, alpha: 1).setFill()
        c.fill(CGRect(x: 40, y: size.height - 130, width: size.width - 80, height: 84))
      }
    }

    static func meta(cli: String, model: String, mode: String = "default", label: String = "Ask before edits") -> ChatMeta {
      ChatMeta(cli: cli, model: model, models: [.init(id: "opus", label: "Opus"), .init(id: "claude-sonnet", label: "Sonnet"), .init(id: "haiku", label: "Haiku")], mode: mode, modeLabel: label, context: 84_000, window: 200_000, commands: [
        .init(name: "review", description: "Review the current changes", kind: "command"), .init(name: "compact", description: "Summarize the conversation to free context", hint: "[instructions]", kind: "command"),
        .init(name: "context", description: "Context used, as a ring", kind: "app"), .init(name: "model", description: "Switch the model", kind: "app"),
        .init(name: "release-notes", description: "Draft release notes from the merged PRs", kind: "skill"), .init(name: "resume", description: "Pick up a past conversation", kind: "terminal"),
        .init(name: "init", description: "Write a CLAUDE.md for this project", kind: "command"), .init(name: "security-review", description: "Look for security problems in the diff", kind: "skill"),
      ])
    }

    /// An invented whiteboard sketch for the chat's image.
    static func sketch() -> UIImage {
      let size = CGSize(width: 600, height: 420)
      return UIGraphicsImageRenderer(size: size).image { c in
        UIColor(white: 0.96, alpha: 1).setFill()
        c.fill(CGRect(origin: .zero, size: size))
        UIColor(white: 0.25, alpha: 1).setStroke()
        let p = UIBezierPath()
        p.lineWidth = 5
        for (x, y) in [(80.0, 300.0), (200.0, 160.0), (320.0, 230.0), (520.0, 90.0)] { if p.isEmpty { p.move(to: CGPoint(x: x, y: y)) } else { p.addLine(to: CGPoint(x: x, y: y)) } }
        p.stroke()
        UIColor(red: 0.04, green: 0.52, blue: 1, alpha: 1).setFill()
        c.cgContext.fill(CGRect(x: 60, y: 340, width: 480, height: 14))
        ("60 / min" as NSString).draw(at: CGPoint(x: 70, y: 40), withAttributes: [.font: UIFont.systemFont(ofSize: 40, weight: .bold), .foregroundColor: UIColor(white: 0.2, alpha: 1)])
      }
    }

    /// An invented page in the Browser panel.
    static func frame() -> UIImage {
      let size = CGSize(width: 420, height: 300)
      return UIGraphicsImageRenderer(size: size).image { c in
        UIColor.white.setFill()
        c.fill(CGRect(origin: .zero, size: size))
        UIColor(white: 0.93, alpha: 1).setFill()
        c.fill(CGRect(x: 0, y: 0, width: 420, height: 34))
        ("localhost:8080/v2/search?q=lamp" as NSString).draw(at: CGPoint(x: 12, y: 9), withAttributes: [.font: UIFont.systemFont(ofSize: 12), .foregroundColor: UIColor.darkGray])
        ("429 Too Many Requests" as NSString).draw(at: CGPoint(x: 20, y: 70), withAttributes: [.font: UIFont.systemFont(ofSize: 26, weight: .bold), .foregroundColor: UIColor.black])
        ("Retry-After: 12" as NSString).draw(at: CGPoint(x: 20, y: 112), withAttributes: [.font: UIFont.monospacedSystemFont(ofSize: 15, weight: .regular), .foregroundColor: UIColor.darkGray])
        UIColor(red: 0.04, green: 0.52, blue: 1, alpha: 1).setFill()
        c.cgContext.fillEllipse(in: CGRect(x: 300, y: 200, width: 16, height: 16))
      }
    }
  }
#endif
