// The pictures of a chat, the person's and the agent's (what it saw in the Browser, the Simulator, the sandbox Mac):
// inline as one picture at its own shape or a small grid, asked for as they come on screen, with a loading and a
// "didn't arrive" state; a tap opens them full screen to pinch, swipe between, share and save.

import Photos
import RemoteProtocol
import SwiftUI

/// The agent's pictures under a step or a reply.
struct PictureGrid: View {
  let session: String
  let images: [ImageRef]
  var caption: String? = nil
  @Environment(RemoteStore.self) private var store
  @State private var open: Opened?

  struct Opened: Identifiable { let id: Int }

  var body: some View {
    let shown = Array(images.prefix(4))
    VStack(alignment: .leading, spacing: 6) {
      if shown.count == 1 {
        single(shown[0])
      } else {
        LazyVGrid(columns: [GridItem(.flexible(), spacing: 6), GridItem(.flexible(), spacing: 6)], spacing: 6) {
          ForEach(Array(shown.enumerated()), id: \.offset) { i, r in
            // A square tile that the picture fills from its top (the top of a screen says what it is).
            Color.clear.aspectRatio(1, contentMode: .fit)
              .overlay(alignment: .top) { tile(r, i, .top) }
              .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
              .overlay {
                if i == 3, images.count > 4 {
                  Color.black.opacity(0.5).clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous)).allowsHitTesting(false)
                  Text("+\(images.count - 4)").font(.title2.weight(.semibold)).foregroundStyle(.white)
                }
              }
              .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
          }
        }
      }
      if let c = caption ?? (images.count == 1 ? images[0].caption : nil), !c.isEmpty {
        Text(c).font(.footnote).foregroundStyle(Theme.dim).fixedSize(horizontal: false, vertical: true)
      }
    }
    .frame(maxWidth: .infinity, alignment: .leading)
    .fullScreenCover(item: $open) { Lightbox(session: session, images: images, index: $0.id) }
  }

  /// One picture at its own shape: a wide page fills the width, a tall phone screen stays under half the screen.
  @ViewBuilder private func single(_ r: ImageRef) -> some View {
    let size = store.images[r.key]?.size ?? CGSize(width: 4, height: 3)
    let ratio = max(0.4, min(3, size.width / max(1, size.height)))
    tile(r, 0)
      .aspectRatio(ratio, contentMode: .fit)
      .frame(maxHeight: 300)
      .clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 12, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
  }

  private func tile(_ r: ImageRef, _ i: Int, _ from: Alignment = .center) -> some View {
    PictureButton(session: session, ref: r, picture: { img in
      // (Overlaid, so what is cut off isn't there to tap: it would lie over the next picture.)
      Color.clear.overlay(alignment: from) { img.resizable().scaledToFill() }.clipped().contentShape(Rectangle())
        .overlay(alignment: .bottomLeading) { if r.video == true { MovieTag().padding(6) } }
    }) { open = Opened(id: i) }
  }
}

/// A picture, or what is happening with it: on its way, or didn't arrive (a tap asks again).
struct PictureButton<V: View>: View {
  let session: String
  let ref: ImageRef
  @ViewBuilder let picture: (Image) -> V
  let open: () -> Void
  @Environment(RemoteStore.self) private var store

  var body: some View {
    let img = store.images[ref.key], failed = store.imageFailed.contains(ref.key)
    let changed = store.imageWhy[ref.key]?.contains("changed") == true
    Button {
      if img != nil { open() } else if failed { store.wantImage(session, ref.key, again: true) }
    } label: {
      if let img {
        picture(Image(uiImage: img))
      } else {
        ZStack {
          Theme.raised
          if failed {
            VStack(spacing: 6) {
              Image(systemName: "arrow.clockwise").font(.body.weight(.medium))
              Text(changed ? "Changed since it was shown" : "Didn't load").font(.caption).multilineTextAlignment(.center)
            }
            .foregroundStyle(Theme.dim)
          } else {
            ProgressView().tint(Theme.faint)
          }
        }
      }
    }
    .buttonStyle(PressStyle())
    .onAppear { store.wantImage(session, ref.key) }
    .accessibilityLabel(img != nil ? "\(ref.video == true ? "Movie still" : "Picture"): \(ref.caption ?? ref.name ?? "from the chat")" : failed ? "\(changed ? "The picture changed since it was shown" : "Picture didn't load"). Tap to try again" : "Picture loading")
    .accessibilityIdentifier("chat.image|\(ref.key)")
  }
}

/// On the still of a movie: it doesn't play here, so no play button.
struct MovieTag: View {
  var body: some View {
    Label("Movie, on your Mac", systemImage: "film").font(.caption2.weight(.semibold)).foregroundStyle(.white).lineLimit(1)
      .padding(.horizontal, 8).padding(.vertical, 4).background(.black.opacity(0.6), in: Capsule())
  }
}

/// A picture the person sent, in their bubble's column.
struct ChatImage: View {
  let session: String
  let images: [ImageRef]
  let index: Int
  var side: CGFloat = 120
  @State private var open = false

