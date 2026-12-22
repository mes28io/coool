// The app's state: the pairing, the link to the Mac through the relay, and what the Mac last said (sessions,
// needs, projects, chat tails). Mirrors remote/phone/src/phone.mjs. Everything here runs on the main actor; the
// relay calls are async.

import AudioToolbox
import Combine
import ConvexMobile
import Foundation
import Network
import Observation
import RemoteProtocol
import SwiftUI
import UIKit
import UserNotifications

@MainActor
@Observable
final class RemoteStore {
  enum Phase: Equatable {
    case unpaired, claiming, paired
    /// There may be a pairing, but its keys can't be read now (the iPhone wasn't unlocked yet, or a passing error):
    /// nothing is shown, sent or deleted until they can, or iOS says there are none.
    case locked
  }
  enum ClaimState: Equatable {
    case sending
    case waiting(code: String)
    case refused
    case expired
    case failed(String)
  }

  var phase: Phase = .unpaired
  var claimState: ClaimState?
  /// Shown on the pairing screen after the Mac removed this phone.
  var revokedNotice: String?
  var pairError: String?

  var mac: PairedMac?
  var sessions: [String: SessionInfo] = [:]
  var needs: [Need] = []
  var projects: [Project] = []
  var tails: [String: [ChatItem]] = [:]
  /// The mode the Mac started a chat in, for chats this phone started.
  var startedMode: [String: String] = [:]
  /// A chat started from here is `chat:<n>` at first, then listed under its CLI's id: the later id, by the first.
  var alias: [String: String] = [:]
  var macLastSeen: Int64?
  /// Subscribed, and the relay has answered.
  var live = false
  var connError: String?
  /// This iPhone has a network. Without one nothing is sent (and the app says so) rather than left hanging.
  var phoneOnline = true
  /// Why a chat's live view can't be shown, in the Mac's words, by session.
  var chatErrors: [String: String] = [:]
  /// Needs that arrived and haven't been opened: the in-app badge.
  var unseen: Set<String> = []
  /// A demo store (screenshots, previews): commands answer at once, nothing reaches a relay.
  var demo = false

  // Minor 1 (docs/REMOTE.md "Minor 1"): what a newer Mac also sends.
  /// Each watched chat's live items, by session.
  var logs: [String: LiveLog] = [:]
  var overview: Overview?
  var options: StartOptions?
  /// The Mac speaks minor 1 (it sent an overview, options or a live chat).
  var macMinor = 0
  /// Images of chats, by key, as they arrive; the newest device frame per session and panel.
  var images: [String: UIImage] = [:]
  var frames: [String: (image: UIImage, seq: Int, at: Date)] = [:]
  var frameErrors: [String: String] = [:]
  /// Pictures asked for that didn't come: a tap asks again.
  var imageFailed: Set<String> = []
  /// Why, when the Mac said.
  var imageWhy: [String: String] = [:]
  /// Per chat, the last activity the person has seen (a newer one marks the chat unread).
  private(set) var seenAt: [String: Double] = (UserDefaults.standard.dictionary(forKey: "seenAt") as? [String: Double]) ?? [:]
  // Minor 2 and the feel of sending (Outbox.swift).
  /// Per chat (its live id), what was sent from here and hasn't settled into the chat yet.
  var outbox: [String: [Outgoing]] = [:]
  /// Row identities: an item that is the Mac's copy of an outgoing message keeps that message's row (it settles in
  /// place), and a reply that ends a stream keeps the stream's row (the text doesn't jump).
  var rowIds: [String: String] = [:]
  /// Per chat, the row id of the reply streaming in now.
  var streamIds: [String: String] = [:]
  @ObservationIgnored private var streamSeq = 0
  /// When each item key was first seen here (for the live view's entrance animation).
  @ObservationIgnored private var imageJoin = ChunkJoin()
  @ObservationIgnored private var askedImages: Set<String> = []
  @ObservationIgnored private var imageAsks: [Date] = []
  /// What a command's answer is about, by envelope id: a watched chat, a picture's key, a message on its way (its
  /// answer can come after the wait for it ended).
  @ObservationIgnored private var askedWatch: [String: String] = [:]
  @ObservationIgnored private var askedImage: [String: String] = [:]
  @ObservationIgnored private var askedSend: [String: (session: String, out: String)] = [:]
  /// The chat on screen: watched again as soon as the link is back.
  @ObservationIgnored private var watching: String?
  @ObservationIgnored private let path = NWPathMonitor()
  @ObservationIgnored private var uploadWaiters: [String: CheckedContinuation<CommandResult?, Never>] = [:]
  @ObservationIgnored private var uploadOf: [String: String] = [:]

  /// Which pairing this is: raised when one begins and when it ends. Whatever was asked for under another (a reply, a
  /// failure, "revoked") is dropped, so a late answer from one Mac never touches the pairing with the next.
  @ObservationIgnored private(set) var pairing = 0
  @ObservationIgnored var makeRelay: (String) -> any Relaying = { RelayClient(url: $0) }
  @ObservationIgnored private var relay: (any Relaying)?
  @ObservationIgnored var link: RemoteProtocol.Link?
  // Minor 3 (AlwaysAllow.swift, PushCenter.swift).
  @ObservationIgnored private(set) lazy var always = AlwaysAllow(self)
  @ObservationIgnored private(set) lazy var push = PushCenter(self)
  /// Says every 30 s that the app is in use (so the Mac sends no notification meanwhile).
  @ObservationIgnored private var beat: Task<Void, Never>?
  /// A tapped notification's chat, until the Mac's list is here to find it in.
  @ObservationIgnored private var tap: String?
  /// Where a tapped notification leads: its chat, or the list (nil) when it isn't known any more.
  var goTo: GoTo?
  struct GoTo: Equatable { let id = UUID(); let session: String? }
  @ObservationIgnored private var sub: AnyCancellable?
  @ObservationIgnored private var waiters: [String: CheckedContinuation<Result<CommandResult?, Error>, Never>] = [:]
  /// The pairing a connection is being opened for.
  @ObservationIgnored private var connecting: Int?
  @ObservationIgnored private var active = false
  @ObservationIgnored private var retryDelay: Double = 2
  @ObservationIgnored private var claimTask: Task<Void, Never>?
  @ObservationIgnored private var knownNeeds: Set<String> = []
  @ObservationIgnored private var pendingStarts: [String: (project: String, cli: Cli, at: Date)] = [:]

