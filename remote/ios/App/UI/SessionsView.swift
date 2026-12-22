// Home: a list, the urgent first. What needs you, then what works, then your chats (a finished one you haven't opened
// is bold, as an unread message), then sessions that ended. Projects (what changed, files two chats edit, commits) and
// plan usage are at the end: looked up, not watched. One line a chat's title, one what it does; the bar says how the
// Mac is, and a strip under it appears only when it can't be reached.

import RemoteProtocol
import SwiftUI

enum Route: Hashable {
  case session(String)
  case need(String)
  case device(String, String)
  case project(String)
  /// Not a place: starts a chat in this project.
  case new(String?)
}

struct SessionsView: View {
  @Environment(RemoteStore.self) private var store
  @State private var path: [Route] = {
    #if DEBUG
      // Screenshots: open a chat straight away (`--open chat:4`).
      if let id = Demo.arg("--open") { return [.session(id)] }
    #endif
    return []
  }()
  @State private var fresh: Fresh?
  @State private var settings = false
  @State private var project: String?
  @State private var query = ""
  @State private var error: String?
  @State private var moreChats = false
  /// (A drawer that hides on scroll opens half shut, its words gone, when the text is larger than usual.)
  @Environment(\.dynamicTypeSize) private var textSize
  @State private var moreEnded = false

  struct Fresh: Identifiable { let id = UUID(); let project: String? }

  var body: some View {
    NavigationStack(path: $path) {
      VStack(spacing: 0) {
        Divider().overlay(Theme.border)
        LinkNote()
        list
      }
      .background(Theme.bg)
      .flatBar()
      .searchable(text: $query, placement: .navigationBarDrawer(displayMode: textSize > .large ? .always : .automatic), prompt: "Search chats")
      .navigationTitle("coool")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar {
        ToolbarItem(placement: .topBarLeading) {
          Button { settings = true } label: { Image(systemName: "gearshape") }
            .accessibilityLabel("Settings").accessibilityIdentifier("toolbar.settings")
        }
        ToolbarItem(placement: .principal) { MacStatus() }
        if projectNames.count > 1 {
          ToolbarItem(placement: .topBarTrailing) {
            Menu {
              Picker("Project", selection: $project) {
                Text("All projects").tag(String?.none)
                ForEach(projectNames, id: \.self) { p in Text(p).tag(String?.some(p)) }
              }
            } label: {
              Image(systemName: project == nil ? "line.3.horizontal.decrease" : "line.3.horizontal.decrease.circle.fill")
            }
            .accessibilityLabel("Project")
            .accessibilityIdentifier("filter.project")
          }
        }
        ToolbarItem(placement: .topBarTrailing) {
          Button { fresh = Fresh(project: project) } label: { Image(systemName: "square.and.pencil") }
            .accessibilityLabel("New chat").accessibilityIdentifier("toolbar.new")
        }
      }
      .navigationDestination(for: Route.self) { r in
        switch r {
        case .session(let id): ChatView(sessionId: id).id(id)
        case .need(let id):
          NeedView(needId: id) { session in
            // After an answer, go to the chat it came from.
            path = [.session(session)]
          }
        case .device(let s, let d): DeviceView(sessionId: s, device: d)
        case .project(let name): ProjectPage(name: name)
        case .new: Color.clear
        }
      }
      .onChange(of: path) { _, p in
        if case .new(let name) = p.last {
          path.removeLast()
          fresh = Fresh(project: name)
        }
      }
      // A tapped notification.
      .onChange(of: store.goTo, initial: true) { _, g in
        guard let g else { return }
        store.goTo = nil
        settings = false
        fresh = nil
        let to: [Route] = g.session.map { [.session($0)] } ?? []
        if path != to { path = to }
      }
      .sheet(item: $fresh) { f in
        NewChatView(preset: f.project) { session in
          fresh = nil
          path = [.session(session)]
        }
      }
      .sheet(isPresented: $settings) { SettingsView() }
    }
  }

  // ---------------------------------------------------------------- the list

