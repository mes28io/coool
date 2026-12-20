// Plan usage, as the Mac shows it (app/src/components/Usage.tsx): per account the provider's mark, the plan, and the
// limit that will stop the person first as one thin meter with its percent and "Resets in …". A tap opens every
// window. Meter tones as on the Mac: neutral below 75%, yellow from 75%, red from 90%.

import RemoteProtocol
import SwiftUI

enum UsageLook {
  /// The window closest to its limit (the Mac's "ends first"); the later reset wins a tie.
  static func tightest(_ u: Overview.Usage) -> Overview.Window? {
    var best: Overview.Window?
    for w in u.windows where w.percent != nil {
      guard let b = best else { best = w; continue }
      let p = w.percent ?? 0, q = b.percent ?? 0
      if p > q || (p == q && (w.resets ?? 0) > (b.resets ?? 0)) { best = w }
    }
    return best ?? u.windows.first
  }

  static func tone(_ percent: Double?) -> Color {
    let p = percent ?? 0
    return p >= 90 ? Theme.error : p >= 75 ? Theme.needs : Theme.dim
  }

  /// "Session", "Weekly", or the Mac's own label.
  static func name(_ w: Overview.Window) -> String {
    switch w.kind {
    case "session": return "Session"
    default:
      let t = w.label.replacingOccurrences(of: "Current ", with: "")
      return t.prefix(1).uppercased() + t.dropFirst()
    }
  }

  /// The plan, unless it only repeats the name ("OpenCode Go" under OpenCode reads "Go").
  static func plan(_ provider: String, _ u: Overview.Usage) -> String? {
    guard let p = u.plan, !p.isEmpty else { return nil }
    let name = providerName(provider)
    guard p.localizedCaseInsensitiveContains(name) else { return p }
    let rest = p.replacingOccurrences(of: name, with: "").trimmingCharacters(in: .whitespaces)
    return rest.isEmpty ? nil : rest
  }

  static func percent(_ w: Overview.Window) -> String { w.percent.map { "\(Int($0.rounded()))%" } ?? "–" }

  /// "Resets in 1 h 54 min" within a day, "Resets Mon 09:00" beyond: the Mac's `resetText`.
  static func resets(_ ms: Double?, _ now: Date = Date()) -> String? {
    guard let ms else { return nil }
    let s = ms / 1000 - now.timeIntervalSince1970
    if s <= 0 { return "Resets now" }
    if s < 86_400 {
      let m = Int((s / 60).rounded(.up))
      return m < 60 ? "Resets in \(m) min" : m % 60 == 0 ? "Resets in \(m / 60) h" : "Resets in \(m / 60) h \(m % 60) min"
    }
    let d = Date(timeIntervalSince1970: ms / 1000)
    return "Resets \(d.formatted(.dateTime.weekday(.abbreviated))) \(d.formatted(date: .omitted, time: .shortened))"
  }

  static func order(_ usage: [String: Overview.Usage]) -> [String] {
    let known = ["claude", "codex", "opencode", "antigravity"]
    return usage.keys.sorted { (known.firstIndex(of: $0) ?? 9, $0) < (known.firstIndex(of: $1) ?? 9, $1) }
  }
}

/// A thin rounded meter, 0...100.
struct Meter: View {
  let percent: Double?
  var height: CGFloat = 4
  var body: some View {
    GeometryReader { g in
      ZStack(alignment: .leading) {
        Capsule().fill(Theme.faint.opacity(0.22))
        if let p = percent {
          Capsule().fill(UsageLook.tone(p)).frame(width: max(height, g.size.width * min(1, max(0, p / 100))))
        }
      }
    }
    .frame(height: height)
    .animation(Theme.spring, value: percent)
    .accessibilityHidden(true)
  }
}

/// Home: one row per account, the tightest window only. A row opens the details, that account first.
struct UsageCard: View {
  let usage: [String: Overview.Usage]
  @State private var open: Pick?

  struct Pick: Identifiable {
    let id: String
  }

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      SectionTitle("Usage").accessibilityIdentifier("home.usage")
      VStack(spacing: 0) {
        ForEach(Array(UsageLook.order(usage).enumerated()), id: \.element) { i, k in
          if let u = usage[k] {
            if i > 0 { Divider().overlay(Theme.border).padding(.leading, 44) }
            Button {
              UISelectionFeedbackGenerator().selectionChanged()
              open = Pick(id: k)
            } label: { UsageRow(provider: k, usage: u) }
              .buttonStyle(PressStyle())
              .accessibilityHint("Shows every limit")
          }
        }
      }
      .background(Theme.card, in: RoundedRectangle(cornerRadius: 18, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 18, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    }
    .sheet(item: $open) { p in UsageDetail(usage: usage, first: p.id).presentationDetents([.medium, .large]) }
  }
}

