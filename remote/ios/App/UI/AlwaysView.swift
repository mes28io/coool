// "Always allow" from the phone: turning it on (Settings, or the line under a request), and choosing one of the lasting
// permissions the Mac offers for a request. Never the first thing offered: it is behind a quiet line, says what it
// changes and where before Face ID or Touch ID, and nothing is chosen for the person when there is a choice.

import RemoteProtocol
import SwiftUI

extension AlwaysAllow {
  static var glyph: String { biometry == "Face ID" ? "faceid" : "touchid" }
}

/// Where it stands, and the one thing to do about it.
struct AlwaysPage: View {
  @Environment(RemoteStore.self) private var store

  var body: some View {
    let a = store.always
    ScrollView {
      VStack(alignment: .leading, spacing: 18) {
        if let t = a.trouble { ErrorLine(text: t) { a.trouble = nil }.accessibilityIdentifier("always.trouble") }
        switch a.standing {
        case .oldMac:
          head("Your Mac needs a newer coool", "Update coool on your Mac to use this. Until then, \u{201C}always allow\u{201D} is in coool there. Allow once and Deny work from here as before.")
        case .noBiometrics:
          head("\(AlwaysAllow.biometry) isn't ready", "Always allow is signed with \(AlwaysAllow.biometry). Set it up in the iPhone's Settings, and check that coool Remote may use it.")
          Button("Open iPhone Settings") { openSettings() }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("always.settings")
        case .unreadable:
          head("The key can't be read just now", "It's still on this iPhone, and nothing changed. Unlock the iPhone, or try again in a moment.")
          Button("Try again") { a.check() }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("always.again")
        case .off:
          about
          Button("Turn on") { Task { await a.turnOn() } }.buttonStyle(PrimaryButtonStyle()).accessibilityIdentifier("always.on")
        case .asking, .scanning:
          about
          Button {} label: {
            HStack(spacing: 10) { ProgressView().tint(Theme.text); Text(a.standing == .asking ? "Asking your Mac" : "Waiting for \(AlwaysAllow.biometry)") }
          }
          .buttonStyle(SecondaryButtonStyle()).disabled(true).accessibilityIdentifier("always.busy")
        case .waiting(let code?):
          head("Now allow it on your Mac", "In coool on your Mac, open Settings > Remote. Check that it shows this code, then click Allow.")
          Text("\(code.prefix(3)) \(code.suffix(3))")
            .font(.system(size: 44, weight: .semibold, design: .rounded).monospacedDigit()).foregroundStyle(Theme.text)
            .minimumScaleFactor(0.6).lineLimit(1)
            .frame(maxWidth: .infinity, minHeight: 96)
            .background(Theme.card, in: RoundedRectangle(cornerRadius: 16, style: .continuous))
            .accessibilityLabel("Code \(code.map(String.init).joined(separator: " "))")
            .accessibilityIdentifier("always.code")
          HStack(spacing: 8) { ProgressView().controlSize(.small).tint(Theme.dim); Text("Waiting for your Mac") }.font(.subheadline).foregroundStyle(Theme.dim)
          Text("If the codes differ, don't allow it.").font(.subheadline).foregroundStyle(Theme.dim)
          Button("Cancel") { Task { await a.turnOff() } }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("always.cancel")
        case .waiting(nil):
          head("Not finished", "Your Mac was asked, but this app was closed since, and the code is gone. Start again to get a new one.")
          Button("Start again") { Task { await a.turnOn() } }.buttonStyle(PrimaryButtonStyle()).accessibilityIdentifier("always.on")
          Button("Cancel") { Task { await a.turnOff() } }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("always.cancel")
        case .on:
          head("On for this iPhone", "Requests that can be remembered have an \u{201C}Always allow\u{201D} line. You see what it covers first, and each one needs \(AlwaysAllow.biometry).", icon: "checkmark.circle.fill")
          Button("Turn off") { Task { await a.turnOff() } }.buttonStyle(SecondaryButtonStyle(ink: Theme.error)).accessibilityIdentifier("always.off")
          Text("What you allowed before stays allowed. To undo that, use coool on your Mac.").font(.footnote).foregroundStyle(Theme.faint)
        }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
      .padding(16)
      .animation(Theme.settle, value: a.standing)
    }
    .background(Theme.bg)
    .navigationTitle("Always allow")
    .navigationBarTitleDisplayMode(.inline)
    .flatBar()
    .onAppear { a.check() }
  }

  @ViewBuilder private var about: some View {
    head("Always allow from this iPhone", "Make lasting permissions here too, as \u{201C}Always allow\u{201D} does on your Mac.")
    VStack(alignment: .leading, spacing: 12) {
      point(AlwaysAllow.glyph, "Every one needs \(AlwaysAllow.biometry). The passcode isn't enough.")
      point("laptopcomputer", "You turn it on once, with a click on your Mac.")
      point("hand.raised", "Deny and Allow once don't change.")
    }
  }

  private func head(_ t: String, _ s: String, icon: String? = nil) -> some View {
    VStack(alignment: .leading, spacing: 6) {
      HStack(alignment: .firstTextBaseline, spacing: 8) {
        if let icon { Image(systemName: icon).foregroundStyle(Theme.done).accessibilityHidden(true) }
        Text(t).foregroundStyle(Theme.text).accessibilityAddTraits(.isHeader)
      }
      .font(.title3.weight(.semibold))
      Text(s).font(.subheadline).foregroundStyle(Theme.dim).fixedSize(horizontal: false, vertical: true)
    }
  }

  private func point(_ icon: String, _ t: String) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 10) {
      Image(systemName: icon).font(.subheadline).foregroundStyle(Theme.dim).iconSlot(24).accessibilityHidden(true)
      Text(t).font(.subheadline).foregroundStyle(Theme.text).fixedSize(horizontal: false, vertical: true)
    }
  }
}