  private var list: some View {
    let all = visible
    let asking = Set(store.needs.map(\.session))
    let needs = store.needs.filter { n in all.contains { $0.id == n.session } || (project == nil && query.isEmpty) }
    // Waiting for the person, though the request itself hasn't come (answered from here, or asked in a terminal).
    let waiting = all.filter { $0.state == "waiting" && !asking.contains($0.id) }
    let working = all.filter { $0.state == "working" && !asking.contains($0.id) }.sorted { ($0.turnStarted ?? $0.lastActivity) > ($1.turnStarted ?? $1.lastActivity) }
    let idle = all.filter { $0.state == "idle" && !asking.contains($0.id) }.sorted { $0.lastActivity > $1.lastActivity }
    let ended = all.filter { $0.state == "ended" && !asking.contains($0.id) }.sorted { $0.lastActivity > $1.lastActivity }
    let plain = project == nil && query.isEmpty
    return ScrollViewReader { proxy in
      List {
        Group {
          if let error { ErrorLine(text: error) { self.error = nil }.padding(.vertical, 6).listRowSeparator(.hidden) }
          if let p = project { filterChip(p) }
          if !needs.isEmpty || !waiting.isEmpty {
            title("Needs you · \(needs.count)") {
              if !store.unseen.isEmpty {
                Text("\(store.unseen.count) new").font(.footnote.weight(.medium)).foregroundStyle(Theme.working).accessibilityIdentifier("needs.badge")
              }
            }
            ForEach(needs) { n in
              link(.need(n.id)) { NeedRow(need: n, title: store.session(n.session)?.title, project: store.session(n.session)?.project, unseen: store.unseen.contains(n.id)) }
                .accessibilityIdentifier("need|\(n.id)|\(n.session)|\(n.tool)")
            }
            ForEach(waiting) { row($0) }
          }
          if !working.isEmpty {
            title("Working") {}
            ForEach(working) { row($0) }
          }
          if !idle.isEmpty {
            title("Chats") {}
            ForEach(moreChats || !query.isEmpty ? idle : Array(idle.prefix(12))) { row($0) }
            if idle.count > 12, !moreChats, query.isEmpty { more("Show \(idle.count - 12) more chats", "more.chats") { moreChats = true } }
          }
          if !ended.isEmpty {
            title("Ended") {}
            ForEach(moreEnded || !query.isEmpty ? ended : Array(ended.prefix(4))) { row($0) }
            if ended.count > 4, !moreEnded, query.isEmpty { more("Show \(ended.count - 4) more", "more.ended") { moreEnded = true } }
          }
          if all.isEmpty && needs.isEmpty { empty.listRowSeparator(.hidden) }
          if plain, let ps = store.overview?.projects, !ps.isEmpty {
            title("Projects") {}
            ForEach(ps) { p in
              link(.project(p.name)) { ProjectRow(view: p) }.accessibilityIdentifier("project|\(p.name)")
            }
          }
          if plain, let u = store.overview?.usage, !u.isEmpty {
            title("Usage") {}.accessibilityIdentifier("home.usage")
            UsageRows(usage: u)
          }
        }
        .listRowBackground(Theme.bg)
        .listRowSeparatorTint(Theme.border)
        .listRowInsets(EdgeInsets(top: 0, leading: 16, bottom: 0, trailing: 16))
      }
      .listStyle(.plain)
      .environment(\.defaultMinListRowHeight, 1)
      .scrollContentBackground(.hidden)
      .refreshable {
        await store.connect()
        await store.refresh()
      }
      .accessibilityIdentifier("home.list")
    }
  }

