// A session, live: the conversation as it happens, and a composer with what the Mac's has (Composer.swift).
//
// How it should feel, on an iPhone SE first:
// - The bar says which chat and what it does; nothing of the conversation shows through it (the list starts below).
// - What needs the person docks above the field with its answers, wherever they scrolled; while the agent works one
//   line there says what it does now (Steps.swift). The conversation keeps the words: steps are one quiet line a run.
// - What you send appears at once as a bubble, and the Mac's own copy takes over that same row, so nothing jumps. Its
//   line says only what is known: Sending, Sent (the Mac took it), the agent working on it, or Not sent with Retry.
// - The list stays pinned to the bottom while you are there, and stays put when you scrolled up (a button takes you
//   down). It rides the keyboard.
// - A reply streams as flowing text: the Mac sends what changed about once a second; the phone reveals it at the rate
//   it arrives, a word at a time, and the reply that ends the stream keeps the stream's row.
// - Rows are lazy and equatable, so a streaming token re-renders one row, not the whole conversation.

import RemoteProtocol
import SwiftUI

struct ChatView: View {
  let sessionId: String
  @Environment(RemoteStore.self) private var store
  @State private var atBottom = true
  /// New rows that arrived while scrolled up.
  @State private var missed = 0
  @State private var jump = 0
  /// The streaming row's height: when it grows by a line, the list follows (if the person is at the bottom).
  @State private var grew: CGFloat = 0
  /// The content's height (iOS 18): any growth while at the bottom (a reply finishing its reveal, a notice, an image
  /// arriving) keeps the bottom in view.
  @State private var grown: CGFloat = 0
  /// Shown before: coming back from a pushed screen leaves the list where it was.
  @State private var openedAt = Date.distantPast
  @State private var opened = false
  /// It has been loading for a while: say so, and offer to ask again.
  @State private var slow = false
  @State private var select: Picked?

  struct Picked: Identifiable { let id = UUID(); let text: String }

  private var session: SessionInfo? { store.session(sessionId) }
  /// The id the Mac's live view goes by: the chat's listed id once known (a started chat is `chat:<n>` first).
  private var liveId: String { store.alias[sessionId] ?? sessionId }
  private var log: LiveLog? { store.logs[liveId] ?? store.logs[sessionId] }
  private var live: ChatLive? { log?.live }
  private var state: String? { live?.state ?? session?.state }
  private var working: Bool { state == "working" }
  private var need: Need? { store.need(for: sessionId) ?? store.need(for: liveId) }
  /// In a turn: working, or stopped in the middle of it for an answer.
  private var busy: Bool { working || state == "waiting" || need != nil }
  private var legacy: [ChatItem] { store.tails[sessionId] ?? [] }
  private var streaming: String? { working ? live?.text.flatMap { $0.isEmpty ? nil : $0 } : nil }
  private var agent: String { session?.cli == .codex ? "Codex" : "Claude" }

  enum Row: Identifiable {
    case item(LiveItem, id: String)
    /// Consecutive steps (and "Allowed … from" lines between them).
    case run([LiveItem])
    case out(Outgoing)
    case stream(String, id: String)
    var id: String {
      switch self {
      case .item(_, let id), .stream(_, let id): id
      case .run(let its): "run:\(its[0].k)"
      case .out(let o): o.id
      }
    }
  }

  private var rows: [Row] {
    var r: [Row] = []
    var run: [LiveItem] = []
    func flush() {
      // A lone "Allowed …" line stays a line.
      if run.allSatisfy({ $0.role == "notice" }) { r += run.map { .item($0, id: store.rowId($0)) } } else { r.append(.run(run)) }
      run = []
    }
    for it in log?.items ?? [] {
      switch it.role {
      case "tool", "agent": run.append(it)
      case "notice":
        let t = it.text ?? ""
        if Self.echo(t, store.mac?.name) { continue }
        if !run.isEmpty, t.hasPrefix("Allowed ") || t.hasPrefix("Denied ") || t.hasPrefix("Answered from") { run.append(it); continue }
        if !run.isEmpty { flush() }
        r.append(.item(it, id: store.rowId(it)))
      default:
        if !run.isEmpty { flush() }
        r.append(.item(it, id: store.rowId(it)))
      }
    }
    if !run.isEmpty { flush() }
    r += (store.outbox[liveId] ?? []).filter { !$0.isNote }.map { .out($0) }
    if let t = streaming { r.append(.stream(t, id: store.streamIds[liveId] ?? "stream:new")) }
    return r
  }

