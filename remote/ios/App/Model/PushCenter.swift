// Notifications while the app is closed (docs/REMOTE.md "Push notifications"): off until the person turns them on here,
// which is the only time iOS is asked for permission. The relay is given this phone's token; the Mac decides when to
// send, and the notification says only "A chat needs you" or "A chat finished".

import Foundation
import Observation
import RemoteProtocol
import UIKit
import UserNotifications

@MainActor
@Observable
final class PushCenter {
  enum State: Equatable {
    case off
    case working
    case on
    /// iOS doesn't let the app notify: only the person can change that, in iOS Settings.
    case denied
    /// The relay can't send yet (no key from Apple there, or a relay from before this).
    case unavailable
    /// iOS gave this build no token (it isn't signed for notifications).
    case unsigned
    /// Couldn't reach the relay: tried again with the next connection.
    case unreached
  }

  private(set) var state = State.off
  /// The person turned it on (and hasn't turned it off), whatever stands in the way.
  private(set) var wanted: Bool { didSet { keep(wanted, "push.on") } }
  private(set) var needs: Bool { didSet { keep(needs, "push.needs") } }
  private(set) var done: Bool { didSet { keep(done, "push.done") } }

  @ObservationIgnored private var token: Data?
  /// "Off" the relay hasn't taken yet.
  @ObservationIgnored private var owesOff: Bool { didSet { keep(owesOff, "push.owesOff") } }
  /// Raised by every turn of the switch and every registration: what was awaited before is out of date.
  @ObservationIgnored private var asked = 0
  @ObservationIgnored private var registering = false
  @ObservationIgnored private unowned let store: RemoteStore

  init(_ store: RemoteStore) {
    self.store = store
    wanted = false
    needs = true
    done = true
    owesOff = false
    load()
  }

  /// What was chosen for the pairing in force. (Again when its keys could only be read later: while they can't, nothing
  /// is changed.)
  func load() {
    guard store.phase != .locked else { return }
    // Consent is to one Mac, from one pairing: under another (or a backup's settings without the keys) it is off.
    let d = UserDefaults.standard, owner = Self.owner(store.mac)
    let real = !store.demo && owner != nil && d.string(forKey: "push.for") == owner
    let on = real && d.bool(forKey: "push.on"), owes = real && d.bool(forKey: "push.owesOff")
    let n = real ? d.object(forKey: "push.needs") as? Bool ?? true : true, f = real ? d.object(forKey: "push.done") as? Bool ?? true : true
    wanted = on
    needs = n
    done = f
    owesOff = owes
    if wanted { state = .working }
  }

  private static func owner(_ m: PairedMac?) -> String? { m.map { "\($0.macId)/\($0.deviceId)" } }

  private func keep(_ v: Bool, _ k: String) { if !store.demo { UserDefaults.standard.set(v, forKey: k) } }

  /// The Mac's coool is from before notifications: it would never send one.
  var oldMac: Bool { store.macMinor > 0 && store.macMinor < 3 }

  // ---------------------------------------------------------------- the switch

  func turnOn() async {
    guard store.mac != nil else { return }
    state = .working
    asked += 1
    let p = store.pairing, n = asked
    // The one place iOS is asked. (It shows its question once; afterwards this only says what was chosen.)
    let ok = await authorize(true)
    // The question can stay up for long: turned off, or paired with another Mac, meanwhile.
    guard store.pairing == p, asked == n else { return }
    guard ok else {
      state = .denied
      return
    }
    if !store.demo { UserDefaults.standard.set(Self.owner(store.mac), forKey: "push.for") }
    wanted = true
    owesOff = false
    register()
    await sendPrefs()
  }

  func turnOff() async {
    wanted = false
    asked += 1
    registering = false
    state = .off
    guard !store.demo else { return }
    // Nothing arrives from here on, whatever the relay does.
    UIApplication.shared.unregisterForRemoteNotifications()
    owesOff = true
    await send(nil)
  }

  func choose(needs: Bool? = nil, done: Bool? = nil) async {
    if let needs { self.needs = needs }
    if let done { self.done = done }
    await sendPrefs()
  }

  private func sendPrefs() async { _ = try? await store.send(.pushPrefs(needs: needs, done: done)) }

  /// Whether iOS lets the app notify, asking the person if told to. (Tests answer it themselves.)
  @ObservationIgnored lazy var authorize: (_ ask: Bool) async -> Bool = { [demo = store.demo] ask in
    #if DEBUG
      if demo, Demo.arg("--push") == "denied" { return false }
    #endif
    let c = UNUserNotificationCenter.current()
    if ask { return (try? await c.requestAuthorization(options: [.alert, .sound])) ?? false }
    return await c.notificationSettings().authorizationStatus == .authorized
  }

  // ---------------------------------------------------------------- the token

  /// The link is up: the token again (iOS can change it), once per launch or while something is owed.
  func connected() async {
    let p = store.pairing
    if wanted {
      if state != .on { await again() }
      if store.pairing == p, wanted { await sendPrefs() }
    } else if owesOff {
      await send(nil)
    }
  }

  /// Back in the app: what the person changed in iOS Settings counts.
  func again() async {
    guard wanted || state == .denied else { return }
    let p = store.pairing, n = asked, ok = await authorize(false)
    guard store.pairing == p, asked == n else { return }
    guard wanted else {
      if ok { state = .off }
      return
    }
    guard ok else {
      state = .denied
      return
    }
    if state != .on, state != .working || !registering { register() }
  }