  private func title<T: View>(_ t: String, @ViewBuilder _ trailing: () -> T) -> some View {
    HStack(alignment: .firstTextBaseline) {
      Text(t).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.dim).accessibilityAddTraits(.isHeader)
      Spacer()
      trailing()
    }
    .padding(.top, 20).padding(.bottom, 6)
    .listRowSeparator(.hidden)
  }

  /// A row that opens something, without the list's own chevron (a chat's row ends in its time).
  private func link<V: View>(_ r: Route, @ViewBuilder _ label: () -> V) -> some View {
    Button { path.append(r) } label: { label().padding(.vertical, 11).frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle()) }
      .buttonStyle(PressStyle())
  }

  private func row(_ s: SessionInfo) -> some View {
    link(.session(s.id)) { ChatRow(session: s, status: store.status(of: s), unread: store.unread(s)) }
      .accessibilityIdentifier("session|\(s.id)|\(s.project)")
      .swipeActions(edge: .trailing, allowsFullSwipe: false) { if s.state == "working", s.chat { stop(s) } }
      .contextMenu {
        if s.state == "working", s.chat { stop(s) }
        Button { UIPasteboard.general.string = s.title } label: { Label("Copy title", systemImage: "square.on.square") }
        Button { fresh = Fresh(project: s.project) } label: { Label("New chat in \(s.project)", systemImage: "square.and.pencil") }
      }
  }

  private func stop(_ s: SessionInfo) -> some View {
    Button(role: .destructive) {
      Task { if let e = await store.stop(s.id) { withAnimation(Theme.settle) { error = "\(s.title): \(e)" } } }
    } label: { Label("Stop", systemImage: "stop.fill") }
      .accessibilityIdentifier("row.stop")
  }

  private func more(_ t: String, _ id: String, _ go: @escaping () -> Void) -> some View {
    Button { withAnimation(Theme.settle) { go() } } label: {
      Text(t).font(.subheadline.weight(.medium)).foregroundStyle(Theme.dim).frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).contentShape(Rectangle())
    }
    .buttonStyle(PressStyle()).accessibilityIdentifier(id)
  }

  private func filterChip(_ p: String) -> some View {
    Button {
      UISelectionFeedbackGenerator().selectionChanged()
      withAnimation(Theme.settle) { project = nil }
    } label: {
      HStack(spacing: 6) {
        Text(p).lineLimit(1)
        Image(systemName: "xmark").font(.caption2.weight(.bold))
      }
      .font(.subheadline.weight(.medium))
      .padding(.horizontal, 12).frame(minHeight: 36)
      .foregroundStyle(Theme.onPrimary)
      .background(Theme.primary, in: Capsule())
    }
    .buttonStyle(PressStyle())
    .padding(.top, 10)
    .listRowSeparator(.hidden)
    .accessibilityLabel("Only \(p). Show all projects")
    .accessibilityIdentifier("filter.project.clear")
  }

  @ViewBuilder private var empty: some View {
    if !query.isEmpty {
      EmptyState(icon: "magnifyingglass", title: "Nothing called “\(query)”", hint: "Search looks at chat titles and project names.")
    } else if project != nil {
      EmptyState(icon: "folder", title: "No chats in this project", hint: "") {
        Button("Show all projects") { project = nil }.buttonStyle(SecondaryButtonStyle()).frame(maxWidth: 240)
      }
    } else if store.live {
      EmptyState(icon: "bubble.left.and.bubble.right", title: "No chats yet", hint: "Start one here and your Mac runs it, or start one on your Mac.") {
        Button("Start a chat") { fresh = Fresh(project: nil) }.buttonStyle(PrimaryButtonStyle()).frame(maxWidth: 240)
          .accessibilityIdentifier("empty.new")
      }
    } else {
      // The list's shape while the Mac's first answer is on its way.
      VStack(alignment: .leading, spacing: 26) {
        ForEach(0..<5, id: \.self) { i in
          VStack(alignment: .leading, spacing: 9) {
            Capsule().fill(Theme.raised).frame(width: [220, 180, 250, 200, 160][i], height: 13)
            Capsule().fill(Theme.raised).frame(width: 120, height: 10)
          }
        }
        Text("Reaching your Mac").font(.footnote).foregroundStyle(Theme.dim)
      }
      .padding(.top, 24)
      .accessibilityElement(children: .ignore).accessibilityLabel("Reaching your Mac").accessibilityIdentifier("home.loading")
    }
  }

  private var visible: [SessionInfo] {
    store.sessions.values.filter { s in
      (project == nil || s.project == project)
        && (query.isEmpty || s.title.localizedCaseInsensitiveContains(query) || s.project.localizedCaseInsensitiveContains(query))
    }
  }

  private var projectNames: [String] { Array(Set(store.sessions.values.map(\.project))).sorted() }
}