  /// "Sent from <this iPhone>": the bubble right there says it already.
  static func echo(_ t: String, _ me: String?) -> Bool {
    guard let me, t.hasSuffix(" from \(me)") else { return false }
    return ["Sent from", "Started from", "Note for the next step sent from", "Interrupted and sent from"].contains { t.hasPrefix($0) }
  }

  /// The person's newest message, and what is known about it.
  private func stage(_ rows: [Row]) -> (id: String, stage: MessageStage)? {
    guard let i = rows.lastIndex(where: { Self.isUser($0) }), case .item = rows[i] else { return nil }
    let after = rows[(i + 1)...].contains { r in
      if case .item(let it, _) = r { return it.role == "assistant" || (it.text ?? "").hasPrefix("Stopped") }
      return true
    }
    return MessageStage.settled(state: need != nil ? "waiting" : state, answered: after).map { (rows[i].id, $0) }
  }

  var body: some View {
    let rows = rows, stage = stage(rows)
    VStack(spacing: 0) {
      // The list starts under this line, not under the bar: no text ever shows through the bar.
      Divider().overlay(Theme.border)
      LinkNote()
      if session?.chat == false { outside } else { conversation(rows, stage) }
    }
    .background { Theme.bg.ignoresSafeArea(.all) }  // behind the keyboard's round corners too
    // The chat's state for VoiceOver and tests, always present.
    .overlay(alignment: .topLeading) {
      Color.clear.frame(width: 1, height: 1)
        .accessibilityElement()
        .accessibilityLabel("Chat state")
        .accessibilityValue(state ?? "")
        .accessibilityIdentifier("chat.state")
    }
    .navigationTitle(session?.title ?? "Chat")
    .navigationBarTitleDisplayMode(.inline)
    .flatBar()
    .toolbar {
      ToolbarItem(placement: .principal) { title }
      ToolbarItem(placement: .topBarTrailing) { panels }
    }
    .task(id: liveId) { if session?.chat ?? true { await store.watch(liveId) } }
    .task(id: log == nil) {
      slow = false
      try? await Task.sleep(for: .seconds(12))
      if !Task.isCancelled, log == nil { slow = true }
    }
    .onAppear { store.markRead(sessionId) }
    .onChange(of: session?.lastActivity) { _, _ in store.markRead(sessionId) }
    .sheet(item: $select) { SelectText(text: $0.text) }
  }

  // ---------------------------------------------------------------- the bar

  private var title: some View {
    let st = session.map { store.status(of: $0) }
    return VStack(spacing: 1) {
      Text(session.map { $0.title.isEmpty ? "Untitled" : $0.title } ?? "Chat").font(.subheadline.weight(.semibold)).foregroundStyle(Theme.text).lineLimit(1)
      if let s = session, let st {
        HStack(spacing: 4) {
          Circle().fill(st.color).frame(width: 6, height: 6)
          Text("\(st.label) · \(s.project)").font(.caption).foregroundStyle(Theme.dim).lineLimit(1)
        }
      }
    }
    .dynamicTypeSize(...DynamicTypeSize.accessibility1)
    .accessibilityElement(children: .combine)
    .accessibilityIdentifier("chat.header")
  }

  /// The device panels the agent uses, to look at.
  @ViewBuilder private var panels: some View {
    let ds = live?.devices ?? []
    if ds.count == 1 {
      NavigationLink(value: Route.device(liveId, ds[0])) { Image(systemName: ds[0].deviceIcon) }
        .accessibilityLabel("Watch the \(ds[0].deviceLabel)")
        .accessibilityIdentifier("chat.device|\(ds[0])")
    } else if ds.count > 1 {
      Menu {
        ForEach(ds, id: \.self) { d in
          NavigationLink(value: Route.device(liveId, d)) { Label("Watch the \(d.deviceLabel)", systemImage: d.deviceIcon) }
        }
      } label: { Image(systemName: "rectangle.on.rectangle") }
        .accessibilityLabel("Watch a panel")
        .accessibilityIdentifier("chat.devices")
    }
  }

