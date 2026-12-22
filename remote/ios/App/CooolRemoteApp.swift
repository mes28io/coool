import RemoteProtocol
import SwiftUI

@main
struct CooolRemoteApp: App {
  @State private var store: RemoteStore
  @Environment(\.scenePhase) private var scenePhase
  @UIApplicationDelegateAdaptor(AppDelegate.self) private var delegate

  init() {
    #if DEBUG
      let args = ProcessInfo.processInfo.arguments
      if args.contains("--reset") {
        Vault.forget()
        for k in UserDefaults.standard.dictionaryRepresentation().keys where k.hasPrefix("draft.") || k.hasPrefix("push.") || ["unsent", "seenAt", "alwaysMac"].contains(k) { UserDefaults.standard.removeObject(forKey: k) }
      }
      if let i = args.firstIndex(of: "--demo"), i + 1 < args.count {
        let s = Demo.store(args[i + 1])
        AppDelegate.store = s
        _store = State(initialValue: s)
        return
      }
    #endif
    let s = RemoteStore()
    AppDelegate.store = s
    _store = State(initialValue: s)
  }

  var body: some Scene {
    WindowGroup {
      RootView()
        .environment(store)
        .tint(Theme.text)
        .onOpenURL { url in
          // A `coool://pair?...` link opened from the Camera app or elsewhere.
          if store.phase != .paired { store.pair(text: url.absoluteString, name: UserDefaults.standard.string(forKey: "deviceName") ?? "iPhone") }
        }
    }
    .onChange(of: scenePhase, initial: true) { _, p in
      // Only leaving closes the link: a permission alert or the control centre makes the app inactive, not gone.
      if p == .active { store.setActive(true) } else if p == .background { store.setActive(false) }
    }
  }
}

struct RootView: View {
  @Environment(RemoteStore.self) private var store
  var body: some View {
    ZStack {
      Theme.bg.ignoresSafeArea()
      switch store.phase {
      case .locked: LockedView().transition(.opacity)
      case .unpaired: PairingView().transition(.opacity)
      case .claiming: ClaimView().transition(.opacity)
      case .paired: SessionsView().transition(.opacity)
      }
    }
    // Behind the keyboard's round corners too.
    .background { Theme.bg.ignoresSafeArea(.all) }
    .animation(Theme.calm, value: store.phase)
  }
}

/// The pairing's keys can't be read yet: not the pairing page, which would say there is none.
struct LockedView: View {
  @Environment(RemoteStore.self) private var store
  @State private var sure = false

  var body: some View {
    EmptyState(icon: "lock", title: "Can't open your pairing yet", hint: "This iPhone isn't giving out its keys just now. Nothing was deleted. It's tried again by itself.") {
      VStack(spacing: 10) {
        Button("Try again") { store.unlocked() }.buttonStyle(SecondaryButtonStyle()).accessibilityIdentifier("locked.again")
        Button("Pair again\u{2026}") { sure = true }.font(.footnote).foregroundStyle(Theme.dim).frame(minHeight: 40).accessibilityIdentifier("locked.pair")
      }
    }
    .confirmationDialog("Pair again?", isPresented: $sure, titleVisibility: .visible) {
      Button("Forget this pairing", role: .destructive) { store.giveUpLocked() }
    } message: {
      Text("The pairing, your drafts and messages that weren't sent are deleted from this iPhone.")
    }
  }
}
