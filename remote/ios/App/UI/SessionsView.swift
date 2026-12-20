// Home: reads at a glance. The Mac's state; filters that also count (working, needs you, done); what needs you;
// plan usage, one meter per account; per project the sessions with the step each is on, files two sessions edit,
// and the Changes ledger and commits folded under one line; then earlier sessions. Mission control on the Mac is
// the model, in a phone's form: one column, the urgent first.

import RemoteProtocol
import SwiftUI

enum Route: Hashable {
  case session(String)
  case need(String)
  case device(String, String)
}

enum Filter: String, CaseIterable, Identifiable {
  case all, working, needs, done
  var id: String { rawValue }
  var label: String {
    switch self {
    case .all: "All"
    case .working: "Working"
    case .needs: "Needs you"
    case .done: "Done"
    }
  }
  func admits(_ s: Status) -> Bool {
    switch self {
    case .all: true
    case .working: s == .working
    case .needs: s == .needsYou
    case .done: s == .waiting || s == .done
    }
  }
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
  @State private var newChat = false
  @State private var settings = false
  @State private var filter: Filter = .all
  @State private var project: String?
  @State private var query = ""

  var body: some View {
    NavigationStack(path: $path) {
      ScrollView {
        VStack(alignment: .leading, spacing: 22) {
          VStack(alignment: .leading, spacing: 12) {
            MacStatusRow()
            if store.phase == .paired, !store.macOnline(), store.macLastSeen != nil {
              OfflineNote()
            }
            if store.sessions.values.contains(where: { $0.state != "ended" }) || filter != .all || project != nil {
              FilterBar(filter: $filter, project: $project)
            }
          }
          if !store.needs.isEmpty && (filter == .all || filter == .needs) { needs }
          if let u = store.overview?.usage, !u.isEmpty, filter == .all, project == nil, query.isEmpty { UsageCard(usage: u) }
          projectsList
          if !earlier.isEmpty && (filter == .all || filter == .done) { earlierList }
          if store.sessions.isEmpty && store.live {
            EmptyState(icon: "sparkles", title: "No sessions yet", hint: "Start a chat from here with the pencil above, or on your Mac.")
          } else if store.sessions.isEmpty {
            EmptyState(icon: "antenna.radiowaves.left.and.right", title: "Reaching your Mac", hint: "Sessions appear here as soon as your Mac answers.")
          }
        }
        .padding(.horizontal, 16)
        .padding(.bottom, 32)
        .animation(Theme.spring, value: filter)
        .animation(Theme.spring, value: project)
      }
      .background(Theme.bg)
      .refreshable { await store.refresh() }
      .searchable(text: $query, placement: .navigationBarDrawer(displayMode: .automatic), prompt: "Search sessions")
      .navigationTitle("coool")
      .toolbar {
        ToolbarItem(placement: .topBarLeading) {
          Button { settings = true } label: { Image(systemName: "gearshape") }
            .accessibilityLabel("Settings").accessibilityIdentifier("toolbar.settings")
        }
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
          Button { newChat = true } label: { Image(systemName: "square.and.pencil") }
            .accessibilityLabel("New chat").accessibilityIdentifier("toolbar.new")
        }
      }
      .navigationDestination(for: Route.self) { r in
        switch r {
        case .session(let id): ChatView(sessionId: id)
        case .need(let id):
          NeedView(needId: id) { session in
            // After an answer, go to the chat it came from.
            path = [.session(session)]
          }
        case .device(let s, let d): DeviceView(sessionId: s, device: d)
        }
      }
      .sheet(isPresented: $newChat) {
        NewChatView(seed: nil) { session in
          newChat = false
          path = [.session(session)]
        }
      }
      .sheet(isPresented: $settings) { SettingsView() }
    }
  }

  // ---------------------------------------------------------------- pieces

  private var visible: [SessionInfo] {
    store.sessions.values.filter { s in
      filter.admits(store.status(of: s))
        && (project == nil || s.project == project)
        && (query.isEmpty || s.title.localizedCaseInsensitiveContains(query) || s.project.localizedCaseInsensitiveContains(query))
    }
  }

  private var projectNames: [String] { Array(Set(store.sessions.values.map(\.project))).sorted() }

  private var earlier: [SessionInfo] { visible.filter { $0.state == "ended" }.sorted { $0.lastActivity > $1.lastActivity }.prefix(8).map { $0 } }

  private var needs: some View {
    VStack(alignment: .leading, spacing: 8) {
      SectionTitle(text: "Needs you") {
        if !store.unseen.isEmpty {
          Text("\(store.unseen.count) new")
            .font(.footnote.weight(.medium)).foregroundStyle(Theme.working)
            .accessibilityLabel("\(store.unseen.count) new")
            .accessibilityIdentifier("needs.badge")
        }
      }
      VStack(spacing: 0) {
        ForEach(Array(store.needs.enumerated()), id: \.element.id) { i, n in
          if i > 0 { Divider().overlay(Theme.border).padding(.leading, 50) }
          NavigationLink(value: Route.need(n.id)) {
            NeedRow(need: n, title: store.session(n.session)?.title, project: store.session(n.session)?.project, unseen: store.unseen.contains(n.id))
              .padding(.horizontal, 14).padding(.vertical, 12)
          }
          .buttonStyle(PressStyle())
          .accessibilityIdentifier("need|\(n.id)|\(n.session)|\(n.tool)")
          .transition(.move(edge: .top).combined(with: .opacity))
        }
      }
      .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    }
  }

  private var projectsList: some View {
    let live = visible.filter { $0.state != "ended" }
    let groups = Dictionary(grouping: live, by: \.project)
    let needing = Set(store.needs.map(\.session))
    func rank(_ p: String) -> Int {
      let ss = groups[p] ?? []
      if ss.contains(where: { needing.contains($0.id) || $0.state == "waiting" }) { return 0 }
      if ss.contains(where: { $0.state == "working" }) { return 1 }
      return 2
    }
    let order = groups.keys.sorted { a, b in (rank(a), a) < (rank(b), b) }
    return ForEach(order, id: \.self) { p in
      ProjectCard(name: p, sessions: (groups[p] ?? []).sorted { $0.lastActivity > $1.lastActivity }, view: store.overview?.projects.first { $0.name == p })
        .transition(.opacity)
    }
  }

  private var earlierList: some View {
    VStack(alignment: .leading, spacing: 8) {
      SectionTitle("Earlier")
      VStack(spacing: 0) {
        ForEach(Array(earlier.enumerated()), id: \.element.id) { i, s in
          if i > 0 { Divider().overlay(Theme.border).padding(.leading, 40) }
          NavigationLink(value: Route.session(s.id)) { SessionRow(session: s, status: store.status(of: s)).padding(.vertical, 12).padding(.horizontal, 14) }
            .buttonStyle(PressStyle())
            .accessibilityIdentifier("session|\(s.id)|\(s.project)")
        }
      }
      .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    }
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

/// What's going on, as filters that count: working, needs you, done (a tap filters the page, a second tap clears it),
/// and the project chosen in the toolbar, which a tap clears.
struct FilterBar: View {
  @Binding var filter: Filter
  @Binding var project: String?
  @Environment(RemoteStore.self) private var store

  var body: some View {
    let all = store.sessions.values.filter { $0.state != "ended" }
    let working = all.filter { store.status(of: $0) == .working }.count
    let needs = Set(store.needs.map(\.session)).union(all.filter { $0.state == "waiting" }.map(\.id)).count
    let done = all.filter { store.status(of: $0) == .waiting }.count
    ScrollView(.horizontal, showsIndicators: false) {
      HStack(spacing: 8) {
        chip(.working, working, Theme.working)
        chip(.needs, needs, Theme.needs)
        chip(.done, done, Theme.done)
        if let p = project {
          Button {
            UISelectionFeedbackGenerator().selectionChanged()
            project = nil
          } label: {
            HStack(spacing: 6) {
              Image(systemName: "folder.fill").imageScale(.small)
              Text(p).lineLimit(1)
              Image(systemName: "xmark").font(.caption2.weight(.bold))
            }
            .font(.subheadline.weight(.medium))
            .padding(.horizontal, 12).frame(minHeight: 34)
            .foregroundStyle(Theme.onPrimary)
            .background(Theme.primary, in: Capsule())
          }
          .buttonStyle(PressStyle())
          .accessibilityLabel("Project \(p), clear")
          .accessibilityIdentifier("filter.project.clear")
        }
      }
      .padding(.horizontal, 1)
    }
    .scrollClipDisabled()
    .accessibilityElement(children: .contain)
    .accessibilityIdentifier("home.pulse")
  }

  private func chip(_ f: Filter, _ n: Int, _ c: Color) -> some View {
    let on = filter == f
    return Button {
      UISelectionFeedbackGenerator().selectionChanged()
      filter = on ? .all : f
    } label: {
      HStack(spacing: 7) {
        if f == .working && n > 0 && !on { Pulse(color: c, size: 6).frame(width: 8, height: 8) } else {
          Circle().fill(on ? Theme.onPrimary : n > 0 ? c : Theme.faint.opacity(0.45)).frame(width: 7, height: 7)
        }
        Text("\(n)").monospacedDigit().contentTransition(.numericText())
        Text(f.label).foregroundStyle(on ? Theme.onPrimary : n > 0 ? Theme.text : Theme.faint)
      }
      .font(.subheadline.weight(.medium))
      .foregroundStyle(on ? Theme.onPrimary : Theme.text)
      .padding(.horizontal, 12).frame(minHeight: 34)
      .background(on ? Theme.primary : Theme.card, in: Capsule())
      .overlay(Capsule().strokeBorder(on ? .clear : Theme.border, lineWidth: 0.5))
      .animation(Theme.spring, value: n)
    }
    .buttonStyle(PressStyle())
    .accessibilityLabel("\(n) \(f.label)")
    .accessibilityAddTraits(on ? .isSelected : [])
    .accessibilityIdentifier("filter.\(f.rawValue)")
  }
}

/// One project: its live sessions with what each does now and files two sessions edit; the Changes ledger and the
/// commits fold under one "Activity" line.
struct ProjectCard: View {
  let name: String
  let sessions: [SessionInfo]
  let view: Overview.ProjectView?
  @Environment(RemoteStore.self) private var store
  @State private var activity = false

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      HStack(alignment: .firstTextBaseline, spacing: 8) {
        Text(name).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.dim).lineLimit(1)
        if let b = view?.branch {
          Label(b, systemImage: "arrow.triangle.branch").labelStyle(TightLabel()).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
        }
        Spacer(minLength: 0)
      }
      .padding(.horizontal, 4)
      .accessibilityElement(children: .combine)
      .accessibilityAddTraits(.isHeader)
      VStack(alignment: .leading, spacing: 0) {
        if let o = view?.overlaps, !o.isEmpty {
          ForEach(o, id: \.self) { x in
            HStack(alignment: .top, spacing: 8) {
              Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Theme.needs).imageScale(.small)
              VStack(alignment: .leading, spacing: 2) {
                Text("\(x.sessions.count) sessions edit ").font(.footnote).foregroundStyle(Theme.text) + Text(x.file).font(Theme.mono).foregroundStyle(Theme.text)
                if let t = x.titles, !t.isEmpty { Text(t.joined(separator: " · ")).font(.caption).foregroundStyle(Theme.faint).lineLimit(2) }
              }
            }
            .padding(10)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(Theme.needsSoft, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .padding(.horizontal, 12).padding(.top, 12)
            .accessibilityElement(children: .combine)
            .accessibilityIdentifier("overlap|\(x.file)")
          }
        }
        ForEach(Array(sessions.enumerated()), id: \.element.id) { i, s in
          if i > 0 { Divider().overlay(Theme.border).padding(.leading, 44) }
          NavigationLink(value: Route.session(s.id)) {
            LiveSessionRow(session: s, status: store.status(of: s), agents: view?.agents?.first { $0.session == s.id }?.agents ?? [])
              .padding(.vertical, 12).padding(.horizontal, 14)
          }
          .buttonStyle(PressStyle())
          .accessibilityIdentifier("session|\(s.id)|\(s.project)")
        }
        if let summary = activitySummary {
          Divider().overlay(Theme.border).padding(.leading, 14)
          Button {
            UISelectionFeedbackGenerator().selectionChanged()
            withAnimation(Theme.spring) { activity.toggle() }
          } label: {
            HStack(spacing: 8) {
              Text("Activity").foregroundStyle(Theme.text)
              Text(summary).foregroundStyle(Theme.faint).lineLimit(1)
              Spacer(minLength: 4)
              Image(systemName: "chevron.down").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint).rotationEffect(.degrees(activity ? 180 : 0))
            }
            .font(.subheadline)
            .padding(.horizontal, 14).frame(minHeight: 44)
            .contentShape(Rectangle())
          }
          .buttonStyle(PressStyle())
          .accessibilityValue(activity ? "Open" : "Closed")
          .accessibilityIdentifier("activity|\(name)")
          if activity { activityList.padding(.horizontal, 14).padding(.bottom, 12).transition(.opacity) }
        }
      }
      .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    }
  }

  /// The Changes ledger without its commits when the commit trail below shows them.
  private var ledger: [Overview.Change]? {
    guard let cs = view?.changes else { return nil }
    return view?.commits?.isEmpty == false ? cs.filter { $0.kind != "commit" } : cs
  }

  private var activitySummary: String? {
    let c = ledger?.count ?? 0, m = view?.commits?.count ?? 0
    let parts = [c > 0 ? "\(c) change\(c == 1 ? "" : "s")" : nil, m > 0 ? "\(m) commit\(m == 1 ? "" : "s")" : nil].compactMap { $0 }
    return parts.isEmpty ? nil : parts.joined(separator: " · ")
  }

  @ViewBuilder private var activityList: some View {
    VStack(alignment: .leading, spacing: 14) {
      if let cs = ledger, !cs.isEmpty {
        VStack(alignment: .leading, spacing: 8) {
          ForEach(cs.prefix(8), id: \.self) { c in ChangeRow(change: c) }
        }
        .accessibilityIdentifier("ledger|\(name)")
      }
      if let cm = view?.commits, !cm.isEmpty {
        VStack(alignment: .leading, spacing: 0) {
          ForEach(Array(cm.prefix(4).enumerated()), id: \.element) { i, c in
            HStack(alignment: .top, spacing: 10) {
              VStack(spacing: 0) {
                Circle().fill(i == 0 ? Theme.text : Theme.faint).frame(width: 7, height: 7).padding(.top, 5)
                if i < min(cm.count, 4) - 1 { Rectangle().fill(Theme.border).frame(width: 1.5).frame(maxHeight: .infinity) }
              }
              .frame(width: 18)
              VStack(alignment: .leading, spacing: 1) {
                Text(c.subject).font(.footnote).foregroundStyle(Theme.text).lineLimit(2)
                Text("\(c.short) · \(ago(Int64(c.ts)))").font(.caption2.monospaced()).foregroundStyle(Theme.faint)
              }
              .padding(.bottom, 8)
            }
          }
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("commits|\(name)")
      }
    }
  }
}