  // ---------------------------------------------------------------- the conversation

  private func conversation(_ rows: [Row], _ stage: (id: String, stage: MessageStage)?) -> some View {
    VStack(spacing: 0) {
      ScrollViewReader { proxy in
        ScrollView {
          // Not lazy: a lazy stack guesses the height of what it hasn't drawn, so a long chat opened short of its
          // end and jumped while scrolling up. The Mac sends the newest 80 items, drawn as far fewer rows.
          VStack(alignment: .leading, spacing: 16) {
            if (log?.items.count ?? 0) >= 80 {
              Text("Earlier messages are on your Mac.").font(.footnote).foregroundStyle(Theme.faint).frame(maxWidth: .infinity)
            }
            if let mode = store.startedMode[sessionId] {
              Text("Started from this iPhone. \(modeWords(mode))")
                .font(.footnote).foregroundStyle(Theme.faint).multilineTextAlignment(.center).frame(maxWidth: .infinity)
                .accessibilityIdentifier("chat.started|\(sessionId)|\(mode)")
            }
            if log != nil || !rows.isEmpty {
              ForEach(rows) { row in
                rowView(row, stage?.id == row.id ? stage?.stage : nil).transition(Self.arrive)
              }
              if rows.isEmpty { Text("No messages yet.").font(.subheadline).foregroundStyle(Theme.faint).frame(maxWidth: .infinity).padding(.top, 24) }
            } else if !legacy.isEmpty {
              ForEach(Array(legacy.enumerated()), id: \.offset) { _, it in ItemView(item: it) }
            } else {
              loading
            }
            if !busy, case .item(let it, _) = rows.last, it.role == "assistant", let t = it.text, !t.isEmpty {
              HStack(spacing: 4) {
                CopyButton(text: t, label: "Copy the reply")
                ShareLink(item: t) { Label("Share", systemImage: "square.and.arrow.up").labelStyle(TightLabel()).font(.caption.weight(.medium)).foregroundStyle(Theme.dim).padding(.horizontal, 10).frame(minHeight: 36) }
              }
              .padding(.leading, -10).padding(.top, -10)
            }
            Color.clear.frame(height: 1).id("bottom")
          }
          .padding(.horizontal, 16)
          .padding(.top, 14)
          .padding(.bottom, 6)
        }
        .modifier(StickToBottom(atBottom: $atBottom, grown: $grown))
        .scrollDismissesKeyboard(.interactively)
        // A tap on the conversation puts the keyboard away (and brings back the chat's state row under the field).
        .simultaneousGesture(TapGesture().onEnded { UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil) })
        .refreshable { _ = try? await store.send(.watch(session: liveId, reset: true)) }
        .onAppear {
          if !opened { proxy.scrollTo("bottom", anchor: .bottom) }
          if !opened { openedAt = Date() }
          opened = true
        }
        .onChange(of: rows.count) { old, new in
          if atBottom {
            pin(proxy, animated: true)
          } else if new > old {
            missed += new - old
          }
        }
        .onChange(of: grown) { old, new in
          // The content grew, or the composer under it did: stay at the end (still while the chat is opening).
          guard atBottom, new > old else { return }
          if Date().timeIntervalSince(openedAt) < 1 { pin(proxy, animated: false) } else { withAnimation(.easeOut(duration: 0.22)) { proxy.scrollTo("bottom", anchor: .bottom) } }
        }
        .onChange(of: grew) { _, _ in
          // The stream grew by a line: glide down with it.
          if atBottom { withAnimation(.easeOut(duration: 0.22)) { proxy.scrollTo("bottom", anchor: .bottom) } }
        }
        .onChange(of: atBottom) { _, b in if b { missed = 0 } }
        .onChange(of: jump) { _, _ in
          atBottom = true
          missed = 0
          pin(proxy, animated: true)
        }
        .overlay(alignment: .bottomTrailing) {
          if !atBottom {
            Button {
              UIImpactFeedbackGenerator(style: .soft).impactOccurred()
              jump += 1
            } label: {
              HStack(spacing: 5) {
                Image(systemName: "arrow.down")
                if missed > 0 { Text("\(missed) new") } else if streaming != nil { Text("Writing") }
              }
              .font(.footnote.weight(.semibold))
              .padding(.horizontal, 12).frame(minWidth: 40, minHeight: 40)
              .foregroundStyle(Theme.text)
              .background(Theme.raised, in: Capsule())
              .overlay(Capsule().strokeBorder(Theme.border, lineWidth: 0.5))
              .shadow(color: .black.opacity(0.18), radius: 8, y: 2)
            }
            .padding(12)
            .transition(.scale(scale: 0.8).combined(with: .opacity))
            .accessibilityLabel(missed > 0 ? "\(missed) new, go to the end" : "Go to the end")
            .accessibilityIdentifier("chat.jump")
          }
        }
        .animation(Theme.settle, value: atBottom)
      }
      // These sit under the list (not over it): the list's bottom is always their top, and all ride the keyboard.
      VStack(spacing: 0) {
        Divider().overlay(Theme.border)
        if let n = need {
          NeedDock(need: n).padding(.horizontal, 12).padding(.top, 10)
            .transition(.move(edge: .bottom).combined(with: .opacity))
        } else if working {
          ActivityLine(live: live, step: session?.step, name: agent).padding(.horizontal, 16).padding(.top, 2)
            .transition(.opacity)
        }
        Composer(session: liveId, info: session, log: log, working: busy, asked: need != nil || state == "waiting") { jump += 1 }
      }
      .background(Theme.bg)
      .animation(Theme.settle, value: need?.id)
      .animation(Theme.settle, value: working)
    }
  }

  @ViewBuilder private var loading: some View {
    if let e = store.chatErrors[liveId] ?? store.chatErrors[sessionId] {
      EmptyState(icon: "exclamationmark.bubble", title: "Can't show this chat", hint: RemoteStore.refusal(e, e)) { again }
    } else if slow || !store.phoneOnline || (store.live && !store.macOnline()) {
      EmptyState(icon: "moon.zzz", title: "Waiting for your Mac", hint: "The conversation is kept on your Mac. It shows here once your Mac answers.") { again }
        .accessibilityIdentifier("chat.waiting")
    } else {
      // The shape of a conversation while it is on its way.
      VStack(alignment: .leading, spacing: 18) {
        RoundedRectangle(cornerRadius: 18).fill(Theme.raised).frame(width: 210, height: 58).frame(maxWidth: .infinity, alignment: .trailing)
        ForEach([1.0, 0.92, 0.97, 0.6], id: \.self) { w in
          Capsule().fill(Theme.raised).frame(height: 12).containerRelativeFrame(.horizontal, alignment: .leading) { x, _ in (x - 32) * w }
        }
      }
      .accessibilityElement(children: .ignore)
      .accessibilityLabel("Loading the conversation")
      .accessibilityIdentifier("chat.loading")
    }
  }

  private var again: some View {
    Button("Ask again") {
      slow = false
      store.chatErrors[liveId] = nil
      Task {
        await store.connect()
        _ = try? await store.send(.watch(session: liveId, reset: true))
        try? await Task.sleep(for: .seconds(12))
        if log == nil { slow = true }
      }
    }
    .buttonStyle(SecondaryButtonStyle()).frame(maxWidth: 220)
    .accessibilityIdentifier("chat.again")
  }

  /// A session coool doesn't run (in a terminal, for example): the Mac shares its state, not its conversation.
  private var outside: some View {
    ScrollView {
      EmptyState(icon: "apple.terminal", title: "This one runs outside coool", hint: "It was started in a terminal or another app, so its conversation can't be read or answered from here. Its state shows on the home screen.") {
        NavigationLink(value: Route.new(session?.project)) { Text("Start a chat in \(session?.project ?? "this project")") }
          .buttonStyle(SecondaryButtonStyle())
          .accessibilityIdentifier("chat.outside.new")
      }
      .padding(.top, 40)
    }
  }

  /// To the bottom: now, and again on the next frame (a row inserted this frame is laid out by then).
  private func pin(_ proxy: ScrollViewProxy, animated: Bool) {
    let go = { proxy.scrollTo("bottom", anchor: .bottom) }
    if animated { withAnimation(Theme.settle, go) } else { go() }
    DispatchQueue.main.async { if animated { withAnimation(Theme.settle, go) } else { go() } }
  }

  /// A row arriving: it rises a little and fades in, from the bottom edge (the list grows upwards).
  static let arrive = AnyTransition.asymmetric(insertion: .opacity.combined(with: .offset(y: 14)), removal: .opacity)

  @ViewBuilder private func rowView(_ row: Row, _ stage: MessageStage?) -> some View {
    switch row {
    case .run(let its):
      StepRun(items: its, session: liveId, running: working).equatable()
    case .out,
      .item where Self.isUser(row):
      // One branch for a message on its way and the Mac's copy of it, so the copy keeps the same view: it settles in
      // place, with no cross-fade or jump.
      userRow(row, stage)
    case .item(let it, _) where it.role != "assistant":
      LiveItemView(item: it, session: liveId, running: working).equatable()
    case .item, .stream:
      // One branch for the stream and the reply that ends it, so the reply keeps the stream's view (and its state):
      // the text doesn't cross-fade or jump when the stream becomes final.
      let (t, flowing, it): (String, Bool, LiveItem?) = {
        if case .stream(let t, _) = row { return (t, true, nil) }
        if case .item(let it, _) = row { return (it.text ?? "", false, it) }
        return ("", false, nil)
      }()
      VStack(alignment: .leading, spacing: 10) {
        FlowText(text: t, flowing: flowing).equatable()
          .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { h in if flowing { grew = h } }
          .contextMenu {
            Button { UIPasteboard.general.string = t } label: { Label("Copy", systemImage: "square.on.square") }
            Button { select = Picked(text: t) } label: { Label("Select text", systemImage: "selection.pin.in.out") }
            ShareLink(item: t)
          }
        // The Mac sends at most 6000 characters of a reply.
        if t.unicodeScalars.count == 6000, !flowing { Text("The rest of this reply is on your Mac.").font(.footnote).foregroundStyle(Theme.faint) }
        if let im = it?.images, !im.isEmpty { PictureGrid(session: liveId, images: im, caption: it?.caption) }
      }
    }
  }

  static func isUser(_ row: Row) -> Bool {
    if case .item(let it, _) = row { return it.role == "user" }
    if case .out = row { return true }
    return false
  }

  private func userRow(_ row: Row, _ settled: MessageStage?) -> some View {
    let o: Outgoing? = { if case .out(let o) = row { return o } else { return nil } }()
    let it: LiveItem? = { if case .item(let it, _) = row { return it } else { return nil } }()
    // A settled message shows the pictures it was sent with until the Mac's copies of them arrive.
    let pics = o?.attachments.compactMap(\.image) ?? []
    let text = o?.text ?? it?.text
    return UserBubble(text: text, images: it?.images ?? [], pics: pics, files: o?.attachments.filter { $0.kind == .file }.map(\.name) ?? [], steer: it?.steer == true, session: liveId, out: o, settled: settled, agent: agent) { if let o { store.retry(o) } }
      .contextMenu {
        if let o {
          if case .failed = o.state { Button { store.retry(o) } label: { Label("Send again", systemImage: "arrow.clockwise") } }
        }
        if let text, !text.isEmpty {
          Button { UIPasteboard.general.string = text } label: { Label("Copy", systemImage: "square.on.square") }
          Button { select = Picked(text: text) } label: { Label("Select text", systemImage: "selection.pin.in.out") }
        }
        if let o, case .failed = o.state { Button(role: .destructive) { store.discard(o) } label: { Label("Delete", systemImage: "trash") } }
      }
      .accessibilityIdentifier(o.map { "chat.out|\($0.id)" } ?? "chat.user")
  }

  private func modeWords(_ mode: String) -> String {
    switch mode {
    case "default", "untrusted": "It asks before it runs commands."
    case "acceptEdits": "It edits files and asks before commands."
    case "plan": "It plans first and asks before acting."
    case "on-request": "It asks when it needs more access."
    default: ""
    }
  }
}