/// The bar's middle: the app, and how the Mac is.
struct MacStatus: View {
  @Environment(RemoteStore.self) private var store

  var body: some View {
    TimelineView(.periodic(from: .now, by: 15)) { ctx in
      let online = store.macOnline(now: ctx.date) && store.phoneOnline
      VStack(spacing: 1) {
        Text("coool").font(.headline).foregroundStyle(Theme.text)
        HStack(spacing: 4) {
          Circle().fill(online && store.live ? Theme.done : Theme.faint).frame(width: 6, height: 6)
          Text(words(online)).font(.caption).foregroundStyle(Theme.dim)
        }
      }
      .dynamicTypeSize(...DynamicTypeSize.accessibility1)
      .accessibilityElement(children: .combine)
      .accessibilityIdentifier("mac.status")
      .accessibilityValue(online ? "online" : "offline")
    }
  }

  private func words(_ online: Bool) -> String {
    if !store.phoneOnline { return "No internet" }
    if !store.live { return store.connError == nil ? "Connecting" : "Not connected" }
    return online ? "Mac online" : "Mac offline"
  }
}

/// A press that answers the finger: a slight dip, no flash.
struct PressStyle: ButtonStyle {
  func makeBody(configuration: Configuration) -> some View {
    configuration.label
      .scaleEffect(configuration.isPressed ? 0.985 : 1)
      .opacity(configuration.isPressed ? 0.85 : 1)
      .animation(.easeOut(duration: 0.12), value: configuration.isPressed)
  }
}

/// A chat in the list: its title, and under it the project and what it does now, or that it is done.
struct ChatRow: View {
  let session: SessionInfo
  let status: Status
  var unread = false

  var body: some View {
    HStack(alignment: .top, spacing: 10) {
      Group {
        if status == .working { Pulse(color: Theme.working, size: 7) } else {
          Circle().fill(unread ? Theme.done : status == .needsYou ? Theme.needs : .clear).frame(width: 9, height: 9)
        }
      }
      .frame(width: 22, height: 22)
      VStack(alignment: .leading, spacing: 3) {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
          Text(session.title.isEmpty ? "Untitled" : session.title)
            .font(unread ? .body.weight(.semibold) : .body).foregroundStyle(session.state == "ended" ? Theme.dim : Theme.text)
            .lineLimit(2).multilineTextAlignment(.leading)
          Spacer(minLength: 0)
          if status == .working, let t = session.turnStarted {
            Elapsed(since: t, font: .footnote.monospacedDigit(), color: Theme.dim)
          } else if session.lastActivity > 0 {
            Text(when(session.lastActivity)).font(.footnote).foregroundStyle(Theme.faint).fixedSize()
          }
        }
        if status == .working {
          Ticker(text: step, font: .subheadline).accessibilityIdentifier("session.step")
        }
        HStack(spacing: 5) {
          ProviderMark(provider: session.cli.provider, size: 11)
          Text(line).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
        }
      }
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(session.title), \(unread ? "finished, not opened yet" : status.label), \(status == .working ? step + ", " : "")\(session.project), \(session.cli.label)")
    .accessibilityAddTraits(.isButton)
  }

  private var step: String {
    guard let s = session.step, !s.isEmpty else { return "Working" }
    let (tool, target) = StepWords.split(s)
    return StepWords.phrase(tool: tool, target: target, running: true)
  }

  private var line: String {
    var p = [session.project]
    if let n = session.agents, n > 0, status == .working { p.append("\(n) agent\(n == 1 ? "" : "s")") }
    if unread { p.append("Finished") }
    if status == .needsYou { p.append("Waiting for you") }
    if !session.chat { p.append("Not in coool") }
    return p.joined(separator: " · ")
  }
}

