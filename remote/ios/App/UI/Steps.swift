// What the agent did between its replies, calm: a run of steps is one quiet line in plain words ("Read 3 files, ran 2
// commands"). A tap opens the run, a tap on a step its whole command or change. Pictures a step made stay in view.

import RemoteProtocol
import SwiftUI

struct StepRun: View, Equatable {
  let items: [LiveItem]
  let session: String
  let running: Bool
  @State private var open = false
  @State private var detail: LiveItem?

  static func == (a: StepRun, b: StepRun) -> Bool { a.items == b.items && a.session == b.session && a.running == b.running }

  private var steps: [LiveItem] { items.filter { $0.role != "notice" } }

  var body: some View {
    let failed = steps.filter { $0.ok == false }.count
    let busy = running && steps.contains { $0.ok == nil }
    let shown = items.filter { $0.images?.isEmpty == false || $0.caption?.isEmpty == false }
    VStack(alignment: .leading, spacing: 8) {
      Button {
        UISelectionFeedbackGenerator().selectionChanged()
        if steps.count == 1, items.count == 1 { detail = steps[0] } else { withAnimation(Theme.spring) { open.toggle() } }
      } label: {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
          Image(systemName: steps.count == 1 ? ToolLook.icon(steps[0].tool) : "checklist").font(.footnote).foregroundStyle(Theme.faint).iconSlot(18)
          (Text(title) + Text(failed > 0 ? " · \(failed) failed" : "").foregroundColor(Theme.error))
            .font(.subheadline).foregroundStyle(Theme.dim).multilineTextAlignment(.leading)
          Spacer(minLength: 4)
          if busy { ProgressView().controlSize(.mini).tint(Theme.working).alignmentGuide(.firstTextBaseline) { $0[VerticalAlignment.center] + 5 } }
          Image(systemName: "chevron.right").font(.caption2.weight(.semibold)).foregroundStyle(Theme.faint).rotationEffect(.degrees(open ? 90 : 0))
        }
        .frame(minHeight: 32).contentShape(Rectangle())
      }
      .buttonStyle(PressStyle())
      .accessibilityLabel(title + (failed > 0 ? ", \(failed) failed" : ""))
      .accessibilityValue("\(steps.count) steps")
      .accessibilityHint(steps.count == 1 ? "Shows the step" : open ? "Closes the steps" : "Shows the steps")
      .accessibilityIdentifier("chat.steps|\(items.first?.k ?? "")")
      if open {
        VStack(alignment: .leading, spacing: 0) {
          ForEach(items) { it in
            if it.role == "notice" {
              Text(it.text ?? "").font(.footnote).foregroundStyle(Theme.faint).padding(.vertical, 8).padding(.leading, 26)
            } else {
              Button { detail = it } label: { StepLine(item: it, running: running) }
                .buttonStyle(PressStyle())
                .accessibilityIdentifier("chat.item|\(it.k)")
            }
          }
        }
        .padding(.leading, 8)
        .overlay(alignment: .leading) { Capsule().fill(Theme.border).frame(width: 2) }
        .padding(.leading, 8)
        .transition(.opacity)
      }
      // Never folded away with the steps: each with its own caption.
      ForEach(shown) { StepPictures(item: $0, session: session) }
    }
    .sheet(item: $detail) { StepDetail(item: $0) }
  }

  private var title: String { StepWords.summary(steps.map { ($0.tool ?? ($0.role == "agent" ? "Task" : nil), $0.target) }) }
}

/// What a step showed the person (or, `shot`, the last screenshot the agent took for itself), with its caption.
struct StepPictures: View {
  let item: LiveItem
  let session: String
  var body: some View {
    let own = item.shot == true && (item.caption ?? "").isEmpty
    if let im = item.images, !im.isEmpty {
      PictureGrid(session: session, images: im, caption: own ? "The agent's own screenshot" : item.caption)
    } else if let c = item.caption, !c.isEmpty {
      // (A PDF or a sound has no picture here.)
      Text(c).font(.footnote).foregroundStyle(Theme.dim).fixedSize(horizontal: false, vertical: true)
        .frame(maxWidth: .infinity, alignment: .leading)
    }
  }
}

struct StepLine: View {
  let item: LiveItem
  let running: Bool
  var body: some View {
    HStack(spacing: 8) {
      Image(systemName: ToolLook.icon(item.tool)).font(.footnote).foregroundStyle(Theme.faint).iconSlot(18)
      Text(StepWords.phrase(tool: item.tool, target: item.target, running: running && item.ok == nil)).font(.subheadline).foregroundStyle(Theme.dim).lineLimit(2).multilineTextAlignment(.leading)
      Spacer(minLength: 4)
      if let d = item.diff { DiffCount(diff: d) }
      switch item.ok {
      case .some(false): Text("Failed").font(.caption.weight(.medium)).foregroundStyle(Theme.error)
      case .none where running: ProgressView().controlSize(.mini).tint(Theme.working)
      default: EmptyView()
      }
    }
    .frame(minHeight: 40).contentShape(Rectangle())
  }
}

struct DiffCount: View {
  let diff: Diff
  var body: some View {
    let l = lineDiff(diff.before, diff.after)
    let a = l.filter { $0.op == .add }.count, d = l.filter { $0.op == .del }.count
    HStack(spacing: 5) {
      if a > 0 { Text("+\(a)").foregroundStyle(Theme.doneText) }
      if d > 0 { Text("−\(d)").foregroundStyle(Theme.error) }
    }
    .font(.caption.monospacedDigit().weight(.medium))
  }
}