  init() {
    restore()
    #if DEBUG
      if ProcessInfo.processInfo.arguments.contains("--demo") { return }
    #endif
    NotificationCenter.default.addObserver(forName: UIApplication.protectedDataDidBecomeAvailableNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.unlocked() }
    }
    path.pathUpdateHandler = { [weak self] p in
      let on = p.status == .satisfied
      Task { @MainActor in
        guard let self, self.phoneOnline != on else { return }
        self.phoneOnline = on
        if on {
          self.retryDelay = 2
          await self.connect()
        }
      }
    }
    path.start(queue: .global(qos: .utility))
  }

  /// The pairing as the Keychain has it.
  private func restore() {
    switch Vault.load() {
    case .found(let m):
      guard let l = try? RemoteProtocol.Link(m, recvHighWater: Vault.recvHighWater, sendCounter: Vault.sendCounter) else {
        phase = .locked
        return
      }
      mac = m
      link = l
      phase = .paired
      outbox = Unsent.load()
      seenAt = (UserDefaults.standard.dictionary(forKey: "seenAt") as? [String: Double]) ?? [:]
      Drafts.use(m)
    case .none:
      phase = .unpaired
      clearKept()  // of a pairing that is gone (a restored backup has the settings, never the keys)
    case .failed:
      phase = .locked
      return
    }
    if UserDefaults.standard.object(forKey: "seenBase") == nil { UserDefaults.standard.set(Double(nowMs()), forKey: "seenBase") }
  }

  /// The keys may be readable now: the pairing, if it couldn't be read, and the always-allow key.
  func unlocked() {
    guard !demo else { return }
    if phase == .locked {
      restore()
      guard phase == .paired else { return }
      push.load()
      Task { await push.again() }
      Task { await connect() }
    }
    if phase == .paired { always.check() }
  }

  /// The keys can't be read, and the person would rather pair again than wait.
  func giveUpLocked() {
    guard phase == .locked else { return }
    forget()
  }

  // ---------------------------------------------------------------- read and unread

  /// Finished something since the person last looked at it.
  func unread(_ s: SessionInfo) -> Bool {
    s.chat && s.state == "idle" && s.lastActivity > (seenAt[s.id] ?? UserDefaults.standard.double(forKey: "seenBase")) + 1000
  }

  func markRead(_ id: String) {
    guard let s = session(id), (seenAt[s.id] ?? 0) < s.lastActivity else { return }
    seenAt[s.id] = s.lastActivity
    if seenAt.count > 400 { seenAt = seenAt.filter { sessions[$0.key] != nil } }
    if !demo { UserDefaults.standard.set(seenAt, forKey: "seenAt") }
  }

  // ---------------------------------------------------------------- derived

  /// The Mac is online if the relay saw it in the last two and a half minutes (it checks in every minute).
  func macOnline(now: Date = Date()) -> Bool {
    guard let s = macLastSeen else { return false }
    return Int64(now.timeIntervalSince1970 * 1000) - s < 150_000
  }

  func need(for session: String) -> Need? {
    let other = alias[session]
    return needs.first { $0.session == session || $0.session == other }
  }

  /// The session a chat view shows: the started chat under its later id, once the Mac lists it.
  func session(_ id: String) -> SessionInfo? { alias[id].flatMap { sessions[$0] } ?? sessions[id] }

  /// The Mac started a chat for this phone and took its first message: shown at once, as sent.
  func started(_ session: String, project: String, cli: Cli, mode: String, text: String, attachments: [Attachment]) {
    startedMode[session] = mode
    pendingStarts[session] = (project, cli, Date())
    var o = Outgoing(id: "out:\(randomId())", session: session, text: text, attachments: attachments, how: .send, known: [])
    o.state = .sent
    if logs[session] == nil { outbox[session, default: []].append(o) }
  }

  func status(of s: SessionInfo) -> Status { Status(s, hasNeed: need(for: s.id) != nil) }

  // ---------------------------------------------------------------- pairing

  func pair(text: String, name: String) {
    guard phase != .locked else { return }  // it would end a pairing that is only unreadable
    pairError = nil
    let link: PairLink
    do {
      link = try PairLink.parse(text)
    } catch {
      pairError = Self.describe(error)
      return
    }
    let deviceName = name.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "iPhone" : name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard let pending = try? PendingClaim(link: link, name: String(deviceName.prefix(60))) else {
      pairError = "That pairing code can't be read. Make a new one on your Mac."
      return
    }
    claimTask?.cancel()
    phase = .claiming
    claimState = .sending
    revokedNotice = nil
    claimTask = Task { await self.claim(pending) }
  }

  private func claim(_ p: PendingClaim) async {
    let relay = makeRelay(p.link.relay)
    do {
      let r = try await relay.claimPairing(p.paired.identity, p.claim)
      guard !Task.isCancelled else { return }
      guard r.ok else {
        claimState = .failed(Self.describeClaim(r.code))
        return
      }
      claimState = .waiting(code: p.code)
      let end = Date().addingTimeInterval(180)
      while Date() < end {
        try await Task.sleep(for: .seconds(1))
        let s = try await relay.claimStatus(p.paired.identity, pairingId: p.claim.pairingId, deviceId: p.claim.deviceId)
        guard !Task.isCancelled else { return }
        if s.ok, s.state == "paired" {
          complete(p.paired, relay)
          return
        }
        if !s.ok || s.state == "refused" {
          claimState = .refused
          return
        }
        if s.state == "expired" {
          claimState = .expired
          return
        }
      }
      claimState = .expired
    } catch is CancellationError {
    } catch {
      if !Task.isCancelled { claimState = .failed("Can't reach the relay. Check your connection and try again.") }
    }
  }

  func complete(_ paired: PairedMac, _ relay: any Relaying) {
    pairing += 1
    Vault.forget()
    clearKept()
    always.forget()
    push.forget()
    guard Vault.save(paired), let l = try? RemoteProtocol.Link(paired) else {
      claimState = .failed("This iPhone couldn't store the pairing keys.")
      return
    }
    mac = paired
    Drafts.use(paired)
    link = l
    self.relay = relay
    phase = .paired
    claimState = nil
    UINotificationFeedbackGenerator().notificationOccurred(.success)
    Task { await connect() }
  }

  func cancelClaim() {
    claimTask?.cancel()
    claimTask = nil
    claimState = nil
    phase = .unpaired
  }

  /// Forgets the Mac on this phone. (The Mac keeps listing it until it is removed there.)
  func unpair() {
    push.leave(mac, relay)
    // Its last word there: the always-allow key is given up (the key itself goes here either way).
    if case .on = always.standing, !demo, let m = mac, let r = relay, var l = link, let (n, ct) = try? l.seal(Command.unenrolAlways.envelope()) {
      Task { _ = try? await r.send(m, counter: n, ciphertext: ct) }
    }
    forget()
    revokedNotice = nil
  }

  private func revoked() {
    forget()
    revokedNotice = "This iPhone was removed in coool on your Mac, so it can no longer see or steer your sessions. To use Remote again, pair it once more: on the Mac, open Settings > Remote > Pair an iPhone."
  }

  /// What is kept on this phone about a Mac, besides its keys.
  private func clearKept() {
    Drafts.use(nil)
    for k in ["unsent", "seenAt", "recents"] { UserDefaults.standard.removeObject(forKey: k) }
  }

  private func forget() {
    pairing += 1
    disconnect()
    beat?.cancel()
    always.forget()
    push.forget()
    tap = nil
    Vault.forget()
    mac = nil
    link = nil
    relay = nil
    sessions = [:]
    needs = []
    projects = []
    tails = [:]
    logs = [:]
    outbox = [:]
    rowIds = [:]
    streamIds = [:]
    overview = nil
    options = nil
    macMinor = 0
    images = [:]
    frames = [:]
    imageFailed = []
    imageWhy = [:]
    askedImages = []
    chatErrors = [:]
    seenAt = [:]
    clearKept()
    watching = nil
    pendingStarts = [:]
    startedMode = [:]
    alias = [:]
    imageJoin = ChunkJoin()
    imageAsks = []
    askedWatch = [:]
    askedImage = [:]
    askedSend = [:]
    uploadOf = [:]
    frameErrors = [:]
    retryDelay = 2
    unseen = []
    knownNeeds = []
    macLastSeen = nil
    connError = nil
    for (_, w) in waiters { w.resume(returning: .success(nil)) }
    waiters = [:]
    for (_, w) in uploadWaiters { w.resume(returning: nil) }
    uploadWaiters = [:]
    phase = .unpaired
  }

  // ---------------------------------------------------------------- the link

  /// The app came to the foreground (true) or left it (false). The link is open only while the app is in use.
  func setActive(_ on: Bool) {
    guard !demo else { return }  // invented data: there is no link to open or close
    active = on
    if on {
      unlocked()
      // (No word comes for a passing error, so it is looked at again while the person waits.)
      if phase == .locked {
        Task {
          while active, phase == .locked {
            try? await Task.sleep(for: .seconds(2))
            if active { unlocked() }
          }
        }
      }
      UNUserNotificationCenter.current().removeAllDeliveredNotifications()
      Task { await push.again() }
      Task { await connect() }
    } else {
      beat?.cancel()
      let was = sub != nil
      disconnect()
      guard was, phoneOnline else {
        relay = nil  // closes the WebSocket
        return
      }
      // A last word, so the Mac can notify from now on (else it waits 75 s of silence).
      var bg = UIBackgroundTaskIdentifier.invalid
      let end = { @MainActor @Sendable in
        UIApplication.shared.endBackgroundTask(bg)
        bg = .invalid
      }
      bg = UIApplication.shared.beginBackgroundTask(expirationHandler: end)
      let p = pairing
      Task {
        _ = await within(4) { _ = try? await self.send(.presence(active: false), for: p) }
        if !active, pairing == p { relay = nil }
        end()
      }
    }
  }

  /// The relay's client, made when there is none.
  func relayNow(_ m: PairedMac) -> any Relaying {
    if let relay { return relay }
    let r = makeRelay(m.relay)
    relay = r
    return r
  }

  /// A notification was tapped: its chat, now or once the Mac has sent its list.
  func tapped(_ chat: String?) {
    guard phase == .paired || phase == .locked else { return }
    tap = chat
    if phase == .locked { return }
    guard let chat else {
      goTo = GoTo(session: nil)
      return
    }
    if let s = link?.session(forPush: chat, among: Array(sessions.keys) + alias.keys) {
      tap = nil
      goTo = GoTo(session: s)
    }
  }

  func connect() async {
    guard !demo, active, phase == .paired, let mac, sub == nil, connecting != pairing else { return }
    let p = pairing
    connecting = p
    defer { if connecting == p { connecting = nil } }
    let relay = relayNow(mac)
    do {
      let (token, answer) = try await relay.openSession(mac)
      guard pairing == p else { return }
      guard let token else {
        if isRevocation(answer.code) { revoked() } else { connError = Self.describeRelay(answer.code); retryLater() }
        return
      }
      // Left, or unpaired, while that was on its way: a link opened now would tell the Mac the app is in use.
      guard active, phase == .paired else { return }
      self.relay = relay
      sub = relay.inbox(token: token)
        .receive(on: DispatchQueue.main)
        .sink(receiveCompletion: { [weak self] _ in
          MainActor.assumeIsolated {
            guard let self, self.pairing == p else { return }
            self.sub = nil
            self.live = false
            self.retryLater()
          }
        }, receiveValue: { [weak self] r in
          MainActor.assumeIsolated {
            guard let self, self.pairing == p else { return }
            self.take(r)
          }
        })
      _ = try? await send(.hello(name: mac.name), for: p)
      guard active, pairing == p else { return }
      beat?.cancel()
      beat = Task { [weak self] in
        while !Task.isCancelled {
          _ = try? await self?.send(.presence(active: true), for: p)
          try? await Task.sleep(for: .seconds(30))
        }
      }
      Task { if pairing == p { await push.connected() } }
      // The chat on screen may have moved on while the link was closed: its whole view again.
      if let w = watching { _ = try? await send(.watch(session: w, reset: true)) { self.askedWatch[$0] = w } }
    } catch {
      guard pairing == p else { return }
      connError = "Can't reach the relay."
      retryLater()
    }
  }

  private func disconnect() {
    sub?.cancel()
    sub = nil
    live = false
  }

  private func retryLater() {
    guard active, phase == .paired else { return }
    let d = retryDelay
    retryDelay = min(retryDelay * 2, 30)
    let p = pairing
    Task {
      try? await Task.sleep(for: .seconds(d))
      if pairing == p { await connect() }
    }
  }

  private func take(_ r: InboxResult) {
    guard var l = link, let mac else { return }
    let out = l.take(r)
    link = l
    Vault.recvHighWater = l.recv.highWater
    switch out.status {
    case .revoked:
      revoked()
      return
    case .sessionEnded:
      // Expired, or deleted because the Mac removed this phone: reopening says which.
      disconnect()
      Task { await connect() }
      return
    case .ok: break
    }
    live = true
    connError = nil
    retryDelay = 2
    if let s = out.macLastSeen { macLastSeen = s }
    // (Before the messages: the answer to an enrolment and the key's new standing can come together.)
    if out.alwaysKey != nil || out.alwaysChallenge != nil { macMinor = max(macMinor, 3) }
    if let c = out.alwaysChallenge { always.challenge(c) }
    if let k = out.alwaysKey { always.take(k) }
    for m in out.messages { apply(m) }
    if let up = out.ackUpTo, let relay {
      Task { _ = try? await relay.ack(mac, upTo: up) }
    }
  }

  func apply(_ m: Inbound) {
    switch m {
    case .snapshot(let ss, let ns, let minor):
      // The Mac's own word, also when it went back to an older coool. (Minor 1 was told by what it sent.)
      macMinor = max(minor, min(macMinor, 1))
      sessions = Dictionary(ss.map { ($0.id, Self.clean($0)) }, uniquingKeysWith: { a, _ in a })
      let ids = Set(ns.map(\.id))
      unseen.formIntersection(ids)
      needs = ns
      arrived(ns)
      if let t = tap {
        tap = nil
        goTo = GoTo(session: link?.session(forPush: t, among: Array(sessions.keys) + alias.keys))
      }
    case .session(let s):
      if sessions[s.id] == nil, s.chat, !s.id.hasPrefix("chat:"),
        let k = pendingStarts.first(where: { $0.value.project == s.project && $0.value.cli == s.cli && Date().timeIntervalSince($0.value.at) < 120 })?.key {
        adopt(k, as: s.id)
      }
      sessions[s.id] = Self.clean(s)
    case .sessionGone(let id): sessions[id] = nil
    case .need(let n):
      if let i = needs.firstIndex(where: { $0.id == n.id }) { needs[i] = n } else { needs.append(n) }
      arrived([n])
    case .needGone(let id):
      needs.removeAll { $0.id == id }
      unseen.remove(id)
    case .chatTail(let s, let items): tails[s] = items.map { i in
      var i = i
      if i.role == "user", let t = i.text { i.text = PromptTag.strip(t) }
      return i
    }
    case .result(let r):
      if let w = waiters.removeValue(forKey: r.of) { w.resume(returning: .success(r)) }
      if let a = askedSend.removeValue(forKey: r.of) { answered(a.out, in: a.session, r) }
      if let c = askedWatch.removeValue(forKey: r.of), !r.ok, r.error != "rate_limited" { chatErrors[c] = r.error ?? "Your Mac can't show this chat." }
      if let k = askedImage.removeValue(forKey: r.of), !r.ok {
        imageFailed.insert(k)
        imageWhy[k] = r.error
      }
      if let up = uploadOf.removeValue(forKey: r.of), let w = uploadWaiters.removeValue(forKey: up) { w.resume(returning: r) }
    case .projects(let p): projects = p
    case .chat(let u):
      macMinor = max(macMinor, 1)
      took(u)
    case .overview(let o):
      macMinor = max(macMinor, 1)
      var o = o
      for i in o.projects.indices {
        o.projects[i].overlaps = o.projects[i].overlaps?.map { x in
          var x = x
          x.titles = x.titles?.map(PromptTag.title)
          return x
        }
      }
      withAnimation(Theme.calm) { overview = o }
    case .options(let o):
      macMinor = max(macMinor, 1)
      options = o
    case .image(let c):
      if let d = imageJoin.take(key: c.key, part: c.part, parts: c.parts, size: c.size, data: c.data), let img = UIImage(data: d) {
        images[c.key] = img
        imageFailed.remove(c.key)
      }
    case .frame(let f):
      let k = "\(f.session)|\(f.device)"
      if let e = f.error { frameErrors[k] = e }
      if let b = f.data, let d = try? B64U.decode(b), imageType(d) != nil, let img = UIImage(data: d) {
        frameErrors[k] = nil
        frames[k] = (img, f.seq ?? 0, Date())
      }
    case .unknown, .malformed: break  // either side can be newer
    }
  }

  /// A session as the person should read it: without the tag coool puts before prompts.
  static func clean(_ s: SessionInfo) -> SessionInfo {
    var s = s
    s.title = PromptTag.title(s.title)
    return s
  }

  /// A chat started here is now listed under its CLI's id: what was sent to it moves along.
  private func adopt(_ first: String, as id: String) {
    alias[first] = id
    pendingStarts[first] = nil
    if let out = outbox.removeValue(forKey: first) {
      outbox[id, default: []] += out.map { o in
        var o = o
        o.session = id
        return o
      }
    }
    if let l = logs[first], logs[id] == nil { logs[id] = l }
    if let i = streamIds.removeValue(forKey: first) { streamIds[id] = i }
    if watching == first { watching = id }
  }

  /// One `chat` message: the items upserted, the stream's row handed to the reply that ends it, and what this phone
  /// sent settled into the Mac's copies. Animated except for a whole view (a reset arrives all at once, still).
  func took(_ u: ChatUpdate) {
    let s = u.session
    var u = u
    u.items = u.items.map { it in
      var it = it
      if it.role == "user", let t = it.text { it.text = PromptTag.strip(t) }
      return it
    }
    chatErrors[s] = nil
    let old = logs[s] ?? LiveLog()
    if let t = u.live?.text { u.live?.text = StreamJoin.join(old.live?.text, t) }
    let before = Set(old.items.map(\.k))
    var l = old
    l.apply(u)
    let streamed = !(old.live?.text ?? "").isEmpty
    let streaming = !(l.live?.text ?? "").isEmpty
    if streamed, let a = l.items.first(where: { $0.role == "assistant" && !before.contains($0.k) }), rowIds[a.k] == nil {
      rowIds[a.k] = streamId(s)
    }
    if streamed && !streaming { nextStream(s) }
    // The stream's row id is made here, never while a view draws.
    if streaming { _ = streamId(s) }
    var out = outbox[s] ?? []
    let taken = Set(rowIds.keys)
    for (o, k) in Settle.match(out.filter { !$0.isNote }, items: l.items, taken: taken) {
      rowIds[k] = o
      out.removeAll { $0.id == o }
    }
    // Notes: settled once the Mac lists them (its strip shows them from then on) or their copy arrived.
    let noted = Settle.notes(out, notes: l.live?.notes ?? [], taken: [])
    let delivered = Settle.match(out.filter(\.isNote), items: l.items.filter { $0.steer == true }, taken: taken)
    out.removeAll { noted[$0.id] != nil || delivered[$0.id] != nil }
    let quiet = u.reset == true && old.items.isEmpty
    let change = {
      self.logs[s] = l
      self.outbox[s] = out
    }
    if quiet { change() } else { withAnimation(Theme.settle) { change() } }
    if !demo { Unsent.save(outbox) }
  }

  func streamId(_ session: String) -> String {
    if let id = streamIds[session] { return id }
    let id = "stream:\(streamSeq)"
    streamSeq += 1
    streamIds[session] = id
    return id
  }

  private func nextStream(_ session: String) { streamIds[session] = nil }

  /// The row a live item is shown in.
  func rowId(_ item: LiveItem) -> String { rowIds[item.k] ?? item.k }

  // ---------------------------------------------------------------- sending (optimistic)

  /// Sends a message or a note: it shows at once as sending, then sent, and settles into the Mac's copy.
  func submit(session: String, text: String, attachments: [Attachment], how: Delivery) {
    let known = Set((logs[session]?.items ?? []).filter { $0.role == "user" }.map(\.k))
    let o = Outgoing(id: "out:\(randomId())", session: session, text: text, attachments: attachments, how: how, known: known)
    withAnimation(Theme.settle) { outbox[session, default: []].append(o) }
    if !demo { Unsent.save(outbox) }
    Task { await deliver(o) }
  }

  func retry(_ o: Outgoing) {
    guard case .failed = o.state else { return }
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
    var o = o
    o.state = .sending
    o.at = Date()
    // A message the chat was idle for may meet a working one now: then it goes in as a note, as from the field.
    if o.how != .interrupt { o.how = ["working", "waiting"].contains(logs[o.session]?.live?.state ?? session(o.session)?.state ?? "") ? .next : .send }
    let again = o
    update(o) { $0 = again }
    Task { await deliver(again) }
  }

  /// The Mac's answer to a message, also one that came after the wait for it was over.
  private func answered(_ id: String, in session: String, _ r: CommandResult) {
    guard let o = (outbox[session] ?? alias[session].flatMap { outbox[$0] })?.first(where: { $0.id == id }) else { return }
    update(o) {
      $0.state = r.ok ? .sent : .failed(Self.refusal(r.error, "Your Mac refused it."))
      if r.ok { $0.note = r.note }
    }
    if !r.ok { UINotificationFeedbackGenerator().notificationOccurred(.error) }
  }

  func discard(_ o: Outgoing) {
    withAnimation(Theme.settle) { outbox[o.session]?.removeAll { $0.id == o.id } }
    if !demo { Unsent.save(outbox) }
  }

  private func update(_ o: Outgoing, _ f: (inout Outgoing) -> Void) {
    let s = outbox[o.session]?.contains { $0.id == o.id } == true ? o.session : alias[o.session] ?? o.session
    guard var list = outbox[s], let i = list.firstIndex(where: { $0.id == o.id }) else { return }
    f(&list[i])
    withAnimation(Theme.settle) { outbox[s] = list }
    if !demo { Unsent.save(outbox) }
  }

  private func deliver(_ o: Outgoing) async {
    guard mine(o) else { return }  // unpaired before this began
    let p = pairing
    var ids: [String] = []
    if !o.attachments.isEmpty {
      do { ids = try await upload(o.attachments, for: p) } catch {
        update(o) { $0.state = .failed(error.localizedDescription) }
        UINotificationFeedbackGenerator().notificationOccurred(.error)
        return
      }
    }
    // The Mac drops a command older than 60 s, so after that a message without an answer is known not to have run
    // (or its copy shows in the chat, which settles it).
    let r = await perform(.send(session: o.session, text: o.text, when: o.how, attachments: ids), timeout: 65, demoText: o.text, for: p) { self.askedSend[$0] = (o.session, o.id) }
    switch r {
    case .success(let res):
      if demo { answered(o.id, in: o.session, res) }  // else `apply` did, when it came
      if demo, res.ok { demoEcho(o) }
    case .failure(let e):
      update(o) { $0.state = .failed(e.localizedDescription) }
      UINotificationFeedbackGenerator().notificationOccurred(.error)
    }
  }

  private func mine(_ o: Outgoing) -> Bool { (outbox[o.session] ?? alias[o.session].flatMap { outbox[$0] })?.contains { $0.id == o.id } == true }

  /// Demo only: the Mac's copy of a message arrives a moment later, then a reply streams in lumps as the Mac sends it.
  private func demoEcho(_ o: Outgoing) {
    #if DEBUG
      Demo.echo(self, o)
    #endif
  }

  // ---------------------------------------------------------------- notes, model, voice (minor 2)

  /// Withdraws a queued note, or delivers it now (interrupting the step), as the Mac's strip does.
  func note(_ session: String, _ id: String, _ action: NoteAction) async -> String? {
    if demo {
      if var l = logs[session], var live = l.live {
        live.notes?.removeAll { $0.id == id }
        l.live = live
        withAnimation(Theme.settle) { logs[session] = l }
      }
      return nil
    }
    switch await perform(.note(session: session, note: id, action: action)) {
    case .success(let r) where r.ok: return nil
    case .success(let r): return Self.refusal(r.error, "Your Mac refused.")
    case .failure(let e): return e.localizedDescription
    }
  }

  /// Switches a chat's model (the Mac checks it is one it offers for that chat).
  func setModel(_ session: String, _ model: String) async -> String? {
    if demo {
      if var l = logs[session] {
        l.meta?.model = model
        logs[session] = l
      }
      return nil
    }
    switch await perform(.setModel(session: session, model: model)) {
    case .success(let r) where r.ok: return nil
    case .success(let r): return Self.refusal(r.error, "Your Mac refused.")
    case .failure(let e): return e.localizedDescription
    }
  }

  enum VoiceError: LocalizedError {
    case tooLong, refused(String), noAnswer
    var errorDescription: String? {
      switch self {
      case .tooLong: "That recording is too long to send. Keep it under two minutes."
      case .refused(let e): e
      case .noAnswer: "Your Mac didn't transcribe it. It may be asleep, or coool isn't running."
      }
    }
  }

  /// Sends a recording to the Mac (encrypted, in parts) and returns the text its dictation made of it.
  func transcribe(_ audio: Data, session: String?) async throws -> (text: String, heard: String) {
    if demo { return ("Add a retry with backoff to the upload client, and log each attempt.", "words") }
    guard audio.count <= Remote.maxAudio, audioType(audio) != nil else { throw VoiceError.tooLong }
    let p = pairing
    let id = try await sendParts(audio, kind: .audio, ext: nil, for: p)
    switch await perform(.transcribe(upload: id, session: session), timeout: 120, for: p) {
    case .success(let r) where r.ok: return (r.text ?? "", r.heard ?? "words")
    case .success(let r): throw VoiceError.refused(r.error ?? "Your Mac couldn't transcribe it.")
    case .failure: throw VoiceError.noAnswer
    }
  }

  /// A need that wasn't here before: the in-app badge, and the haptic / sound if they're on.
  private func arrived(_ ns: [Need]) {
    let new = ns.filter { !knownNeeds.contains($0.id) }
    guard !new.isEmpty else { return }
    knownNeeds.formUnion(new.map(\.id))
    unseen.formUnion(new.map(\.id))
    let d = UserDefaults.standard
    if d.object(forKey: "haptics") as? Bool ?? true { UINotificationFeedbackGenerator().notificationOccurred(.warning) }
    if d.bool(forKey: "sound") { AudioServicesPlaySystemSound(1007) }
  }

  /// Answers a request; returns why not, if it didn't work.
  func answer(_ n: Need, _ c: Choice, for p: Int? = nil) async -> String? {
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
    let r = await perform(.answer(need: n.id, c, input: n.input), for: p)
    switch r {
    case .success(let res) where res.ok:
      UINotificationFeedbackGenerator().notificationOccurred(.success)
      // Answered: gone here at once (the Mac's own word for it follows).
      // Only that one: a new request can have its id already.
      withAnimation(Theme.settle) { needs.removeAll { $0.id == n.id && $0.asked == n.asked } }
      unseen.remove(n.id)
      return nil
    case .success(let res):
      UINotificationFeedbackGenerator().notificationOccurred(.error)
      return Self.refusal(res.error, "Your Mac refused the answer.")
    case .failure(let e):
      UINotificationFeedbackGenerator().notificationOccurred(.error)
      return e.localizedDescription
    }
  }

  /// Stops a chat's turn; returns why not, if it didn't work.
  func stop(_ session: String) async -> String? {
    switch await perform(.stop(session: session)) {
    case .success(let r) where r.ok:
      UIImpactFeedbackGenerator(style: .medium).impactOccurred()
      return nil
    case .success(let r): return Self.refusal(r.error, "Your Mac refused to stop the chat.")
    case .failure(let e): return e.localizedDescription
    }
  }

  func markSeen(_ need: String) { unseen.remove(need) }

  // ---------------------------------------------------------------- commands

  enum SendError: LocalizedError {
    case notConnected, offline
    case refused(String)
    var errorDescription: String? {
      switch self {
      case .notConnected: "Not connected to your Mac."
      case .offline: "This iPhone is offline."
      case .refused(let c): RemoteStore.describeRelay(c)
      }
    }
  }

  /// Seals and sends one command; returns its envelope id (`before` has it first: the answer can be quick). `p`: the
  /// pairing it is meant for, when something was awaited since; under another one it isn't sent.
  @discardableResult
  func send(_ cmd: Command, for p: Int? = nil, before: @MainActor (String) -> Void = { _ in }) async throws -> String {
    let now = pairing
    guard p == nil || p == now else { throw SendError.notConnected }
    guard !demo else { return "demo" }
    guard phoneOnline else { throw SendError.offline }
    guard var l = link, let mac else { throw SendError.notConnected }
    let relay = relayNow(mac)
    let env = cmd.envelope()
    before(env.id)
    let (counter, ct) = try l.seal(env)
    link = l
    Vault.sendCounter = counter
    let r = try await relay.send(mac, counter: counter, ciphertext: ct)
    guard pairing == now else { throw SendError.notConnected }
    if !r.ok {
      if isRevocation(r.code) { revoked() }
      throw SendError.refused(r.code ?? "unknown")
    }
    return env.id
  }

  /// Sends a command and waits for the Mac's `result`. The wait covers the sending too: without a connection the relay
  /// client would hold it for as long as that lasts.
  func perform(_ cmd: Command, timeout: Double = 30, demoText: String = "", for p: Int? = nil, before: @escaping @MainActor (String) -> Void = { _ in }) async -> Result<CommandResult, Error> {
    #if DEBUG
      if demo { return await Demo.perform(self, cmd, demoText) }
    #endif
    let now = pairing
    guard p == nil || p == now else { return .failure(SendError.notConnected) }
    guard phoneOnline else { return .failure(SendError.offline) }
    let r: Result<CommandResult?, Error> = await withCheckedContinuation { c in
      let id = randomId()
      var key = id  // the envelope's id, once there is one
      waiters[id] = c
      @MainActor func end(_ r: Result<CommandResult?, Error>) {
        if let w = waiters.removeValue(forKey: key) { w.resume(returning: r) }
      }
      Task {
        do {
          try await send(cmd, for: now) { env in
            self.waiters[env] = self.waiters.removeValue(forKey: id)
            key = env
            before(env)
          }
        } catch { end(.failure(error)) }
      }
      Task {
        try? await Task.sleep(for: .seconds(timeout))
        end(.success(nil))
      }
    }
    guard pairing == now else { return .failure(SendError.notConnected) }
    switch r {
    case .success(let res?): return .success(res)
    case .success(nil): return .failure(PerformError.noAnswer)
    case .failure(let e): return .failure(e is SendError ? e : SendError.notConnected)
    }
  }

  enum PerformError: LocalizedError {
    case noAnswer
    var errorDescription: String? { "Your Mac didn't answer. It may be asleep, or coool isn't running." }
  }

  func requestTail(_ session: String) async {
    guard !demo else { return }
    _ = try? await send(.getChat(session: session, n: 40))
  }

  // ---------------------------------------------------------------- minor 1

  /// Keeps a chat's live view coming while `body` runs (the view is on screen): a lease renewed every 10 s. A Mac
  /// that doesn't know `watch` ignores it; then the tail is polled as before.
  func watch(_ session: String) async {
    guard !demo else { return }
    var first = true
    watching = session
    let p = pairing
    while !Task.isCancelled, pairing == p {
      _ = try? await send(.watch(session: session, reset: first && logs[session] != nil)) { self.askedWatch[$0] = session }
      first = false
      // An older Mac: no live view comes, so ask for the tail now and then.
      if macMinor == 0 { await requestTail(session) }
      try? await Task.sleep(for: .seconds(macMinor == 0 ? 4 : 10))
    }
    // (Another chat may be on screen by now: its lease is the one the Mac holds.)
    guard watching == session, pairing == p else { return }
    watching = nil
    _ = try? await send(.unwatch)
  }

  /// Device frames for one panel while its view is open (a lease renewed every 10 s; the Mac sends one every 2.5 s at most).
  func watchDevice(_ session: String, _ device: String) async {
    guard !demo else { return }
    let p = pairing
    while !Task.isCancelled, pairing == p {
      _ = try? await send(.watchDevice(session: session, device: device))
      try? await Task.sleep(for: .seconds(10))
    }
    _ = try? await send(.unwatchDevice, for: p)
  }

  func frame(_ session: String, _ device: String) -> (image: UIImage, seq: Int, at: Date)? { frames["\(session)|\(device)"] }
  func frameError(_ session: String, _ device: String) -> String? { frameErrors["\(session)|\(device)"] }

  /// Asks the Mac for a picture of a chat, by its key: once, until a tap asks again. The Mac answers 12 a minute, so
  /// more than that wait their turn; one that doesn't come is marked failed, not left spinning.
  func wantImage(_ session: String, _ key: String, again: Bool = false) {
    if again {
      imageFailed.remove(key)
      imageWhy[key] = nil
      askedImages.remove(key)
    }
    guard !demo, images[key] == nil, !askedImages.contains(key) else { return }
    askedImages.insert(key)
    let p = pairing
    Task {
      while pairing == p {
        imageAsks.removeAll { Date().timeIntervalSince($0) > 61 }
        if imageAsks.count < 10 { break }
        try? await Task.sleep(for: .seconds(max(1, 61 - Date().timeIntervalSince(imageAsks[0]))))
      }
      guard pairing == p else { return }
      imageAsks.append(Date())
      do { try await send(.getImage(session: session, key: key)) { self.askedImage[$0] = key } } catch { if pairing == p { imageFailed.insert(key) } }
      try? await Task.sleep(for: .seconds(30))
      if pairing == p, images[key] == nil { imageFailed.insert(key) }
    }
  }

  enum UploadError: LocalizedError {
    case tooLarge, noAnswer, refused(String)
    var errorDescription: String? {
      switch self {
      case .tooLarge: "That picture is too large to send, even scaled down."
      case .noAnswer: "Your Mac didn't take the attachment. It may be asleep, or coool isn't running."
      case .refused(let e): "Your Mac refused the attachment: \(e)"
      }
    }
  }

  /// Sends pictures to the Mac (scaled down first, encrypted like everything else); returns their upload ids.
  func upload(_ pics: [UIImage]) async throws -> [String] {
    try await upload(pics.map { Attachment(image: $0) }, for: pairing)
  }

  /// Sends pictures and files to the Mac (pictures scaled down first; files as they are, a PDF or text within the
  /// size limit; encrypted like everything else); returns their upload ids.
  /// `p`: the pairing they were picked under (`pairing`, read before anything is awaited).
  func upload(_ atts: [Attachment], for p: Int) async throws -> [String] {
    if demo { return atts.map { _ in randomId() } }
    var ids: [String] = []
    for a in atts.prefix(Remote.maxAttach) {
      switch a.kind {
      case .image:
        guard let img = a.image, let data = await Task.detached(operation: { Self.shrink(img) }).value else { throw UploadError.tooLarge }
        ids.append(try await sendParts(data, kind: .image, ext: nil, for: p))
      case .file:
        guard let data = a.data else { throw UploadError.tooLarge }
        if let why = Attachment.refusal(file: data) { throw UploadError.refused(why) }
        ids.append(try await sendParts(data, kind: .file, ext: a.ext, for: p))
      }
    }
    return ids
  }

  /// What the Mac said no with, as a sentence.
  static func refusal(_ e: String?, _ otherwise: String) -> String {
    guard let e, !e.isEmpty else { return otherwise }
    if e == "rate_limited" { return "Too many at once. Try again in a minute." }
    if e == "expired" { return "It reached your Mac too late, so it wasn't run. Try again." }
    return e.prefix(1).uppercased() + e.dropFirst() + (e.hasSuffix(".") ? "" : ".")
  }

  /// One upload in parts; waits for the Mac's answer to the last one. Returns the upload id.
  private func sendParts(_ data: Data, kind: UploadKind, ext: String?, for p: Int) async throws -> String {
    let id = randomId()
    // (A picture was being made smaller until now: its Mac may be gone.)
    guard pairing == p else { throw SendError.notConnected }
    guard phoneOnline else { throw SendError.offline }
    let parts = uploadParts(id: id, data, kind: kind, ext: ext)
    let r: CommandResult? = await withCheckedContinuation { c in
      uploadWaiters[id] = c
      Task {
        do {
          for part in parts {
            // Unpaired meanwhile: the rest must not go to another Mac. Nor on, once nobody waits for it.
            guard self.uploadWaiters[id] != nil else { break }
            try await self.send(.upload(part), for: p) { self.uploadOf[$0] = id }
          }
        } catch {
          if let w = self.uploadWaiters.removeValue(forKey: id) { w.resume(returning: nil) }
        }
      }
      // The wait covers the sending too (a lost connection would hold it).
      Task {
        try? await Task.sleep(for: .seconds(45 + 3 * Double(parts.count)))
        if let w = self.uploadWaiters.removeValue(forKey: id) { w.resume(returning: nil) }
      }
    }
    guard pairing == p else { throw SendError.notConnected }
    guard let r else { throw UploadError.noAnswer }
    guard r.ok else { throw UploadError.refused(r.error ?? "unknown") }
    return id
  }

  /// JPEG, 1600 px on the long side at most, under the protocol's limit.
  nonisolated static func shrink(_ img: UIImage) -> Data? {
    for (edge, q) in [(1600.0, 0.72), (1280.0, 0.65), (1024.0, 0.6), (800.0, 0.55)] {
      let s = img.size
      let k = min(1, edge / max(s.width, s.height, 1))
      let size = CGSize(width: (s.width * k).rounded(), height: (s.height * k).rounded())
      let f = UIGraphicsImageRendererFormat.default()
      f.scale = 1
      let out = UIGraphicsImageRenderer(size: size, format: f).image { _ in img.draw(in: CGRect(origin: .zero, size: size)) }
      if let d = out.jpegData(compressionQuality: q), d.count <= Remote.maxUpload { return d }
    }
    return nil
  }

  /// Recent prompts started from this phone (newest first), to start again or duplicate.
  struct Recent: Codable, Equatable, Identifiable {
    var text: String
    var project: String
    var projectName: String
    var cli: Cli
    var model: String?
    var mode: String?
    var at: Double
    var id: String { "\(at)" }
  }

  var recents: [Recent] {
    get { (UserDefaults.standard.data(forKey: "recents")).flatMap { try? JSONDecoder().decode([Recent].self, from: $0) } ?? [] }
    set { UserDefaults.standard.set(try? JSONEncoder().encode(Array(newValue.prefix(12))), forKey: "recents") }
  }

  func remember(_ r: Recent) {
    var all = recents.filter { $0.text != r.text || $0.project != r.project }
    all.insert(r, at: 0)
    recents = all
  }

  func refresh() async {
    guard !demo else { return }
    _ = try? await send(.getSnapshot)
  }

  // ---------------------------------------------------------------- words

  static func describe(_ e: Error) -> String {
    switch e as? ProtocolError {
    case .notPairingLink: "That isn't a coool pairing code. It starts with coool://pair."
    case .wrongVersion: "That pairing code is from a different version of coool. Update both apps."
    case .badRelayAddress: "That pairing code names a relay this app won't use."
    default: "That pairing code can't be read. Make a new one on your Mac."
    }
  }

  static func describeClaim(_ code: String?) -> String {
    switch code {
    case "expired", "unknown_pairing": "That code has expired or was already used. Make a new one on your Mac."
    case "used", "claimed": "That code was already used. Make a new one on your Mac."
    case "rate_limited": "Too many tries. Wait a minute and make a new code on your Mac."
    default: "The relay refused this pairing (\(code ?? "unknown")). Make a new code on your Mac."
    }
  }

  nonisolated static func describeRelay(_ code: String?) -> String {
    switch code {
    case "rate_limited": "Too many requests for now. Try again in a minute."
    case "revoked": "This iPhone was removed on your Mac."
    default: "The relay refused the request (\(code ?? "unknown"))."
    }
  }
}