struct ChangeRow: View {
  let change: Overview.Change
  var body: some View {
    HStack(spacing: 10) {
      Image(systemName: ToolLook.change(change.kind)).font(.footnote).foregroundStyle(Theme.dim).frame(width: 18)
      (Text(change.action).foregroundStyle(Theme.dim) + Text(" ") + Text(change.object).font(Theme.mono).foregroundStyle(Theme.text))
        .font(.footnote).lineLimit(1).truncationMode(.middle)
      if let t = change.times, t > 1 { Text("×\(t)").font(.caption.monospacedDigit()).foregroundStyle(Theme.faint) }
      Spacer(minLength: 4)
      Text(ago(Int64(change.ts))).font(.caption2).foregroundStyle(Theme.faint)
    }
    .accessibilityElement(children: .combine)
  }
}

/// A live session: its state, the step it's on (ticking), sub-agents fanning out, the turn's clock.
struct LiveSessionRow: View {
  let session: SessionInfo
  let status: Status
  var agents: [Overview.AgentRow] = []

  var body: some View {
    HStack(alignment: .top, spacing: 12) {
      Group {
        if status == .working { Pulse(color: Theme.working, size: 7) } else { StatusDot(status: status) }
      }
      .frame(width: 18, height: 22)
      VStack(alignment: .leading, spacing: 4) {
        Text(session.title.isEmpty ? "Untitled" : session.title)
          .font(.body).foregroundStyle(Theme.text).lineLimit(2).multilineTextAlignment(.leading)
        if status == .working, let step = session.step {
          let (tool, target) = ToolLook.split(step)
          HStack(spacing: 6) {
            Image(systemName: ToolLook.icon(tool)).imageScale(.small).foregroundStyle(Theme.working)
            Ticker(text: target.isEmpty ? tool : "\(tool) \(target)", font: .footnote)
          }
          .accessibilityIdentifier("session.step")
        }
        HStack(spacing: 6) {
          Text(status.label).foregroundStyle(status.textColor)
          if status == .working, let t = session.turnStarted {
            Text("·").foregroundStyle(Theme.faint)
            Elapsed(since: t, font: .footnote.monospacedDigit())
          }
          if let n = session.steps, n > 0, status == .working {
            Text("·").foregroundStyle(Theme.faint)
            Text("\(n) step\(n == 1 ? "" : "s")").foregroundStyle(Theme.faint)
          }
          if status != .working, session.lastActivity > 0 {
            Text("·").foregroundStyle(Theme.faint)
            Text(ago(Int64(session.lastActivity))).foregroundStyle(Theme.faint)
          }
        }
        .font(.footnote).lineLimit(1)
        if !agents.isEmpty {
          VStack(alignment: .leading, spacing: 3) {
            ForEach(agents.prefix(3), id: \.self) { a in
              HStack(spacing: 6) {
                Rectangle().fill(Theme.working.opacity(0.5)).frame(width: 1.5, height: 14)
                Image(systemName: "person.2").imageScale(.small).foregroundStyle(Theme.working)
                Text(a.label).font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
                if let s = a.step { Text(ToolLook.split(s).0).font(.caption2).foregroundStyle(Theme.faint).lineLimit(1) }
              }
            }
            if agents.count > 3 { Text("+\(agents.count - 3) more agents").font(.caption2).foregroundStyle(Theme.faint).padding(.leading, 8) }
          }
          .padding(.top, 2)
        }
      }
      Spacer(minLength: 0)
      ProviderMark(provider: session.cli.provider, size: 14).padding(.top, 4)
    }
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(session.title), \(status.label)\(session.step.map { ", \($0)" } ?? ""), \(session.cli.label)")
  }
}