  var body: some View {
    PictureButton(session: session, ref: images[index], picture: { img in
      // (Overlaid, so what is cut off isn't there to tap either.)
      Color.clear.frame(width: side, height: side).overlay { img.resizable().scaledToFill() }.clipped().contentShape(Rectangle())
    }) { open = true }
      .frame(width: side, height: side)
      .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
      .overlay(RoundedRectangle(cornerRadius: 14, style: .continuous).strokeBorder(Theme.border, lineWidth: 0.5))
      .fullScreenCover(isPresented: $open) { Lightbox(session: session, images: images, index: index) }
  }
}

/// Pictures full screen: swipe between them, pinch or double tap to zoom, swipe down to close, share, save.
struct Lightbox: View {
  let session: String
  let images: [ImageRef]
  @State var index: Int
  @Environment(RemoteStore.self) private var store
  @Environment(\.dismiss) private var dismiss
  @State private var drag: CGFloat = 0
  @State private var zoomed = false
  @State private var said: String?

  init(session: String, images: [ImageRef], index: Int) {
    self.session = session
    self.images = images
    _index = State(initialValue: index)
  }

  private var current: UIImage? { images.indices.contains(index) ? store.images[images[index].key] : nil }

  var body: some View {
    ZStack {
      Color.black.opacity(max(0.4, 1 - abs(drag) / 600)).ignoresSafeArea()
      TabView(selection: $index) {
        ForEach(Array(images.enumerated()), id: \.offset) { i, r in
          Group {
            if let img = store.images[r.key] {
              ZoomView(image: img, zoomed: $zoomed, drag: $drag) { dismiss() }
                .accessibilityElement()
                .accessibilityLabel(r.caption ?? r.name ?? "Picture")
                .accessibilityIdentifier("lightbox.picture|\(i)")
            } else {
              PictureButton(session: session, ref: r, picture: { $0.resizable().scaledToFit() }) {}
                .frame(width: 200, height: 200).clipShape(RoundedRectangle(cornerRadius: 14))
            }
          }
          .tag(i)
        }
      }
      .tabViewStyle(.page(indexDisplayMode: .never))
      .ignoresSafeArea()
      .offset(y: drag)
      VStack {
        HStack(spacing: 10) {
          round("xmark", "Close") { dismiss() }.accessibilityIdentifier("lightbox.close")
          Spacer()
          if images.count > 1 {
            Text("\(index + 1) of \(images.count)").font(.subheadline.weight(.medium).monospacedDigit()).foregroundStyle(.white)
              .padding(.horizontal, 12).frame(height: 32).background(.black.opacity(0.55), in: Capsule())
              .accessibilityIdentifier("lightbox.count")
          }
          Spacer()
          if let img = current {
            ShareLink(item: Image(uiImage: img), preview: SharePreview(images[index].caption ?? images[index].name ?? "Picture", image: Image(uiImage: img))) { glyph("square.and.arrow.up") }
              .accessibilityLabel("Share").accessibilityIdentifier("lightbox.share")
            round("square.and.arrow.down", "Save to Photos") { save(img) }.accessibilityIdentifier("lightbox.save")
          }
        }
        Spacer()
        if let t = said ?? images[index].caption ?? (images[index].video == true ? "A still. The movie is on your Mac." : nil), !t.isEmpty {
          Text(t).font(.footnote).foregroundStyle(.white).multilineTextAlignment(.center)
            .padding(.horizontal, 12).padding(.vertical, 8).background(.black.opacity(0.6), in: RoundedRectangle(cornerRadius: 12, style: .continuous))
            .accessibilityIdentifier("lightbox.caption")
        }
      }
      .padding(.horizontal, 12).padding(.vertical, 8)
      .opacity(drag == 0 ? 1 : 0)
    }
    .statusBarHidden()
    .presentationBackground(.clear)
  }

  private func glyph(_ icon: String) -> some View {
    Image(systemName: icon).font(.body.weight(.semibold)).foregroundStyle(.white)
      .frame(width: 44, height: 44).background(Color(white: 0.2).opacity(0.85), in: Circle())
  }