/// Two lines: the mark, name, plan, a short meter and the percent (meters line up from row to row); the window and
/// its reset.
struct UsageRow: View {
  let provider: String
  let usage: Overview.Usage

  var body: some View {
    let w = UsageLook.tightest(usage)
    TimelineView(.periodic(from: .now, by: 30)) { ctx in
      HStack(alignment: .top, spacing: 12) {
        ProviderMark(provider: provider, size: 18).padding(.top, 1)
        VStack(alignment: .leading, spacing: 3) {
          HStack(alignment: .center, spacing: 6) {
            Text(providerName(provider)).font(.body.weight(.medium)).foregroundStyle(Theme.text).lineLimit(1)
            if let p = plan { Text(p).font(.subheadline).foregroundStyle(Theme.faint).lineLimit(1) }
            Spacer(minLength: 8)
            if let w {
              Meter(percent: w.percent).frame(width: 72)
              Text(UsageLook.percent(w)).font(.body.weight(.semibold).monospacedDigit()).foregroundStyle(Theme.text)
                .frame(minWidth: 48, alignment: .trailing).contentTransition(.numericText())
            }
          }
          Text(w.map { caption($0, ctx.date) } ?? "No reading yet").font(.footnote).foregroundStyle(Theme.faint).lineLimit(1)
        }
      }
      .padding(.horizontal, 14).padding(.vertical, 11)
      .contentShape(Rectangle())
    }
    .accessibilityElement(children: .ignore)
    .accessibilityLabel(label(w))
    .accessibilityAddTraits(.isButton)
    .accessibilityIdentifier("usage|\(provider)")
  }

  private var plan: String? { UsageLook.plan(provider, usage) }

  private func caption(_ w: Overview.Window, _ now: Date) -> String {
    [UsageLook.name(w), UsageLook.resets(w.resets, now)?.lowercasedFirst, usage.stale == true ? "may be out of date" : nil].compactMap { $0 }.joined(separator: " · ")
  }

  private func label(_ w: Overview.Window?) -> String {
    var s = "\(providerName(provider))\(plan.map { " \($0)" } ?? "")"
    if let w { s += ", \(UsageLook.name(w)) \(Int((w.percent ?? 0).rounded())) percent used\(UsageLook.resets(w.resets).map { ", \($0)" } ?? "")" }
    return s
  }
}

/// Every window of every account, on tap.
struct UsageDetail: View {
  let usage: [String: Overview.Usage]
  var first: String? = nil
  @Environment(\.dismiss) private var dismiss

  /// The tapped account first, then the rest in the usual order.
  private var ordered: [String] {
    let o = UsageLook.order(usage)
    guard let f = first, o.contains(f) else { return o }
    return [f] + o.filter { $0 != f }
  }

  var body: some View {
    NavigationStack {
      List {
        ForEach(ordered, id: \.self) { k in
          if let u = usage[k] {
            Section {
              ForEach(u.windows, id: \.self) { w in
                VStack(alignment: .leading, spacing: 8) {
                  HStack(alignment: .firstTextBaseline) {
                    Text(UsageLook.name(w)).foregroundStyle(Theme.text)
                    Spacer()
                    Text(w.percent == nil ? "–" : "\(UsageLook.percent(w)) used").font(.body.monospacedDigit()).foregroundStyle(Theme.text)
                  }
                  Meter(percent: w.percent)
                  if let r = UsageLook.resets(w.resets) {
                    Text(r).font(.footnote).foregroundStyle(Theme.faint)
                  }
                }
                .padding(.vertical, 4)
                .accessibilityElement(children: .combine)
              }
              if u.windows.isEmpty { Text("No reading yet").foregroundStyle(Theme.faint) }
            } header: {
              HStack(spacing: 8) {
                ProviderMark(provider: k, size: 15)
                Text(providerName(k)).font(.subheadline.weight(.semibold)).foregroundStyle(Theme.text)
                if let p = UsageLook.plan(k, u) { Text(p).font(.subheadline).foregroundStyle(Theme.faint) }
              }
              .textCase(nil)
            } footer: {
              if u.stale == true { Text("Your Mac couldn't read a newer figure; this one may be out of date.") }
            }
            .listRowBackground(Theme.card)
          }
        }
      }
      .scrollContentBackground(.hidden)
      .background(Theme.bg)
      .navigationTitle("Usage")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { ToolbarItem(placement: .confirmationAction) { Button("Done") { dismiss() } } }
    }
    .accessibilityIdentifier("usage.detail")
  }
}

extension String {
  var lowercasedFirst: String { prefix(1).lowercased() + dropFirst() }
  var nilIfEmpty: String? { isEmpty ? nil : self }
}