/// "now", "5m", "3h", "Tue", "12 Dec": a list's times, short.
func when(_ ms: Double, _ now: Date = Date()) -> String {
  let d = Date(timeIntervalSince1970: ms / 1000), s = now.timeIntervalSince(d)
  if s < 60 { return "now" }
  if s < 3600 { return "\(Int(s / 60))m" }
  if s < 86_400 { return "\(Int(s / 3600))h" }
  if s < 6 * 86_400 { return d.formatted(.dateTime.weekday(.abbreviated)) }
  return d.formatted(.dateTime.day().month(.abbreviated))
}

struct ProjectRow: View {
  let view: Overview.ProjectView
  var body: some View {
    let clash = view.overlaps?.count ?? 0
    HStack(spacing: 10) {
      Image(systemName: clash > 0 ? "exclamationmark.triangle.fill" : "folder").font(.footnote).foregroundStyle(clash > 0 ? Theme.needsText : Theme.faint).iconSlot(22)
      VStack(alignment: .leading, spacing: 3) {
        Text(view.name).font(.body).foregroundStyle(Theme.text).lineLimit(1)
        Text(line(clash)).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
      }
      Spacer(minLength: 0)
      Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint)
    }
    .accessibilityElement(children: .combine)
  }

  private func line(_ clash: Int) -> String {
    if clash > 0 { return "Two chats edit the same file" }
    let c = view.changes?.count ?? 0
    return [view.branch, c > 0 ? "\(c) recent change\(c == 1 ? "" : "s")" : nil].compactMap { $0 }.joined(separator: " · ")
  }
}

/// A project: files two chats edit first, its chats, what changed, and the last commits.
struct ProjectPage: View {
  let name: String
  @Environment(RemoteStore.self) private var store

  var body: some View {
    let v = store.overview?.projects.first { $0.name == name }
    let chats = store.sessions.values.filter { $0.project == name && $0.state != "ended" }.sorted { $0.lastActivity > $1.lastActivity }
    // The commits have their own list.
    let changes = (v?.changes ?? []).filter { $0.kind != "commit" || v?.commits?.isEmpty != false }
    List {
      Group {
        ForEach(v?.overlaps ?? [], id: \.self) { x in
          VStack(alignment: .leading, spacing: 4) {
            Label("Two chats edit the same file", systemImage: "exclamationmark.triangle.fill").font(.subheadline.weight(.semibold)).foregroundStyle(Theme.needsText)
            Text(x.file).font(.footnote.monospaced()).foregroundStyle(Theme.text)
            if let t = x.titles, !t.isEmpty { Text(t.joined(separator: "\n")).font(.footnote).foregroundStyle(Theme.dim) }
          }
          .padding(.vertical, 6)
          .accessibilityElement(children: .combine).accessibilityIdentifier("overlap|\(x.file)")
        }
        if !chats.isEmpty {
          Section("Chats") {
            ForEach(chats) { s in
              NavigationLink(value: Route.session(s.id)) { ChatRow(session: s, status: store.status(of: s), unread: store.unread(s)) }
                .accessibilityIdentifier("session|\(s.id)|\(s.project)")
            }
          }
        }
        if !changes.isEmpty {
          Section("Changes") { ForEach(changes, id: \.self) { ChangeRow(change: $0) } }
        }
        if let cm = v?.commits, !cm.isEmpty {
          Section("Commits") {
            ForEach(cm, id: \.self) { c in
              VStack(alignment: .leading, spacing: 2) {
                Text(c.subject).font(.subheadline).foregroundStyle(Theme.text)
                Text("\(c.short) · \(ago(Int64(c.ts)))\(c.files.map { " · \($0) file\($0 == 1 ? "" : "s")" } ?? "")").font(.caption).foregroundStyle(Theme.faint)
              }
              .accessibilityElement(children: .combine)
            }
          }
        }
      }
      .listRowBackground(Theme.card)
      if chats.isEmpty, changes.isEmpty, v?.commits?.isEmpty != false {
        EmptyState(icon: "folder", title: "Nothing recent here", hint: "Changes and commits show as your agents work.") {
          NavigationLink(value: Route.new(name)) { Text("Start a chat here") }.buttonStyle(SecondaryButtonStyle())
        }
        .listRowBackground(Color.clear)
      }
    }
    .scrollContentBackground(.hidden)
    .background(Theme.bg)
    .flatBar()
    .navigationTitle(name)
    .navigationBarTitleDisplayMode(.inline)
    .toolbar {
      ToolbarItem(placement: .principal) {
        VStack(spacing: 1) {
          Text(name).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.text).lineLimit(1)
          if let b = v?.branch { Label(b, systemImage: "arrow.triangle.branch").labelStyle(TightLabel()).font(.caption).foregroundStyle(Theme.dim).lineLimit(1) }
        }
      }
    }
    .accessibilityIdentifier("project.page")
  }
}

