import RemoteProtocol
import SwiftUI

struct SettingsView: View {
  @Environment(RemoteStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @AppStorage("haptics") private var haptics = true
  @AppStorage("sound") private var sound = false
  @State private var confirmUnpair = false

  var body: some View {
    NavigationStack {
      Form {
        if let m = store.mac {
          Section {
            row("Mac", store.macOnline() ? "Online" : "Offline, seen \(ago(store.macLastSeen))")
            row("This iPhone", m.name)
            row("Paired", Date(timeIntervalSince1970: TimeInterval(m.pairedAt) / 1000).formatted(date: .abbreviated, time: .shortened))
          } header: { Text("Connection") }
            .listRowBackground(Theme.card)
        }

        PushSection().listRowBackground(Theme.card)

        Section {
          NavigationLink { AlwaysPage() } label: { LabeledContent("Always allow") { Text(alwaysWords).foregroundStyle(Theme.dim) } }
            .accessibilityIdentifier("settings.always")
        } header: { Text("Permissions") } footer: {
          Text("Lasting permissions from this iPhone, signed with \(AlwaysAllow.biometry).")
        }
        .listRowBackground(Theme.card)

        Section {
          Toggle("Haptics", isOn: $haptics).tint(Theme.done).accessibilityIdentifier("settings.haptics")
          Toggle("Sound", isOn: $sound).tint(Theme.done).accessibilityIdentifier("settings.sound")
        } header: { Text("While the app is open") } footer: {
          Text("When an agent needs you.")
        }
        .listRowBackground(Theme.card)

        Section {
          Button("Unpair this iPhone", role: .destructive) { confirmUnpair = true }
            .accessibilityIdentifier("settings.unpair")
        } footer: {
          Text("Forgets the Mac and this iPhone's keys. Remove the iPhone on the Mac too, in Settings > Remote.")
        }
        .listRowBackground(Theme.card)

        Section {
          NavigationLink { details } label: { Text("About and privacy") }.accessibilityIdentifier("settings.details")
        }
        .listRowBackground(Theme.card)
      }
      .scrollContentBackground(.hidden)
      .background(Theme.bg)
      .navigationTitle("Settings")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() }.accessibilityIdentifier("settings.done") } }
      .confirmationDialog("Unpair this iPhone?", isPresented: $confirmUnpair, titleVisibility: .visible) {
        Button("Unpair", role: .destructive) {
          dismiss()
          store.unpair()
        }
      } message: {
        Text("You'll need to scan a new code from your Mac to use Remote again.")
      }
    }
  }

  private var alwaysWords: String {
    switch store.always.standing {
    case .on: "On"
    case .waiting, .asking, .scanning: "Waiting for your Mac"
    case .oldMac: "Needs an update"
    case .unreadable: "Not available now"
    case .off, .noBiometrics: "Off"
    }
  }

  /// The technical side, for whoever looks for it.
  private var details: some View {
    Form {
      Section {
        Text("Messages between this iPhone and your Mac are end to end encrypted: the relay between them stores and forwards sealed messages it can't read. No account, no analytics.\n\nNotifications, if you turn them on, go through Apple. They say only that a chat needs you or has finished, never which one or what about.\n\nThe key for always allow is made in this iPhone's Secure Enclave, can't leave it, and works only with \(AlwaysAllow.biometry).")
          .font(.subheadline).foregroundStyle(Theme.dim)
      }
      .listRowBackground(Theme.card)
      Section {
        row("Version", Bundle.main.version)
        row("Protocol", "\(Remote.version).\(Remote.minor), Mac \(Remote.version).\(store.macMinor)")
        if let m = store.mac {
          row("Relay", URL(string: m.relay)?.host() ?? m.relay)
          row("Mac ID", String(m.macId.prefix(8)))
        }
        if let u = URL(string: "https://github.com/mes28io/coool") { Link("Source code on GitHub", destination: u).foregroundStyle(Theme.working) }
      }
      .listRowBackground(Theme.card)
    }
    .scrollContentBackground(.hidden)
    .background(Theme.bg)
    .navigationTitle("About and privacy")
    .navigationBarTitleDisplayMode(.inline)
  }

  private func row(_ k: String, _ v: String) -> some View {
    LabeledContent(k) { Text(v).foregroundStyle(Theme.dim).multilineTextAlignment(.trailing) }
  }
}

/// Notifications while the app is closed: one switch, what they are about, and in a sentence why they don't come.
struct PushSection: View {
  @Environment(RemoteStore.self) private var store

  var body: some View {
    let p = store.push
    Section {
      if p.oldMac {
        Text("Notifications").foregroundStyle(Theme.faint)
      } else {
        Toggle(isOn: Binding(get: { p.wanted || p.state == .working }, set: { on in Task { if on { await p.turnOn() } else { await p.turnOff() } } })) {
          HStack(spacing: 8) {
            Text("Notifications")
            if p.state == .working { ProgressView().controlSize(.small).tint(Theme.dim) }
          }
        }
        .tint(Theme.done).accessibilityIdentifier("settings.push")
        if p.wanted, p.state == .on || p.state == .working {
          Toggle("A chat needs you", isOn: Binding(get: { p.needs }, set: { v in Task { await p.choose(needs: v) } })).tint(Theme.done).accessibilityIdentifier("settings.push.needs")
          Toggle("A chat finished", isOn: Binding(get: { p.done }, set: { v in Task { await p.choose(done: v) } })).tint(Theme.done).accessibilityIdentifier("settings.push.done")
        }
        if p.state == .denied {
          Button("Open iPhone Settings") { openSettings() }.foregroundStyle(Theme.text).accessibilityIdentifier("settings.push.ios")
        }
      }
    } header: { Text("While the app is closed") } footer: {
      Text(words).accessibilityIdentifier("settings.push.words")
    }
  }

  private var words: String {
    let p = store.push
    if p.oldMac { return "Your Mac needs a newer coool to send notifications. Until then, open the app to see what needs you." }
    return switch p.state {
    case .off, .working: "They say only that a chat needs you or finished, not which one."
    case .on: p.needs || p.done ? "They say only that a chat needs you or finished, not which one." : "Both are off, so nothing will come."
    case .denied: "Notifications for coool Remote are off in the iPhone's Settings. Turn them on there first."
    case .unavailable: "Notifications aren't available yet. Leave this on and they'll start once they are."
    case .unsigned: "This build of the app can't receive notifications."
    case .unreached: "Couldn't set them up: no connection. It's tried again when there is one."
    }
  }
}

extension Bundle {
  var version: String { (infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0" }
}