/// A text to select from: the system's own handles, over the whole of it.
struct SelectText: View {
  let text: String
  @Environment(\.dismiss) private var dismiss
  var body: some View {
    NavigationStack {
      TextEditor(text: .constant(text)).font(.body).scrollContentBackground(.hidden).padding(.horizontal, 12).background(Theme.bg)
        .navigationTitle("Select text").navigationBarTitleDisplayMode(.inline)
        .toolbar {
          ToolbarItem(placement: .cancellationAction) { CopyButton(text: text, label: "Copy all") }
          ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } }
        }
    }
  }
}

/// What the agent waits for, docked over the field: the request in short, and its answers when they fit (a command or
/// an edit); a question or a plan opens.
struct NeedDock: View {
  let need: Need
  @Environment(RemoteStore.self) private var store
  @State private var busy: String?
  @State private var error: String?

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      NavigationLink(value: Route.need(need.id)) { NeedRow(need: need, title: nil) }
        .buttonStyle(PressStyle())
        .accessibilityIdentifier("chat.need|\(need.id)")
      if let r = need.risk, !r.isEmpty { Text(r).font(.footnote.weight(.medium)).foregroundStyle(Theme.error) }
      if need.kind == "permission" {
        HStack(spacing: 10) {
          button("Deny", "deny", .deny).buttonStyle(DockButtonStyle(primary: false)).accessibilityIdentifier("dock.deny")
          if whole {
            button("Allow once", "allow", .allowOnce).buttonStyle(DockButtonStyle(primary: true)).accessibilityIdentifier("dock.allow")
          } else {
            NavigationLink(value: Route.need(need.id)) { Text("Review") }
              .buttonStyle(DockButtonStyle(primary: true)).accessibilityIdentifier("dock.review")
          }
        }
        .disabled(busy != nil)
      } else {
        NavigationLink(value: Route.need(need.id)) { Text(need.kind == "plan" ? "Read the plan" : "Answer the question") }
          .buttonStyle(DockButtonStyle(primary: true))
          .accessibilityIdentifier("dock.open")
      }
      if let error { ErrorLine(text: error) { self.error = nil } }
    }
    .padding(12)
    .background(Theme.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Theme.needs.opacity(0.7), lineWidth: 1))
    .onAppear { store.markSeen(need.id) }
  }

  /// Whether the card shows all there is to allow. An edit's change, a risky command, a long one
  /// and one with more to it than the card (or the phone) shows are read first.
  private var whole: Bool {
    guard !need.partial(store.macMinor), need.details.isEmpty, need.diff == nil, (need.risk ?? "").isEmpty, let c = need.command else { return false }
    return c.count <= 60 && !c.contains("\n")
  }

  private func button(_ t: String, _ key: String, _ c: Choice) -> some View {
    Button {
      Task {
        busy = key
        error = await store.answer(need, c)
        busy = nil
      }
    } label: {
      ZStack {
        Text(t).opacity(busy == key ? 0 : 1)
        if busy == key { ProgressView().tint(key == "allow" ? Theme.onPrimary : Theme.text) }
      }
    }
  }
}

