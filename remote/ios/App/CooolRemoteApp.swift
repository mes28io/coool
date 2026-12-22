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
