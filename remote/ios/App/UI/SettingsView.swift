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

        Section {
          Toggle("Haptics", isOn: $haptics).tint(Theme.done).accessibilityIdentifier("settings.haptics")
          Toggle("Sound", isOn: $sound).tint(Theme.done).accessibilityIdentifier("settings.sound")
        } header: { Text("When an agent needs you") } footer: {
          Text("Only while this app is open: it can't notify you when it's closed yet.")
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

  /// The technical side, for whoever looks for it.
  private var details: some View {
    Form {
      Section {
        Text("Messages between this iPhone and your Mac are end to end encrypted: the relay between them stores and forwards sealed messages it can't read. No account, no analytics, no other network calls.")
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

extension Bundle {
  var version: String { (infoDictionary?["CFBundleShortVersionString"] as? String) ?? "0" }
}