@MainActor func openSettings() {
  if let u = URL(string: UIApplication.openSettingsURLString) { UIApplication.shared.open(u) }
}

/// The lasting permissions the Mac offers for one request.
struct AlwaysSheet: View {
  /// The request as it was when this opened: what the person read.
  let read: Need
  let done: (AlwaysRule) -> Void
  @Environment(RemoteStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @State private var pick: String?
  @State private var busy = false
  @State private var error: String?

  var body: some View {
    // As it is now: after a refusal the Mac sends the request again, with a new nonce. Anything else that changed makes
    // it another request (a CLI can use an id again), which must be read before it is signed.
    let now = store.needs.first { $0.id == read.id }
    let need = now?.digest == read.digest && now?.always == read.always ? now : nil
    let rules = need?.always ?? []
    let rule = rules.count == 1 ? rules.first : rules.first { $0.id == pick }
    NavigationStack {
      ScrollView {
        VStack(alignment: .leading, spacing: 12) {
          if let c = need?.command {
            Text(c).font(.footnote.monospaced()).foregroundStyle(Theme.dim).lineLimit(3).accessibilityIdentifier("always.command")
          }
          ForEach(rules) { r in row(r, on: r == rule, single: rules.count == 1) }
          if !busy, rules.isEmpty { Text(now == nil ? "This was answered or withdrawn on your Mac." : "This request changed on your Mac. Close this and look at it again.").font(.subheadline).foregroundStyle(Theme.dim) }
        }
        .padding(16)
      }
      .safeAreaInset(edge: .bottom, spacing: 0) {
        VStack(spacing: 10) {
          if let error { ErrorLine(text: error) { self.error = nil }.accessibilityIdentifier("always.error") }
          Button { if let need, let rule { Task { await sign(need, rule) } } } label: {
            HStack(spacing: 8) {
              if busy { ProgressView().tint(Theme.onPrimary) } else { Image(systemName: AlwaysAllow.glyph) }
              Text(rule == nil ? "Choose one" : "Always allow with \(AlwaysAllow.biometry)").lineLimit(1).minimumScaleFactor(0.8)
            }
          }
          .buttonStyle(PrimaryButtonStyle())
          .disabled(rule == nil || busy)
          .accessibilityIdentifier("always.sign")
        }
        .padding(.horizontal, 16).padding(.vertical, 12)
        .background(Theme.card.ignoresSafeArea(edges: .bottom))
        .overlay(alignment: .top) { Divider().overlay(Theme.border) }
      }
      .background(Theme.bg)
      .navigationTitle("Always allow")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .cancellationAction) { Button("Cancel") { dismiss() }.disabled(busy).accessibilityIdentifier("always.close") } }
    }
    .interactiveDismissDisabled(busy)
  }

  private func row(_ r: AlwaysRule, on: Bool, single: Bool) -> some View {
    Button {
      guard !single, !busy else { return }
      UISelectionFeedbackGenerator().selectionChanged()
      withAnimation(Theme.calm) { pick = r.id }
    } label: {
      HStack(alignment: .top, spacing: 10) {
        if !single { Image(systemName: on ? "largecircle.fill.circle" : "circle").foregroundStyle(on ? Theme.text : Theme.faint).padding(.top, 1) }
        VStack(alignment: .leading, spacing: 6) {
          Text(Self.words(r.label)).font(.body.weight(.medium)).foregroundStyle(Theme.text)
          if !r.detail.isEmpty { Text(Self.words(r.detail)).font(.subheadline).foregroundStyle(Theme.dim) }
          Label(Self.scope(r.scope), systemImage: r.scope == "user" ? "globe" : r.scope == "project" ? "folder" : "bubble.left").font(.footnote.weight(.medium)).foregroundStyle(r.scope == "user" ? Theme.needsText : Theme.dim)
          ForEach(r.rules, id: \.self) { x in Text(x).font(.footnote.monospaced()).foregroundStyle(Theme.text) }
          if let f = r.file, !f.isEmpty { Text("Saved in \(f)").font(.footnote).foregroundStyle(Theme.faint) }
        }
        .fixedSize(horizontal: false, vertical: true)
        Spacer(minLength: 0)
      }
      .multilineTextAlignment(.leading)
      .padding(14)
      .background(on && !single ? Theme.raised : Theme.card, in: RoundedRectangle(cornerRadius: 14, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(on && !single ? Theme.text.opacity(0.55) : Theme.border, lineWidth: on && !single ? 1.2 : 0.5))
    }
    .buttonStyle(PressStyle())
    .accessibilityAddTraits(on ? .isSelected : [])
    .accessibilityIdentifier("always.rule|\(r.id)")
  }

  /// The Mac's words exactly as they are signed: only one pair of backticks becomes a code style. (As Markdown, a
  /// `*` in a rule could vanish.)
  static func words(_ s: String) -> AttributedString {
    let p = s.components(separatedBy: "`")
    guard p.count == 3 else { return AttributedString(s) }
    var c = AttributedString(p[1])
    c.inlinePresentationIntent = .code
    return AttributedString(p[0]) + c + AttributedString(p[2])
  }

  static func scope(_ s: String) -> String {
    switch s {
    case "chat": "This chat only"
    case "project": "This project"
    case "user": "Every project on your Mac"
    default: s.capitalized
    }
  }

  private func sign(_ n: Need, _ r: AlwaysRule) async {
    busy = true
    error = nil
    let o = await store.always.answer(n, r)
    busy = false
    switch o {
    case .done:
      done(r)
      dismiss()
    case .cancelled: break
    case .failed(let why): error = why
    }
  }
}