struct DockButtonStyle: ButtonStyle {
  let primary: Bool
  func makeBody(configuration: Configuration) -> some View {
    configuration.label.font(.subheadline.weight(.semibold))
      .frame(maxWidth: .infinity, minHeight: 44)
      .foregroundStyle(primary ? Theme.onPrimary : Theme.text)
      .background((primary ? Theme.primary : Theme.raised).opacity(configuration.isPressed ? 0.75 : 1), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
  }
}

/// Keeps the list at the bottom while the person is there, and says whether they are. iOS 18 and later: the scroll
/// view itself keeps the bottom anchored as content grows (no scroll commands per token); iOS 17: a scroll per change.
struct StickToBottom: ViewModifier {
  @Binding var atBottom: Bool
  @Binding var grown: CGFloat

  func body(content: Content) -> some View {
    if #available(iOS 18.0, *) {
      content
        .defaultScrollAnchor(.bottom)
        .onScrollGeometryChange(for: CGFloat.self) { $0.contentSize.height - $0.containerSize.height } action: { _, h in grown = h }
        .onScrollPhaseChange { old, phase, ctx in
          // Only the person's own scrolling decides whether they left the bottom (content growing, the keyboard
          // coming up, or a programmatic scroll never do).
          guard phase == .idle, old == .interacting || old == .decelerating else { return }
          let g = ctx.geometry
          let b = g.contentSize.height + g.contentInsets.bottom - g.containerSize.height - g.contentOffset.y < 60
          if b != atBottom { atBottom = b }
        }
    } else {
      content.defaultScrollAnchor(.bottom)
    }
  }
}