  private func register() {
    state = .working
    asked += 1
    registering = true
    let n = asked
    #if DEBUG
      if store.demo {
        Task {
          try? await Task.sleep(for: .milliseconds(600))
          guard asked == n else { return }
          state = switch Demo.arg("--push") {
          case "unavailable": .unavailable
          case "unsigned": .unsigned
          case "offline": .unreached
          default: .on
          }
        }
        return
      }
    #endif
    UIApplication.shared.registerForRemoteNotifications()
    Task {
      try? await Task.sleep(for: .seconds(25))
      if asked == n, state == .working { state = .unreached }
    }
  }

  func got(_ token: Data) {
    self.token = token
    if wanted { Task { await send(token) } }
  }

  func failed(_ e: Error) {
    guard wanted else { return }
    let n = e as NSError
    // 3000: no valid aps-environment in the signing. Anything else is the network's.
    state = n.domain == NSCocoaErrorDomain && n.code == 3000 ? .unsigned : .unreached
  }

  static let env: PushEnv = {
    #if targetEnvironment(simulator)
      return .of(profile: nil, simulator: true)
    #else
      return .of(profile: Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision").flatMap { try? Data(contentsOf: $0) })
    #endif
  }()

  /// The next change's number, kept before it is used, so an older one can never undo it.
  private func change(_ m: PairedMac, _ token: Data?) -> SetPush {
    let d = UserDefaults.standard
    let rev = SetPush.nextRev(after: Int64(d.string(forKey: "push.rev") ?? "") ?? 0)
    d.set(String(rev), forKey: "push.rev")
    return SetPush(m, token: token, env: Self.env, rev: rev)
  }

  private func send(_ token: Data?, again: Bool = true) async {
    // (As it is wanted now: the switch may have been turned since this was asked for.)
    guard !store.demo, let m = store.mac, wanted == (token != nil) else { return }
    let mine = store.pairing
    let relay = store.relayNow(m), p = change(m, token)
    // Without a connection the relay client would hold the request for as long as that lasts. (Sent late, it is refused
    // for its time or its number.)
    let r = store.phoneOnline ? await within(20) { await Result { try await relay.setPush(m, p) } } : nil
    // Changed meanwhile: the newer request says how it stands.
    guard store.pairing == mine, UserDefaults.standard.string(forKey: "push.rev") == String(Int64(p.rev)) else { return }
    switch r {
    case .success(let a)? where a.ok:
      if token == nil { owesOff = false } else { state = a.push == "on" ? .on : .unavailable }
    case .success(let a)? where a.code == "superseded" && again: await send(token, again: false)
    // A relay from before this doesn't know the request. ("Off" stays owed: it may only have failed.)
    case .failure?: if token != nil { state = .unavailable }
    default: if token != nil { state = .unreached }
    }
  }

  // ---------------------------------------------------------------- leaving

  /// Unpaired: the relay is told with the pairing's last use, and nothing of it is kept.
  func leave(_ m: PairedMac?, _ relay: (any Relaying)?) {
    if let m, let relay, wanted || owesOff {
      let p = change(m, nil)
      Task { _ = try? await relay.setPush(m, p) }
    }
    forget()
  }

  func forget() {
    registering = false
    if wanted, !store.demo { UIApplication.shared.unregisterForRemoteNotifications() }
    asked += 1
    wanted = false
    owesOff = false
    needs = true
    done = true
    if !store.demo { UserDefaults.standard.removeObject(forKey: "push.for") }
    token = nil
    state = .off
    UNUserNotificationCenter.current().removeAllDeliveredNotifications()
  }
}

/// `f`, for at most `s` seconds; nil when it took longer (it isn't stopped: the relay client can't be).
@MainActor
func within<T: Sendable>(_ s: Double, _ f: @escaping @MainActor () async -> T) async -> T? {
  await withCheckedContinuation { c in
    var open = true
    @MainActor func end(_ v: T?) {
      guard open else { return }
      open = false
      c.resume(returning: v)
    }
    Task { @MainActor in end(await f()) }
    Task { @MainActor in
      try? await Task.sleep(for: .seconds(s))
      end(nil)
    }
  }
}

extension Result where Failure == Error {
  init(_ f: () async throws -> Success) async {
    do { self = .success(try await f()) } catch { self = .failure(error) }
  }
}

/// iOS tells the app delegate of tokens and taps; the store has the rest.
final class AppDelegate: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
  @MainActor static weak var store: RemoteStore?

  func application(_ app: UIApplication, didFinishLaunchingWithOptions o: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
    UNUserNotificationCenter.current().delegate = self
    return true
  }

  func application(_ app: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken t: Data) { Self.store?.push.got(t) }
  func application(_ app: UIApplication, didFailToRegisterForRemoteNotificationsWithError e: Error) { Self.store?.push.failed(e) }

  /// In the app, its own badge says it.
  func userNotificationCenter(_ c: UNUserNotificationCenter, willPresent n: UNNotification) async -> UNNotificationPresentationOptions { [] }

  func userNotificationCenter(_ c: UNUserNotificationCenter, didReceive r: UNNotificationResponse) async {
    let chat = pushChat(r.notification.request.content.userInfo)
    await MainActor.run { Self.store?.tapped(chat) }
  }
}