struct OfflineNote: View {
  @Environment(RemoteStore.self) private var store
  var body: some View {
    HStack(spacing: 10) {
      Image(systemName: "moon.zzz").foregroundStyle(Theme.dim)
      Text("Your Mac is asleep or coool is closed. Nothing you send runs until it's back.")
        .font(.footnote).foregroundStyle(Theme.dim)
    }
    .tile(padding: 12)
    .accessibilityIdentifier("home.offline")
  }
}

struct MacStatusRow: View {
  @Environment(RemoteStore.self) private var store

  var body: some View {
    TimelineView(.periodic(from: .now, by: 15)) { ctx in
      let online = store.macOnline(now: ctx.date)
      HStack(spacing: 8) {
        if online && store.live { Pulse(color: Theme.done, size: 6) } else { Circle().fill(Theme.faint.opacity(0.5)).frame(width: 7, height: 7).frame(width: 14, height: 14) }
        Text(title(online)).font(.footnote.weight(.medium)).foregroundStyle(Theme.dim)
        Text(detail(online, ctx.date)).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
        Spacer(minLength: 0)
      }
      .accessibilityElement(children: .combine)
      .accessibilityIdentifier("mac.status")
      .accessibilityValue(online ? "online" : "offline")
    }
  }

  private func title(_ online: Bool) -> String {
    if !store.live && store.macLastSeen == nil { return store.connError == nil ? "Connecting" : "Not connected" }
    return online ? "Mac online" : "Mac offline"
  }