/// A reply as Markdown, revealed as it streams. The Mac sends the text in steps about a second apart; this shows it
/// at the rate it arrives, a word at a time, so it reads as continuous. When the reply is final (`flowing` false) the
/// rest is shown quickly, or at once if it was never streaming here.
struct FlowText: View, Equatable {
  let text: String
  let flowing: Bool
  static func == (a: FlowText, b: FlowText) -> Bool { a.text == b.text && a.flowing == b.flowing }

  @State private var shown = -1
  @State private var rate = 80.0
  @State private var lastLen = 0
  @State private var lastAt = Date()

  var body: some View {
    let n = shown < 0 ? text.count : min(shown, text.count)
    let visible = Self.prefix(text, n)
    MarkdownView(text: flowing || n < text.count ? visible + " ▍" : visible).equatable()
      .font(.body)
      .frame(maxWidth: .infinity, alignment: .leading)
      .accessibilityElement(children: .combine)
      .accessibilityLabel(flowing ? "Writing: \(text)" : text)
      .accessibilityIdentifier(flowing ? "chat.stream" : "chat.assistant")
      .task(id: "\(text.count)|\(flowing)") { await reveal() }
  }

  /// The first `n` characters; mid-reveal, an open code span is closed so its backtick doesn't show raw.
  static func prefix(_ text: String, _ n: Int) -> String {
    guard n < text.count else { return text }
    let v = String(text.prefix(n))
    // (Counted on the last line only: a fence's backticks aren't a span.)
    let line = v[(v.lastIndex(of: "\n").map(v.index(after:)) ?? v.startIndex)...]
    return !line.hasPrefix("`" + "``") && line.filter { $0 == "`" }.count % 2 == 1 ? v + "`" : v
  }