  private func round(_ icon: String, _ label: String, _ action: @escaping () -> Void) -> some View {
    Button(action: action) { glyph(icon) }.accessibilityLabel(label)
  }

  private func save(_ img: UIImage) {
    PHPhotoLibrary.requestAuthorization(for: .addOnly) { s in
      guard s == .authorized || s == .limited else {
        Task { @MainActor in say("Allow coool Remote to add photos in Settings > Privacy & Security > Photos.") }
        return
      }
      PHPhotoLibrary.shared().performChanges { PHAssetChangeRequest.creationRequestForAsset(from: img) } completionHandler: { ok, _ in
        Task { @MainActor in
          UINotificationFeedbackGenerator().notificationOccurred(ok ? .success : .error)
          say(ok ? "Saved to Photos" : "Photos couldn't save it.")
        }
      }
    }
  }

  private func say(_ t: String) {
    withAnimation(Theme.settle) { said = t }
    Task {
      try? await Task.sleep(for: .seconds(2.5))
      withAnimation(Theme.settle) { if said == t { said = nil } }
    }
  }
}

/// A zoomable picture on UIScrollView, whose pinch, pan and bounce are the ones people know from Photos.
struct ZoomView: UIViewRepresentable {
  let image: UIImage
  @Binding var zoomed: Bool
  @Binding var drag: CGFloat
  let close: () -> Void

  func makeCoordinator() -> Coordinator { Coordinator(self) }

  func makeUIView(context: Context) -> Zoom {
    let v = Zoom()
    v.picture.image = image
    v.delegate = context.coordinator
    let twice = UITapGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.twice(_:)))
    twice.numberOfTapsRequired = 2
    v.addGestureRecognizer(twice)
    let pull = UIPanGestureRecognizer(target: context.coordinator, action: #selector(Coordinator.pull(_:)))
    pull.delegate = context.coordinator
    v.addGestureRecognizer(pull)
    return v
  }

  func updateUIView(_ v: Zoom, context: Context) {
    context.coordinator.parent = self
    if v.picture.image !== image { v.picture.image = image }
  }

  final class Zoom: UIScrollView {
    let picture = UIImageView()
    private var laid = CGSize.zero
    override init(frame: CGRect) {
      super.init(frame: frame)
      picture.contentMode = .scaleAspectFit
      addSubview(picture)
      maximumZoomScale = 6
      showsHorizontalScrollIndicator = false
      showsVerticalScrollIndicator = false
      contentInsetAdjustmentBehavior = .never
    }
    required init?(coder: NSCoder) { nil }
    override func layoutSubviews() {
      super.layoutSubviews()
      guard laid != bounds.size else { return }
      laid = bounds.size
      zoomScale = 1
      picture.frame = CGRect(origin: .zero, size: bounds.size)
      contentSize = bounds.size
    }
  }

  final class Coordinator: NSObject, UIScrollViewDelegate, UIGestureRecognizerDelegate {
    var parent: ZoomView
    init(_ p: ZoomView) { parent = p }
    func viewForZooming(in v: UIScrollView) -> UIView? { (v as? Zoom)?.picture }
    func scrollViewDidEndZooming(_ v: UIScrollView, with view: UIView?, atScale s: CGFloat) { parent.zoomed = s > 1.01 }

    @objc func twice(_ g: UITapGestureRecognizer) {
      guard let v = g.view as? Zoom else { return }
      if v.zoomScale > 1.01 { v.setZoomScale(1, animated: true) } else {
        let p = g.location(in: v.picture), s = CGSize(width: v.bounds.width / 2.5, height: v.bounds.height / 2.5)
        v.zoom(to: CGRect(x: p.x - s.width / 2, y: p.y - s.height / 2, width: s.width, height: s.height), animated: true)
      }
    }

    @objc func pull(_ g: UIPanGestureRecognizer) {
      let y = g.translation(in: g.view?.window).y
      switch g.state {
      case .changed: parent.drag = y
      case .ended:
        if abs(y) > 110 || abs(g.velocity(in: g.view).y) > 900 { parent.close() } else { withAnimation(Theme.spring) { parent.drag = 0 } }
      default: withAnimation(Theme.spring) { parent.drag = 0 }
      }
    }

    /// Only a mostly vertical pull on a picture that isn't zoomed: sideways belongs to the pages.
    func gestureRecognizerShouldBegin(_ g: UIGestureRecognizer) -> Bool {
      guard let p = g as? UIPanGestureRecognizer, let v = g.view as? Zoom else { return true }
      let d = p.velocity(in: v)
      return v.zoomScale <= 1.01 && abs(d.y) > abs(d.x) * 1.3
    }
  }
}