  private func detail(_ online: Bool, _ now: Date) -> String {
    if let e = store.connError, !store.live { return e }
    if online { return "" }
    return "· seen \(ago(store.macLastSeen, now: now))"
  }
}

struct SessionRow: View {
  let session: SessionInfo
  let status: Status

  var body: some View {
    HStack(alignment: .firstTextBaseline, spacing: 12) {
      StatusDot(status: status).alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 }
      VStack(alignment: .leading, spacing: 3) {
        Text(session.title.isEmpty ? "Untitled" : session.title)
          .font(.body).foregroundStyle(session.state == "ended" ? Theme.dim : Theme.text).lineLimit(2).multilineTextAlignment(.leading)
        HStack(spacing: 6) {
          Text(status.label).foregroundStyle(status.textColor)
          Text("·").foregroundStyle(Theme.faint)
          Text(session.project).foregroundStyle(Theme.faint)
          if session.lastActivity > 0 {
            Text("·").foregroundStyle(Theme.faint)
            Text(ago(Int64(session.lastActivity))).foregroundStyle(Theme.faint)
          }
        }
        .font(.footnote)
        .lineLimit(1)
      }
      Spacer(minLength: 0)
      ProviderMark(provider: session.cli.provider, size: 14).opacity(0.8)
    }
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("\(session.title), \(status.label), \(session.cli.label)")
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
    HStack(alignment: .top, spacing: 12) {
      Image(systemName: need.icon)
        .font(.body.weight(.medium)).foregroundStyle(Theme.needsText)
        .frame(width: 24, height: 24)
        .overlay(alignment: .topTrailing) {
          if unseen { Circle().fill(Theme.working).frame(width: 8, height: 8).overlay(Circle().strokeBorder(Theme.card, lineWidth: 1.5)).offset(x: 4, y: -3) }
        }
        .padding(.top, 1)
        .accessibilityHidden(true)
      VStack(alignment: .leading, spacing: 3) {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
          Text(need.headline).font(.body.weight(.semibold)).foregroundStyle(Theme.text)
          if need.risk != nil { Image(systemName: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(Theme.error).accessibilityLabel("Risky") }
          Spacer(minLength: 4)
        }
        Text(line)
          .font(need.command != nil || need.diff != nil ? .footnote.monospaced() : .subheadline).foregroundStyle(Theme.dim).lineLimit(2).multilineTextAlignment(.leading)
        if !context.isEmpty { Text(context).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1) }
      }
      Image(systemName: "chevron.right").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint.opacity(0.7)).padding(.top, 8)
    }
    .contentShape(Rectangle())
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("Needs you: \(need.headline). \(line)\(need.risk.map { ". Risk: \($0)" } ?? "")")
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