  private func reveal() async {
    let target = text.count
    let now = Date()
    if shown < 0 {
      // A reply seen whole: no reveal. A stream that just began: from its first word (its first step can hold many
      // lines; shown at once it would jump), caught up within about a second.
      shown = flowing ? 0 : target
      if flowing {
        lastLen = 0
        lastAt = now.addingTimeInterval(-0.8)
        await reveal()
        return
      }
      lastLen = target
      lastAt = now
      return
    }
    if target < shown { shown = target }
    let dt = now.timeIntervalSince(lastAt)
    let added = target - lastLen
    if added > 0, dt > 0.15 { rate = rate * 0.5 + (Double(added) / dt) * 0.5 }
    lastLen = target
    lastAt = now
    while shown < target, !Task.isCancelled {
      let backlog = Double(target - shown)
      var r = max(rate, 40)
      if !flowing {
        r = max(r, backlog / 0.35)
      } else if backlog / r > 1.1 {
        r = backlog / 0.9
      }
      try? await Task.sleep(for: .milliseconds(33))
      if Task.isCancelled { return }
      shown = min(target, wordEnd(text, shown + max(1, Int(r * 0.033))))
    }
  }

  /// The end of the word at `i` (up to a few characters on), so the reveal moves a word at a time.
  private func wordEnd(_ t: String, _ i: Int) -> Int {
    guard i < t.count else { return t.count }
    var j = i
    var idx = t.index(t.startIndex, offsetBy: i)
    while j < t.count, j < i + 10, !t[idx].isWhitespace {
      j += 1
      idx = t.index(after: idx)
    }
    return j
  }
}

