// One pending request, as informative as the Mac's Needs-you page: what it asks in plain words, the risk tag, the
// agent's own explanation and the AI read; an edit's change as a diff; a plan rendered. And the only answers a
// phone may give: allow once or deny; a question's options or typed text; a plan's approve or keep planning (with a
// note). "Always allow" is a quiet line below, signed with Face ID or Touch ID (AlwaysView.swift); mode changes stay on
// the Mac.

import RemoteProtocol
import SwiftUI

struct NeedView: View {
  let needId: String
  let answered: (String) -> Void
  @Environment(RemoteStore.self) private var store
  @State private var busy: String?
  @State private var error: String?
  @State private var done: String?
  @State private var picks: [Int: Set<String>] = [:]
  @State private var other: [Int: String] = [:]
  @State private var kept: Need?
  @State private var note = ""
  @State private var noting = false
  @State private var always = false
  @State private var setUp = false
  /// Which request the person is reading (`Need.asked`): another in its place is read before it is answered. (The Mac's
  /// own words about it can come later, and don't make it another.)
  @State private var reading: String?
  @FocusState private var writing: Bool

  private var need: Need? { store.needs.first { $0.id == needId } ?? kept }
  private var gone: Bool { !store.needs.contains { $0.id == needId } }

  var body: some View {
    VStack(spacing: 0) {
      Divider().overlay(Theme.border)
      LinkNote()
      ScrollView {
        if let need {
          VStack(alignment: .leading, spacing: 16) {
            request(need)
            if done == nil, !gone { fields(need) }
          }
          .padding(16)
        }
      }
      .scrollDismissesKeyboard(.interactively)
      if let need { bar(need) }
    }
    .background { Theme.bg.ignoresSafeArea(.all) }  // behind the keyboard's round corners too
    .navigationTitle(need?.kind == "question" ? "Question" : need?.kind == "plan" ? "Plan" : "Request")
    .navigationBarTitleDisplayMode(.inline)
    .flatBar()
    .onAppear {
      kept = need
      reading = need?.asked
      store.markSeen(needId)
    }
  }

  /// The answers, always in reach under the request however long it is.
  @ViewBuilder private func bar(_ n: Need) -> some View {
    VStack(spacing: 10) {
      if let error { ErrorLine(text: error) { self.error = nil }.accessibilityIdentifier("need.error") }
      if let done {
        Label(done, systemImage: "checkmark.circle.fill").font(.body.weight(.semibold)).foregroundStyle(Theme.doneText)
          .frame(maxWidth: .infinity, minHeight: 50)
          .transition(.scale(scale: 0.9).combined(with: .opacity))
          .accessibilityIdentifier("need.done")
      } else if gone {
        Text("This was answered or withdrawn on your Mac.").font(.subheadline).foregroundStyle(Theme.dim).accessibilityIdentifier("need.gone")
        Button("Open the chat") { answered(n.session) }.buttonStyle(SecondaryButtonStyle())
      } else if let reading, reading != n.asked {
        Text("This request changed on your Mac. Look at it again before you answer.").font(.subheadline).foregroundStyle(Theme.needsText)
          .fixedSize(horizontal: false, vertical: true).frame(maxWidth: .infinity, alignment: .leading).accessibilityIdentifier("need.changed")
        Button("I've read it") { self.reading = n.asked; picks = [:]; other = [:] }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("need.read.again")
      } else {
        if n.partial(store.macMinor) {
          Label("This isn't the whole request. The rest is only on your Mac.", systemImage: "scissors")
            .font(.footnote.weight(.semibold)).foregroundStyle(Theme.needsText)
            .frame(maxWidth: .infinity, alignment: .leading).fixedSize(horizontal: false, vertical: true)
            .accessibilityIdentifier("need.cut")
        }
        answers(n)
      }
    }
    .padding(.horizontal, 16).padding(.vertical, 12)
    .background(Theme.card.ignoresSafeArea(edges: .bottom))
    .overlay(alignment: .top) { Divider().overlay(Theme.border) }
    .animation(Theme.spring, value: done)
  }

