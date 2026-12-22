// Starting a chat: what it should do comes first (the field is ready to type), then where, with what, and how it asks,
// each one line that is already filled in with the last choice or the Mac's default. The project is from the Mac's own
// list (never a path), the model what that CLI offers there, the mode one a phone may start in (never Bypass or full
// access: the Mac refuses anything else).

import RemoteProtocol
import SwiftUI

struct NewChatView: View {
  /// The project it opens for, by name.
  var preset: String? = nil
  let started: (String) -> Void
  @Environment(RemoteStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @State private var project: Project?
  @State private var cli: Cli = .claude
  @State private var model: String?
  @State private var mode: String?
  @State private var prompt = ""
  @State private var atts: [Attachment] = []
  @State private var voice = VoiceCapture()
  @State private var voiceNote: String?
  @State private var busy = false
  @State private var error: String?
  @State private var loaded = false
  @State private var choosing = false
  @FocusState private var typing: Bool

  private var opts: StartOptions.PerCli? { store.options?[cli] }
  private var hasPrompt: Bool { !prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || !atts.isEmpty }

  var body: some View {
    NavigationStack {
      VStack(spacing: 0) {
        Divider().overlay(Theme.border)
        LinkNote()
        ScrollView {
          VStack(alignment: .leading, spacing: 18) {
            promptBox
            choices
            if !store.recents.isEmpty { recents }
            #if DEBUG
              if ProcessInfo.processInfo.arguments.contains("--e2e-image") {
                // Test only: asks the Mac for a mode a phone may not use, to see it refused end to end.
                Button("Test: ask for Bypass") { Task { await start(force: "bypassPermissions") } }
                  .font(.footnote).foregroundStyle(Theme.faint)
                  .accessibilityIdentifier("new.forbidden")
              }
            #endif
          }
          .padding(16)
        }
        .scrollDismissesKeyboard(.interactively)
        VStack(spacing: 10) {
          if let error { ErrorLine(text: error) { self.error = nil }.accessibilityIdentifier("new.error") }
          Button { Task { await start() } } label: {
            HStack(spacing: 8) {
              if busy { ProgressView().tint(Theme.onPrimary) }
              let words = busy ? (atts.isEmpty ? "Starting on your Mac" : "Sending to your Mac") : project.map { "Start in \($0.name)" } ?? "Choose a project"
              // A long name is whole in the Project row; cut in a button it only looks broken.
              ViewThatFits(in: .horizontal) { Text(words).lineLimit(1).fixedSize(); Text("Start the chat").lineLimit(1) }.padding(.horizontal, 14)
            }
          }
          .buttonStyle(PrimaryButtonStyle())
          .disabled(busy || project == nil || !hasPrompt || voice.phase != .idle)
          .accessibilityIdentifier("new.start")
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
        .background(Theme.bg.ignoresSafeArea(edges: .bottom))
        .overlay(alignment: .top) { Divider().overlay(Theme.border) }
      }
      .background(Theme.bg)
      .flatBar()
      .navigationTitle("New chat")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() } } }
      .navigationDestination(isPresented: $choosing) {
        ProjectPicker(projects: orderedProjects, current: project) { p in
          project = p
          choosing = false
        }
      }
      .interactiveDismissDisabled(busy)
      .onChange(of: prompt) { _, t in
        Drafts.set("new", t)
        if t.isEmpty { voiceNote = nil }
      }
      .onChange(of: store.projects) { _, _ in choose() }
      .onChange(of: store.options) { _, _ in if mode == nil { mode = opts?.mode } }
      .task {
        guard !loaded else { return }
        loaded = true
        prompt = Drafts.get("new")
        if let r = store.recents.first {
          cli = r.cli
          // A model or mode the Mac no longer offers isn't kept.
          if store.options?[r.cli]?.models.contains(where: { $0.id == r.model }) == true { model = r.model }
          if store.options?[r.cli]?.modes.contains(where: { $0.id == r.mode }) == true { mode = r.mode }
        }
        choose()
        if mode == nil { mode = opts?.mode }
        typing = true
        await store.refresh()
      }
    }
  }

  // ---------------------------------------------------------------- what it should do

  @ViewBuilder private var promptBox: some View {
    VStack(alignment: .leading, spacing: 8) {
      if voice.phase != .idle {
        RecordingBar(voice: voice, done: { Task { await finishVoice() } }, cancel: { voice.cancel() })
      } else {
        TextField("What should it do?", text: $prompt, axis: .vertical)
          .lineLimit(3...9).focused($typing)
          .accessibilityLabel("Prompt")
          .accessibilityIdentifier("new.prompt")
          .padding(.horizontal, 14).padding(.top, 13)
        if !atts.isEmpty { AttachStrip(atts: $atts).padding(.horizontal, 12) }
        HStack(spacing: 0) {
          AttachSources(atts: $atts, error: $error, compact: true)
          Spacer(minLength: 0)
          if store.macMinor >= 2 || store.demo {
            MicButton(voice: voice, start: { typing = false; Task { if let e = await voice.start() { error = e } } }, finish: { Task { await finishVoice() } })
          }
        }
        .padding(.horizontal, 6).padding(.bottom, 4)
      }
    }
    .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    if let v = voiceNote { Label(v, systemImage: "waveform").labelStyle(TightLabel()).font(.caption).foregroundStyle(Theme.dim) }
  }

  // ---------------------------------------------------------------- where, with what, how

  private var choices: some View {
    VStack(spacing: 0) {
      if store.projects.isEmpty {
        Text(store.live ? "Your Mac hasn't shared any project folders yet. Open a folder in coool on the Mac first." : "Your projects show here once your Mac answers.")
          .font(.subheadline).foregroundStyle(Theme.dim).padding(14).frame(maxWidth: .infinity, alignment: .leading)
      } else {
        Button { typing = false; choosing = true } label: { line("Project", project?.name ?? "Choose", "chevron.right") }
          .buttonStyle(PressStyle())
          .accessibilityIdentifier("new.project")
      }
      Divider().overlay(Theme.border).padding(.leading, 14)
      Menu {
        Picker("Agent", selection: $cli) { ForEach(Cli.allCases, id: \.self) { c in Text(c.label).tag(c) } }
      } label: { line("Agent", cli.label) }
        .accessibilityIdentifier("new.cli")
        .onChange(of: cli) { old, new in
          guard old != new else { return }
          if store.options?[new]?.models.contains(where: { $0.id == model }) != true { model = nil }
          if store.options?[new]?.modes.contains(where: { $0.id == mode }) != true { mode = opts?.mode }
        }
      if let o = opts {
        Divider().overlay(Theme.border).padding(.leading, 14)
        let standard = "Default\(o.model.map { id in " (\(o.models.first { $0.id == id }?.label ?? modelName(id)))" } ?? "")"
        Menu {
          Picker("Model", selection: $model) {
            Text(standard).tag(String?.none)
            ForEach(o.models) { m in Text(m.label).tag(String?.some(m.id)) }
          }
        } label: { line("Model", model.flatMap { id in o.models.first { $0.id == id }?.label } ?? standard) }
          .accessibilityIdentifier("new.model")
        Divider().overlay(Theme.border).padding(.leading, 14)
        Menu {
          Picker("How it works", selection: Binding(get: { mode ?? o.mode ?? "" }, set: { mode = $0 })) {
            ForEach(o.modes) { m in Text(m.label).tag(m.id) }
          }
          Text("Bypass and full access can only be chosen on the Mac.")
        } label: { line("Permissions", MetaRow.short(mode ?? o.mode ?? "", o.modes.first { $0.id == (mode ?? o.mode) }?.label)) }
          .accessibilityIdentifier("new.mode")
      }
    }
    .background(Theme.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 16, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
  }

  private func line(_ k: String, _ v: String, _ icon: String = "chevron.up.chevron.down") -> some View {
    HStack(spacing: 8) {
      Text(k).foregroundStyle(Theme.dim).fixedSize()
      Spacer(minLength: 8)
      Text(v).foregroundStyle(Theme.text).lineLimit(2).multilineTextAlignment(.trailing).padding(.vertical, 8)
      Image(systemName: icon).font(.caption.weight(.semibold)).foregroundStyle(Theme.faint)
    }
    .font(.body)
    .padding(.horizontal, 14).frame(minHeight: 48).contentShape(Rectangle())
    .accessibilityElement(children: .combine)
  }

  private var recents: some View {
    VStack(alignment: .leading, spacing: 4) {
      SectionTitle("Recent prompts")
      ForEach(Array(store.recents.prefix(5).enumerated()), id: \.element.id) { i, r in
        Button { fill(r) } label: {
          VStack(alignment: .leading, spacing: 2) {
            Text(r.text).font(.subheadline).foregroundStyle(Theme.text).lineLimit(2).multilineTextAlignment(.leading)
            Text(r.projectName).font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
          }
          .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading).padding(.horizontal, 4).padding(.vertical, 4).contentShape(Rectangle())
        }
        .buttonStyle(PressStyle())
        .accessibilityHint("Puts it in the prompt")
        .accessibilityIdentifier("new.recent|\(i)")
      }
    }
  }

  /// The project asked for, else the last one used, else the only one.
  private func choose() {
    guard project == nil || !store.projects.contains(project!) else { return }
    project = store.projects.first { $0.name == preset }
      ?? (preset == nil ? store.recents.lazy.compactMap { r in store.projects.first { $0.id == r.project } }.first : nil)
      ?? (store.projects.count == 1 ? store.projects[0] : nil)
  }

  private var orderedProjects: [Project] {
    let recent = store.recents.map(\.project)
    return store.projects.sorted { a, b in
      let ia = recent.firstIndex(of: a.id) ?? Int.max, ib = recent.firstIndex(of: b.id) ?? Int.max
      return ia != ib ? ia < ib : a.name < b.name
    }
  }

  private func fill(_ r: RemoteStore.Recent) {
    UISelectionFeedbackGenerator().selectionChanged()
    prompt = r.text
    cli = r.cli
    project = store.projects.first { $0.id == r.project } ?? project
    let o = store.options?[r.cli]
    model = o?.models.contains { $0.id == r.model } == true ? r.model : nil
    mode = o?.modes.contains { $0.id == r.mode } == true ? r.mode : o?.mode
  }

  private func finishVoice() async {
    guard let audio = voice.finish() else { return }
    voice.phase = .transcribing
    do {
      let r = try await store.transcribe(audio, session: nil)
      voice.phase = .idle
      guard r.heard == "words", !r.text.isEmpty else {
        error = "Didn't catch any words. Try again a little closer."
        return
      }
      prompt = prompt.isEmpty ? r.text : "\(prompt) \(r.text)"
      voiceNote = "Transcribed on your Mac. Check it, then start."
    } catch {
      voice.phase = .idle
      self.error = error.localizedDescription
    }
  }

  private func start(force: String? = nil) async {
    guard let project, store.projects.contains(project) else { return }
    busy = true
    error = nil
    typing = false
    defer { busy = false }
    let p = store.pairing
    var ids: [String] = []
    if !atts.isEmpty {
      do { ids = try await store.upload(atts, for: p) } catch {
        self.error = error.localizedDescription
        return
      }
    }
    let text = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
    // Only what the Mac offered; a Mac that sent no options gets the old start (its default model and mode).
    let m = store.options == nil ? nil : model
    let md = force ?? (store.options == nil ? nil : (mode ?? opts?.mode))
    let r = await store.perform(.start(project, cli, text: text, model: m, mode: md, attachments: ids), timeout: 65, for: p)
    switch r {
    case .success(let res) where res.ok:
      guard let s = res.session else { error = "Your Mac started the chat but didn't say which."; return }
      store.started(s, project: project.name, cli: cli, mode: res.mode ?? "", text: text, attachments: atts)
      store.remember(.init(text: text, project: project.id, projectName: project.name, cli: cli, model: m, mode: md, at: Date().timeIntervalSince1970))
      UINotificationFeedbackGenerator().notificationOccurred(.success)
      Drafts.set("new", "")
      started(s)
    case .success(let res):
      UINotificationFeedbackGenerator().notificationOccurred(.error)
      error = RemoteStore.refusal(res.error, "Your Mac refused to start the chat.")
    case .failure(let e): error = e.localizedDescription
    }
  }
}