/// The person's message: what the Mac has, or one on its way (`out`), with what is known about it under it.
struct UserBubble: View {
  let text: String?
  var images: [ImageRef] = []
  var pics: [UIImage] = []
  let files: [String]
  let steer: Bool
  let session: String
  var out: Outgoing? = nil
  /// For the newest message the Mac has.
  var settled: MessageStage? = nil
  var agent = "Claude"
  var retry: () -> Void = {}

  var body: some View {
    VStack(alignment: .trailing, spacing: 5) {
      if !images.isEmpty || !pics.isEmpty {
        let n = images.count + pics.count
        let side: CGFloat = n == 1 ? 160 : n == 2 ? 130 : 78
        HStack(spacing: 6) {
          ForEach(images.indices, id: \.self) { ChatImage(session: session, images: images, index: $0, side: side) }
          ForEach(Array(pics.enumerated()), id: \.offset) { _, p in
            Image(uiImage: p).resizable().scaledToFill().frame(width: side, height: side)
              .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
          }
        }
      }
      ForEach(files, id: \.self) { f in
        Label(f, systemImage: "doc.text").font(.footnote).foregroundStyle(Theme.dim).lineLimit(1)
          .padding(.horizontal, 10).padding(.vertical, 6).background(Theme.raised, in: Capsule())
      }
      if let t = text, !t.isEmpty {
        HStack {
          Spacer(minLength: 40)
          VStack(alignment: .leading, spacing: 4) {
            if steer { Text("Note for the agent").font(.caption2.weight(.semibold)).foregroundStyle(Theme.faint) }
            Text(t).font(.body).foregroundStyle(Theme.text)
          }
          .padding(.horizontal, 14).padding(.vertical, 10)
          .background(Theme.bubble, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
        }
      }
      if let out, case .sending = out.state {
        TimelineView(.periodic(from: out.at, by: 1)) { ctx in line(ctx.date.timeIntervalSince(out.at) > 8 ? .slow : .sending) }
      } else if let s = stage {
        line(s)
      }
    }
    .frame(maxWidth: .infinity, alignment: .trailing)
    .animation(Theme.settle, value: stage)
    .accessibilityElement(children: .contain)
    .accessibilityLabel("You")
  }

  private var stage: MessageStage? {
    switch out?.state {
    case .sending: .sending
    case .sent: .sent
    case .failed(let why): .failed(why)
    case nil: settled
    }
  }

  @ViewBuilder private func line(_ s: MessageStage) -> some View {
    switch s {
    case .sending: said("Sending", "arrow.up.circle", Theme.dim).accessibilityIdentifier("chat.out.sending")
    case .slow: said("Sending · your Mac hasn't answered yet", "clock", Theme.dim).accessibilityIdentifier("chat.out.slow")
    case .sent: said("Sent", "checkmark", Theme.dim).accessibilityIdentifier("chat.out.sent")
    case .working:
      HStack(spacing: 5) {
        Pulse(color: Theme.working, size: 5)
        Text("\(agent) is working").font(.footnote.weight(.medium)).foregroundStyle(Theme.working)
      }
      .accessibilityElement(children: .combine).accessibilityIdentifier("chat.out.working")
    case .waitingForYou: said("Waiting for your answer", "hand.raised", Theme.needsText).accessibilityIdentifier("chat.out.waiting")
    case .failed(let why):
      Button(action: retry) {
        VStack(alignment: .trailing, spacing: 2) {
          HStack(spacing: 5) {
            Image(systemName: "exclamationmark.circle.fill").imageScale(.small)
            Text("Not sent")
            Text("Try again").underline()
          }
          .font(.footnote.weight(.semibold)).foregroundStyle(Theme.error)
          Text(why).font(.caption).foregroundStyle(Theme.dim).multilineTextAlignment(.trailing)
        }
        .padding(.vertical, 4).contentShape(Rectangle())
      }
      .buttonStyle(PressStyle())
      .accessibilityLabel("Not sent. \(why) Try again")
      .accessibilityIdentifier("chat.out.failed")
    }
  }

  private func said(_ t: String, _ icon: String, _ c: Color) -> some View {
    Label(t, systemImage: icon).labelStyle(TightLabel()).font(.footnote).foregroundStyle(c)
  }
}