/// One step in full: the command or path as the Mac sent it, and an edit's change.
struct StepDetail: View {
  let item: LiveItem
  @Environment(\.dismiss) private var dismiss

  var body: some View {
    NavigationStack {
      ScrollView {
        VStack(alignment: .leading, spacing: 14) {
          HStack(spacing: 8) {
            Image(systemName: item.ok == false ? "xmark.circle.fill" : item.ok == true ? "checkmark.circle.fill" : "circle.dotted")
              .foregroundStyle(item.ok == false ? Theme.error : item.ok == true ? Theme.done : Theme.faint)
            Text(item.ok == false ? "Failed" : item.ok == true ? "Finished" : "Not finished").foregroundStyle(Theme.dim)
            if let n = item.steps { Text("· \(n) step\(n == 1 ? "" : "s")").foregroundStyle(Theme.faint) }
          }
          .font(.subheadline)
          if let d = item.diff {
            DiffView(diff: d, maxLines: 80)
          } else if !item.target.isEmpty {
            VStack(alignment: .leading, spacing: 0) {
              HStack {
                Text(StepWords.kind(item.tool) == .command ? "Command" : item.tool ?? "Step").font(.caption).foregroundStyle(Theme.faint)
                Spacer()
                CopyButton(text: item.target, label: "Copy")
              }
              Text(item.target).font(.footnote.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.bottom, 12)
                .accessibilityIdentifier("step.text")
            }
            .padding(.leading, 12).padding(.trailing, 2)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
          }
          if item.diff == nil { Text("Its output is on your Mac.").font(.footnote).foregroundStyle(Theme.faint) }
        }
        .padding(16)
      }
      .background(Theme.bg)
      .navigationTitle(StepWords.phrase(tool: item.tool, target: item.target, running: false))
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.accessibilityIdentifier("step.done") } }
    }
    .presentationDetents([.medium, .large])
  }
}

extension LiveItem {
  /// The summary without the tool's name ("Bash · echo hi" -> "echo hi").
  var target: String {
    let t = text ?? ""
    if let tool, t.hasPrefix("\(tool) · ") { return String(t.dropFirst(tool.count + 3)) }
    return t == tool ? "" : t
  }
}

/// While it works: the step it is on, its agents and the turn's clock, in one line above the field. A tap opens more.
struct ActivityLine: View {
  let live: ChatLive?
  let step: String?
  let name: String
  @State private var open = false

  private var words: String {
    if let s = live?.step ?? step {
      let (tool, target) = StepWords.split(s)
      return StepWords.phrase(tool: tool, target: target, running: true)
    }
    if live?.text?.isEmpty == false { return "\(name) is writing" }
    return live?.thinking == true ? "\(name) is thinking" : "\(name) is working"
  }

  var body: some View {
    let agents = live?.agents ?? []
    Button {
      UISelectionFeedbackGenerator().selectionChanged()
      open = true
    } label: {
      HStack(spacing: 8) {
        Pulse(color: Theme.working, size: 6)
        Ticker(text: words, font: .subheadline).accessibilityIdentifier("chat.live.step")
        Spacer(minLength: 4)
        if agents.contains(where: { !$0.done }) {
          Label("\(agents.filter { !$0.done }.count)", systemImage: "person.2").labelStyle(TightLabel()).font(.footnote).foregroundStyle(Theme.dim)
        }
        if let s = live?.tally?.since { Elapsed(since: s, font: .footnote.monospacedDigit(), color: Theme.dim) }
        Image(systemName: "chevron.up").font(.caption2.weight(.semibold)).foregroundStyle(Theme.faint)
      }
      .frame(minHeight: 34).contentShape(Rectangle())
    }
    .buttonStyle(PressStyle())
    .accessibilityIdentifier("chat.activity")
    .sheet(isPresented: $open) {
      NavigationStack {
        ScrollView {
          VStack(alignment: .leading, spacing: 18) {
            HStack(spacing: 18) {
              stat(live?.tally?.steps ?? 0, "step")
              stat(live?.tally?.edits ?? 0, "edit")
              if let s = live?.tally?.since { Elapsed(since: s, font: .title3.weight(.semibold).monospacedDigit(), color: Theme.text) }
            }
            if let s = live?.step ?? step {
              let (tool, target) = StepWords.split(s)
              VStack(alignment: .leading, spacing: 6) {
                Text("Now").font(.subheadline.weight(.semibold)).foregroundStyle(Theme.dim)
                Text(target.isEmpty ? tool : target).font(.footnote.monospaced()).foregroundStyle(Theme.text).textSelection(.enabled)
              }
            }
            if !agents.isEmpty { FanOut(agents: agents) }
          }
          .frame(maxWidth: .infinity, alignment: .leading).padding(16)
        }
        .background(Theme.bg)
        .navigationTitle("This turn").navigationBarTitleDisplayMode(.inline)
        .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { open = false } } }
      }
      .presentationDetents([.medium, .large])
    }
  }

  private func stat(_ n: Int, _ w: String) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 4) {
      Text("\(n)").font(.title3.weight(.semibold).monospacedDigit()).foregroundStyle(Theme.text)
      Text(n == 1 ? w : w + "s").font(.subheadline).foregroundStyle(Theme.dim)
    }
  }
}