  @ViewBuilder private func request(_ n: Need) -> some View {
    let session = store.session(n.session)
    VStack(alignment: .leading, spacing: 14) {
      VStack(alignment: .leading, spacing: 4) {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
          Image(systemName: n.icon).font(.body.weight(.semibold)).foregroundStyle(Theme.needsText).accessibilityHidden(true)
          Text(n.kind == "question" && n.questions.count == 1 ? n.questions[0].question : n.headline)
            .font(.title3.weight(.semibold)).foregroundStyle(Theme.text).accessibilityAddTraits(.isHeader)
        }
        if let session {
          Button { answered(n.session) } label: {
            HStack(spacing: 4) {
              Text([session.project, session.title == n.line ? "" : session.title].filter { !$0.isEmpty }.joined(separator: " · ")).lineLimit(2).multilineTextAlignment(.leading)
              Image(systemName: "chevron.right").font(.caption2.weight(.semibold))
            }
            .font(.subheadline).foregroundStyle(Theme.dim).frame(minHeight: 32).contentShape(Rectangle())
          }
          .buttonStyle(PressStyle())
          .accessibilityLabel("Open the chat: \(session.title)")
          .accessibilityIdentifier("need.chat")
        }
      }
      if let r = n.risk, !r.isEmpty {
        Label(r, systemImage: "exclamationmark.triangle.fill")
          .font(.footnote.weight(.semibold)).foregroundStyle(Theme.error)
          .padding(.horizontal, 10).padding(.vertical, 7)
          .background(Theme.error.opacity(0.1), in: RoundedRectangle(cornerRadius: 10, style: .continuous))
          .accessibilityIdentifier("need.risk")
      }
      if let cmd = n.diff == nil ? n.command : n.beyondDiff {
        Text(cmd)
          .font(.callout.monospaced()).foregroundStyle(Theme.text)
          .textSelection(.enabled)
          .padding(12).frame(maxWidth: .infinity, alignment: .leading)
          .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
          .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
          .accessibilityLabel("Command: \(cmd)")
          .accessibilityIdentifier("need.command")
      }
      if let d = n.diff { DiffView(diff: d, maxLines: 40, path: n.target) }
      if let p = n.plan {
        MarkdownView(text: p)
          .font(.body)
          .frame(maxWidth: .infinity, alignment: .leading)
          .accessibilityElement(children: .combine)
          .accessibilityIdentifier("need.plan")
      } else if n.kind != "question", n.command == nil, n.diff == nil, !n.summary.isEmpty {
        Text(n.summary).font(n.kind == "plan" ? .body : .callout.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled)
      }
      if !n.details.isEmpty {
        VStack(alignment: .leading, spacing: 10) {
          Text("Also in this request").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint)
          ForEach(Array(n.details.enumerated()), id: \.offset) { _, d in
            VStack(alignment: .leading, spacing: 2) {
              Text(d.name).font(.caption).foregroundStyle(Theme.dim)
              Text(d.value).font(.footnote.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled)
            }
            .accessibilityElement(children: .combine)
          }
        }
        .padding(12).frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("need.details")
      }
      if let e = n.explanation, !e.isEmpty {
        VStack(alignment: .leading, spacing: 3) {
          Text("The agent says").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint)
          Text(e).font(.subheadline).foregroundStyle(Theme.dim)
        }
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("need.explanation")
      }
      if let r = n.read {
        VStack(alignment: .leading, spacing: 6) {
          Label("A model's reading of it", systemImage: "sparkle.magnifyingglass").font(.caption.weight(.semibold)).foregroundStyle(Theme.faint)
          Text(r.what).font(.subheadline).foregroundStyle(Theme.text)
          if !r.why.isEmpty { Text(r.why).font(.subheadline).foregroundStyle(Theme.dim) }
          ForEach(r.check, id: \.self) { c in
            // (Not ticks: nobody checked these.)
            HStack(alignment: .firstTextBaseline, spacing: 6) { Text("•"); Text(c) }.font(.footnote).foregroundStyle(Theme.dim)
          }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.raised.opacity(0.55), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("need.read")
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
  }

  /// What an answer may need: a question's options and words, a plan's note.
  @ViewBuilder private func fields(_ n: Need) -> some View {
    if n.kind == "question" {
      ForEach(Array(n.questions.enumerated()), id: \.offset) { i, q in
        VStack(alignment: .leading, spacing: 8) {
          if n.questions.count > 1 { Text(q.question).font(.body.weight(.medium)).foregroundStyle(Theme.text) }
          if q.multi { Text("Pick any").font(.caption).foregroundStyle(Theme.faint) }
          ForEach(q.options, id: \.self) { o in
            let on = picks[i]?.contains(o) ?? false
            Button {
              UISelectionFeedbackGenerator().selectionChanged()
              var s = picks[i] ?? []
              if q.multi { if on { s.remove(o) } else { s.insert(o) } } else { s = on ? [] : [o] }
              withAnimation(Theme.calm) { picks[i] = s }
              // One answer: picking one drops the typed one, and typing drops the pick.
              if !q.multi, !s.isEmpty { other[i] = "" }
            } label: {
              HStack(spacing: 10) {
                Image(systemName: on ? (q.multi ? "checkmark.square.fill" : "largecircle.fill.circle") : (q.multi ? "square" : "circle"))
                  .foregroundStyle(on ? Theme.text : Theme.faint)
                Text(o).foregroundStyle(Theme.text).multilineTextAlignment(.leading)
                Spacer()
              }
              .padding(14)
              .background(on ? Theme.raised : Theme.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
              .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(on ? Theme.text.opacity(0.55) : Theme.border, lineWidth: on ? 1.2 : 0.5))
            }
            .buttonStyle(PressStyle())
            .accessibilityAddTraits(on ? .isSelected : [])
            .accessibilityIdentifier("need.option|\(o)")
          }
          if q.allowOther {
            TextField("Or type an answer", text: Binding(get: { other[i] ?? "" }, set: { other[i] = $0; if !q.multi, !$0.isEmpty { picks[i] = [] } }), axis: .vertical)
              .lineLimit(1...5)
              .padding(14).background(Theme.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
              .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
              .accessibilityIdentifier("need.other|\(i)")
          }
        }
      }
    }
  }

  @ViewBuilder private func answers(_ n: Need) -> some View {
    if n.kind == "plan", noting {
      TextField("What should change?", text: $note, axis: .vertical)
        .lineLimit(1...4).focused($writing)
        .padding(12).background(Theme.bg, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
        .accessibilityIdentifier("need.note")
    }
    HStack(spacing: 10) {
      if n.kind == "question" {
        Button { Task { await answer(n, .deny) } } label: { busyLabel("Skip", "deny") }
          .buttonStyle(SecondaryButtonStyle()).frame(maxWidth: 110)
          .accessibilityLabel("Skip the question").accessibilityIdentifier("need.deny")
        Button { Task { await answer(n, questionChoice(n)) } } label: { busyLabel("Send answer", "answer", onPrimary: true) }
          .buttonStyle(PrimaryButtonStyle())
          .disabled(!questionComplete(n))
          .accessibilityIdentifier("need.answer")
      } else if n.kind == "plan" {
        Button {
          if noting { Task { await answer(n, .keepPlanning(note: note)) } } else { withAnimation(Theme.spring) { noting = true }; writing = true }
        } label: { busyLabel(noting ? (note.trimmingCharacters(in: .whitespaces).isEmpty ? "Keep planning" : "Send changes") : "Change it…", "keep") }
          .buttonStyle(SecondaryButtonStyle())
          .accessibilityIdentifier("need.keep")
        Button { Task { await answer(n, .allowOnce) } } label: { busyLabel("Approve", "allow", onPrimary: true) }
          .buttonStyle(PrimaryButtonStyle())
          .accessibilityLabel("Approve the plan").accessibilityIdentifier("need.allow")
      } else {
        Button { Task { await answer(n, .deny) } } label: { busyLabel("Deny", "deny") }
          .buttonStyle(SecondaryButtonStyle())
          .accessibilityIdentifier("need.deny")
        Button { Task { await answer(n, .allowOnce) } } label: { busyLabel("Allow once", "allow", onPrimary: true) }
          .buttonStyle(PrimaryButtonStyle())
          .accessibilityIdentifier("need.allow")
      }
    }
    .disabled(busy != nil)
    if n.kind == "permission" { lasting(n) }
  }

  /// Under the answers, and never as loud: a lasting permission, or how to get to one.
  @ViewBuilder private func lasting(_ n: Need) -> some View {
    let s = store.always.standing
    if s == .oldMac {
      Text("To always allow something, use coool on your Mac.").font(.footnote).foregroundStyle(Theme.faint)
    } else if !n.always.isEmpty, n.alwaysNonce != nil, !n.partial(store.macMinor) {
      let on = s == .on
      Button { if on { always = true } else { setUp = true } } label: {
        HStack(spacing: 5) {
          Text(on ? "Always allow\u{2026}" : "Turn on always allow for this iPhone")
          if !on { Image(systemName: "chevron.right").font(.caption2.weight(.semibold)) }
        }
        .font(.footnote.weight(on ? .medium : .regular)).foregroundStyle(on ? Theme.text : Theme.dim)
        .frame(maxWidth: .infinity, minHeight: 36).contentShape(Rectangle())
      }
      .buttonStyle(PressStyle())
      .disabled(busy != nil)
      .padding(.vertical, -4)
      .accessibilityIdentifier(on ? "need.always" : "need.always.setup")
      .sheet(isPresented: $always) {
        AlwaysSheet(read: n) { _ in finish(n, "Always allowed") }.presentationDetents([.large])
      }
      .sheet(isPresented: $setUp) {
        NavigationStack {
          AlwaysPage().toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { setUp = false }.accessibilityIdentifier("always.done") } }
        }
      }
    }
  }

  private func finish(_ n: Need, _ words: String) {
    kept = n
    done = words
    Task {
      try? await Task.sleep(for: .seconds(0.8))
      answered(n.session)
    }
  }

  private func busyLabel(_ title: String, _ key: String, onPrimary: Bool = false) -> some View {
    ZStack {
      Text(title).lineLimit(1).minimumScaleFactor(0.8).opacity(busy == key ? 0 : 1)
      if busy == key { ProgressView().tint(onPrimary ? Theme.onPrimary : Theme.text) }
    }
  }

  private func questionComplete(_ n: Need) -> Bool {
    n.questions.indices.allSatisfy { !(picks[$0] ?? []).isEmpty || !(other[$0] ?? "").trimmingCharacters(in: .whitespaces).isEmpty }
  }

  private func questionChoice(_ n: Need) -> Choice {
    let all = n.questions.indices.map { i -> [String] in
      let typed = (other[i] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
      let picked = n.questions[i].options.filter { picks[i]?.contains($0) ?? false }
      return typed.isEmpty ? picked : picked + [typed]
    }
    if all.count == 1, all[0].count == 1, n.questions[0].options.contains(all[0][0]) { return .option(all[0][0]) }
    return .answers(all)
  }

  private func answer(_ n: Need, _ c: Choice) async {
    let key: String = switch c {
    case .allowOnce: "allow"
    case .deny: "deny"
    case .keepPlanning: "keep"
    default: "answer"
    }
    busy = key
    error = nil
    kept = n
    let why = await store.answer(n, c)
    busy = nil
    if let why {
      error = why
      return
    }
    let words = switch c {
    case .allowOnce: n.kind == "plan" ? "Approved" : "Allowed once"
    case .deny: n.kind == "question" ? "Skipped" : "Denied"
    case .keepPlanning: "Sent back to planning"
    default: "Answered"
    }
    finish(n, words)
  }
}