struct ChangeRow: View {
  let change: Overview.Change
  var body: some View {
    HStack(spacing: 10) {
      Image(systemName: ToolLook.change(change.kind)).font(.footnote).foregroundStyle(Theme.dim).iconSlot(18)
      (Text(change.action).foregroundStyle(Theme.dim) + Text(" ") + Text(change.object).font(Theme.mono).foregroundStyle(Theme.text))
        .font(.footnote).lineLimit(2)
      if let t = change.times, t > 1 { Text("×\(t)").font(.caption.monospacedDigit()).foregroundStyle(Theme.faint) }
      Spacer(minLength: 4)
      Text(when(change.ts)).font(.caption).foregroundStyle(Theme.faint)
    }
    .accessibilityElement(children: .combine)
  }
}

struct NeedRow: View {
  let need: Need
  let title: String?
  var project: String? = nil
  var unseen = false

  var body: some View {
    let line = need.line
    let context = [project, title.flatMap { $0.isEmpty || $0 == line ? nil : $0 }].compactMap { $0 }.joined(separator: " · ")
    HStack(alignment: .top, spacing: 10) {
      Image(systemName: need.icon)
        .font(.subheadline.weight(.medium)).foregroundStyle(Theme.needsText)
        .iconSlot(22).frame(height: 22)
        .overlay(alignment: .topTrailing) {
          if unseen { Circle().fill(Theme.working).frame(width: 8, height: 8).offset(x: 3, y: -2) }
        }
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 3) {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
          Text(need.headline).font(.body.weight(.semibold)).foregroundStyle(Theme.text)
          if need.risk != nil { Image(systemName: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(Theme.error) }
        }
        Text(line)
          .font(need.command != nil || need.diff != nil ? .footnote.monospaced() : .subheadline).foregroundStyle(Theme.dim)
          .lineLimit(2).multilineTextAlignment(.leading)
        if !context.isEmpty { Text(context).font(.footnote).foregroundStyle(Theme.faint).lineLimit(2).multilineTextAlignment(.leading) }
      }
      Spacer(minLength: 0)
      Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint).padding(.top, 5)
    }
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("Needs you: \(need.headline). \(line)\(need.risk.map { ". Risk: \($0)" } ?? ""). \(context)")
    .accessibilityAddTraits(.isButton)
  }
}

extension Need {
  var headline: String {
    if let w = what, !w.isEmpty { return w }
    switch kind {
    case "question": return "A question for you"
    case "plan": return "Approve a plan"
    default:
      if diff != nil { return tool == "Write" ? "Create a file" : "Edit a file" }
      return tool == "Bash" ? "Run a command" : "Use \(tool)"
    }
  }
  var line: String {
    if let c = command { return c }
    if kind == "question" { return questions.first?.question ?? summary }
    if kind == "plan", let p = plan { return p.split(separator: "\n").first { !$0.trimmingCharacters(in: .whitespaces).isEmpty }.map { String($0).trimmingCharacters(in: CharacterSet(charactersIn: "# ")) } ?? summary }
    if let d = diff { return d.path }
    return summary
  }
  var icon: String {
    switch kind {
    case "question": "questionmark.bubble"
    case "plan": "list.bullet.clipboard"
    default: diff != nil ? "pencil.line" : tool == "Bash" ? "apple.terminal" : "hand.raised"
    }
  }
}
