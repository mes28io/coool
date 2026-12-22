// Replies and plans as they are meant to read on a narrow screen: headings, lists, quotes, code with its language and
// a Copy button, tables whose columns wrap (and scroll sideways only when they can't fit). Parsing is in
// RemoteProtocol's `Markdown`.

import RemoteProtocol
import SwiftUI

struct MarkdownView: View, Equatable {
  let text: String

  var body: some View {
    VStack(alignment: .leading, spacing: 10) {
      ForEach(Array(Markdown.blocks(text).enumerated()), id: \.offset) { _, b in block(b) }
    }
    .lineSpacing(2.5)
  }

  @ViewBuilder private func block(_ b: Markdown.Block) -> some View {
    switch b {
    case .heading(let l, let t):
      Text(Inline.text(t)).font(l == 1 ? .title3.weight(.semibold) : l == 2 ? .headline : .body.weight(.semibold))
        .foregroundStyle(Theme.text).padding(.top, 6).accessibilityAddTraits(.isHeader)
    case .bullet(let t, let depth): item("•", t, depth)
    case .numbered(let n, let t, let depth): item(n, t, depth)
    case .quote(let t):
      Text(Inline.text(t)).foregroundStyle(Theme.dim)
        .padding(.leading, 13)
        .overlay(alignment: .leading) { Capsule().fill(Theme.border).frame(width: 3) }
    case .code(let c, let lang): CodeBlock(code: c, lang: lang)
    case .para(let t): Text(Inline.text(t)).foregroundStyle(Theme.text)
    case .table(let head, let rows): TableBlock(head: head, rows: rows)
    case .rule: Divider().overlay(Theme.border)
    }
  }

  private func item(_ mark: String, _ t: String, _ depth: Int) -> some View {
    HStack(alignment: .firstTextBaseline, spacing: 8) {
      Text(mark).foregroundStyle(Theme.faint).monospacedDigit().frame(minWidth: 14, alignment: .leading)
      Text(Inline.text(t)).foregroundStyle(Theme.text)
    }
    .padding(.leading, CGFloat(depth) * 16)
  }
}

enum Inline {
  /// Bold, italic, code (on a soft ground) and links. A link to a file on the Mac opens nothing here, so it reads as
  /// text; web links are blue.
  static func text(_ s: String) -> AttributedString {
    var a = (try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace))) ?? AttributedString(s)
    for r in a.runs {
      if r.inlinePresentationIntent?.contains(.code) == true { a[r.range].backgroundColor = Theme.raised }
      if let l = r.link {
        if l.scheme == "https" || l.scheme == "http" { a[r.range].foregroundColor = Theme.working } else { a[r.range].link = nil }
      }
    }
    // Bare addresses ("https://…") are links too.
    let plain = String(a.characters)
    if plain.contains("://"), let d = try? NSDataDetector(types: NSTextCheckingResult.CheckingType.link.rawValue) {
      for m in d.matches(in: plain, range: NSRange(plain.startIndex..., in: plain)) {
        guard let u = m.url, u.scheme == "https" || u.scheme == "http", let r = Range(m.range, in: plain) else { continue }
        let lo = a.index(a.startIndex, offsetByCharacters: plain.distance(from: plain.startIndex, to: r.lowerBound))
        let hi = a.index(lo, offsetByCharacters: plain.distance(from: r.lowerBound, to: r.upperBound))
        if a[lo..<hi].runs.allSatisfy({ $0.link == nil }) {
          a[lo..<hi].link = u
          a[lo..<hi].foregroundColor = Theme.working
        }
      }
    }
    return a
  }
}

struct CodeBlock: View {
  let code: String
  let lang: String?

  var body: some View {
    VStack(alignment: .leading, spacing: 0) {
      HStack {
        Text(lang ?? "code").font(.caption).foregroundStyle(Theme.faint)
        Spacer()
        CopyButton(text: code, label: "Copy code")
      }
      .padding(.leading, 12).padding(.trailing, 2)
      ScrollView(.horizontal) {
        Text(coloured).font(.footnote.monospaced()).lineSpacing(2).foregroundStyle(Theme.text)
          .fixedSize(horizontal: true, vertical: true)
          .padding(.horizontal, 12).padding(.bottom, 12)
      }
      .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
      .modifier(MoreAside())
    }
    .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
  }

  private var coloured: AttributedString {
    let l = (lang ?? "").lowercased()
    guard !l.isEmpty, !["text", "txt", "md", "markdown", "plain", "console", "output"].contains(l), code.count < 6000 else { return AttributedString(code) }
    let comment = ["python", "py", "bash", "sh", "zsh", "shell", "ruby", "rb", "yaml", "yml", "toml"].contains(l) ? "#" : ["sql", "lua"].contains(l) ? "--" : "//"
    var out = AttributedString()
    for (i, line) in code.components(separatedBy: "\n").enumerated() {
      if i > 0 { out += AttributedString("\n") }
      out += Syntax.line(line, comment: comment)
    }
    return out
  }
}