/// The Mac's projects, the recently used first, to search.
struct ProjectPicker: View {
  let projects: [Project]
  let current: Project?
  let pick: (Project) -> Void
  @State private var q = ""

  var body: some View {
    let found = projects.filter { q.isEmpty || $0.name.localizedCaseInsensitiveContains(q) }
    List {
      ForEach(found) { p in
        Button {
          UISelectionFeedbackGenerator().selectionChanged()
          pick(p)
        } label: {
          HStack {
            Text(p.name).foregroundStyle(Theme.text)
            Spacer()
            if p == current { Image(systemName: "checkmark").font(.body.weight(.semibold)).foregroundStyle(Theme.text) }
          }
          .contentShape(Rectangle())
        }
        .accessibilityAddTraits(p == current ? .isSelected : [])
        .accessibilityIdentifier("new.project|\(p.name)")
      }
      .listRowBackground(Theme.card)
      if found.isEmpty { Text("No project called “\(q)”").foregroundStyle(Theme.dim).listRowBackground(Color.clear) }
    }
    .scrollContentBackground(.hidden)
    .background(Theme.bg)
    .searchable(text: $q, placement: .navigationBarDrawer(displayMode: projects.count > 8 ? .always : .automatic), prompt: "Search projects")
    .navigationTitle("Project")
    .navigationBarTitleDisplayMode(.inline)
  }
}