/// Copies, and says so for a moment.
struct CopyButton: View {
  let text: String
  let label: String
  @State private var done = false

  var body: some View {
    Button {
      UIPasteboard.general.string = text
      UINotificationFeedbackGenerator().notificationOccurred(.success)
      withAnimation(Theme.settle) { done = true }
      Task {
        try? await Task.sleep(for: .seconds(1.6))
        withAnimation(Theme.settle) { done = false }
      }
    } label: {
      Label(done ? "Copied" : "Copy", systemImage: done ? "checkmark" : "square.on.square")
        .labelStyle(TightLabel()).font(.caption.weight(.medium)).foregroundStyle(done ? Theme.doneText : Theme.dim)
        .padding(.horizontal, 10).frame(minHeight: 36).contentShape(Rectangle())
    }
    .buttonStyle(PressStyle())
    .accessibilityLabel(done ? "Copied" : label)
    .accessibilityIdentifier("copy")
  }
}

/// A table: each column as wide as its words need, at most about half the screen, its text wrapping. It fills the
/// width when it fits, and scrolls sideways when even the wrapped columns don't.
/// Something wide says so: it fades out at the side while there is more there (iOS 17: its scroll bar alone).
struct MoreAside: ViewModifier {
  @State private var more = false
  func body(content: Content) -> some View {
    if #available(iOS 18.0, *) {
      content
        .onScrollGeometryChange(for: Bool.self) { $0.contentOffset.x + $0.containerSize.width < $0.contentSize.width - 6 } action: { _, m in more = m }
        .overlay(alignment: .trailing) {
          LinearGradient(colors: [Theme.card.opacity(0), Theme.card], startPoint: .leading, endPoint: .trailing)
            .frame(width: 36).opacity(more ? 1 : 0).allowsHitTesting(false).animation(Theme.calm, value: more)
        }
    } else { content }
  }
}

struct TableBlock: View {
  let head: [String]
  let rows: [[String]]
  @State private var width: CGFloat = 0
  @ScaledMetric(relativeTo: .subheadline) private var unit: CGFloat = 1

  var body: some View {
    let w = widths(max(0, width))
    ScrollView(.horizontal) {
      VStack(alignment: .leading, spacing: 0) {
        row(head, w, header: true)
        ForEach(Array(rows.enumerated()), id: \.offset) { _, r in
          Divider().overlay(Theme.border)
          row(r, w, header: false)
        }
      }
    }
    .scrollBounceBehavior(.basedOnSize, axes: .horizontal)
    .modifier(MoreAside())
    .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    .background(Theme.card, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
    .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
    .accessibilityElement(children: .ignore)
    .accessibilityLabel("Table. " + rows.map { r in zip(head, r).map { "\($0): \($1)" }.joined(separator: ", ") }.joined(separator: ". "))
    .accessibilityIdentifier("table")
  }

  private func row(_ cells: [String], _ w: [CGFloat], header: Bool) -> some View {
    HStack(alignment: .top, spacing: 0) {
      ForEach(Array(cells.enumerated()), id: \.offset) { i, c in
        Text(Inline.text(c))
          .font(header ? .footnote.weight(.semibold) : .subheadline)
          .foregroundStyle(header ? Theme.dim : Theme.text)
          .fixedSize(horizontal: false, vertical: true)
          .padding(.horizontal, 10).padding(.vertical, 9)
          .frame(width: i < w.count ? w[i] : 80, alignment: .topLeading)
      }
    }
    .background(header ? Theme.raised.opacity(0.6) : .clear)
  }

  private func widths(_ room: CGFloat) -> [CGFloat] {
    let font = UIFont.systemFont(ofSize: 15 * unit)
    func measure(_ s: String) -> CGFloat { (String(Inline.text(s).characters) as NSString).size(withAttributes: [.font: font]).width }
    let most = max(120, room * 0.55)
    let natural = head.indices.map { i -> CGFloat in
      let cells = [head[i]] + rows.prefix(60).map { $0[i] }
      let whole = cells.map(measure).max() ?? 0
      // Never narrower than its longest word (within reason), so words don't break.
      let word = cells.flatMap { $0.split(separator: " ") }.map { measure(String($0)) }.max() ?? 0
      return max(min(whole, most), min(word, most * 1.4)) + 22
    }
    let sum = natural.reduce(0, +)
    guard room > 0, sum > 0 else { return natural }
    if sum <= room { return natural.map { $0 * room / sum } }
    // A little too wide: squeeze the wide columns before scrolling.
    if sum <= room * 1.35 {
      let floor: CGFloat = 76
      let spare = natural.map { max(0, $0 - floor) }.reduce(0, +)
      if spare >= sum - room { return natural.map { $0 - max(0, $0 - floor) * (sum - room) / spare } }
    }
    return natural
  }
}
