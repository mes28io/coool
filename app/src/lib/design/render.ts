// The Design panel's renderer (APP_SPEC "Design panel", "Rendering"): Canvas 2D. `drawScene` paints the page's nodes
// (only what intersects the viewport, in paint order, clipped by their frames); `drawOverlay` paints the person's
// selection, handles, guides, agent outlines and pins on a second canvas above it, so moving a selection never has to
// repaint the whole scene. The same drawing makes PNG exports and the `design_render` pictures (`renderNodePng`), so
// what the agent sees is what the person sees. `measureTexts` measures auto-sized texts with the same font code.

import { api } from "../backend";
import { clips, corners, css, cssFont, drawList, dropShadow, fillColor, firstStroke, fontOf, isFramelike, wrapText } from "./doc.ts";
import type { Item } from "./doc.ts";
import type { Box, Guide } from "./geometry.ts";
import { visibleRect } from "./panelRules.ts";
import type { Camera } from "./panelRules.ts";
import type { DNode, Doc, Pin } from "./types.ts";

// ---------- colours (coool's tokens, read once per theme) ----------

export interface Colors {
  dark: boolean;
  canvas: string;
  label: string;
  accent: string;
  guide: string;
  placeholder: string;
  placeholderLine: string;
  pill: string;
  pillText: string;
  handle: string;
  presence: [string, string, string];
}

let cached: { key: string; colors: Colors } | null = null;

export function themeColors(): Colors {
  const root = document.documentElement;
  const dark = root.dataset.theme !== "light";
  const cs = getComputedStyle(root);
  const v = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  const accent = v("--status-running", "#0a84ff");
  const key = `${dark}|${accent}|${v("--presence-1", "")}`;
  if (cached?.key === key) return cached.colors;
  const colors: Colors = {
    dark,
    canvas: dark ? "#111112" : "#E8E8EA",
    label: v("--dim", dark ? "#b4b4b4" : "#5d5d5d"),
    accent,
    guide: "#FF3B7F",
    placeholder: dark ? "#2c2c2e" : "#DADADD",
    placeholderLine: dark ? "#3a3a3d" : "#C8C8CC",
    pill: accent,
    pillText: "#FFFFFF",
    handle: "#FFFFFF",
    presence: [v("--presence-0", accent), v("--presence-1", "#5e5ce6"), v("--presence-2", "#2a9fbc")],
  };
  cached = { key, colors };
  return colors;
}

// ---------- images ----------

type Img = HTMLImageElement;

/** A project's pictures, loaded through `designAsset` (a data URL) and kept: `get` answers at once (null while loading). */
export class Assets {
  private m = new Map<string, { img: Img | null; p: Promise<Img | null> }>();
  private listeners = new Set<() => void>();
  constructor(readonly cwd: string) {}

  onLoad(f: () => void) {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  }

  get(src: string): Img | null {
    const e = this.m.get(src) ?? this.start(src);
    return e.img;
  }

  load(src: string): Promise<Img | null> {
    return (this.m.get(src) ?? this.start(src)).p;
  }

  private start(src: string) {
    const entry: { img: Img | null; p: Promise<Img | null> } = { img: null, p: Promise.resolve(null) };
    entry.p = api()
      .designAsset(this.cwd, src)
      .then(
        (url) =>
          new Promise<Img | null>((res) => {
            const img = new Image();
            img.onload = () => {
              entry.img = img;
              this.listeners.forEach((f) => f());
              res(img);
            };
            img.onerror = () => res(null);
            img.src = url;
          }),
        () => null,
      );
    this.m.set(src, entry);
    return entry;
  }
}

const assetStores = new Map<string, Assets>();
export function assetsFor(cwd: string): Assets {
  let a = assetStores.get(cwd);
  if (!a) assetStores.set(cwd, (a = new Assets(cwd)));
  return a;
}

// ---------- text ----------

let measureCtx: CanvasRenderingContext2D | null = null;
function mctx(): CanvasRenderingContext2D {
  if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d")!;
  return measureCtx;
}

const setSpacing = (ctx: CanvasRenderingContext2D, px: number) => {
  if ("letterSpacing" in ctx) (ctx as unknown as { letterSpacing: string }).letterSpacing = `${px}px`;
};

const wrapCache = new Map<string, string[]>();

/** The lines of a text node (wrapped at its width unless it is auto-width), measured with `ctx`'s current font. */
function linesOf(ctx: CanvasRenderingContext2D, n: DNode, fontKey: string): string[] {
  const text = n.text ?? "";
  const width = (n.textSize ?? "auto-width") === "auto-width" ? null : n.w;
  const key = `${fontKey}|${width}|${text}`;
  let l = wrapCache.get(key);
  if (!l) {
    l = wrapText(text, width, (s) => ctx.measureText(s).width);
    if (wrapCache.size > 4000) wrapCache.clear();
    wrapCache.set(key, l);
  }
  return l;
}

/** Real sizes for the auto-sized texts (all of the document's, or `ids`): `[w, h]` as the canvas draws them. */
export function measureTexts(doc: Doc, ids?: string[]): Record<string, [number, number]> {
  const ctx = mctx();
  const out: Record<string, [number, number]> = {};
  for (const id of ids ?? Object.keys(doc.nodes)) {
    const n = doc.nodes[id];
    if (!n || n.type !== "text" || n.master) continue;
    const mode = n.textSize ?? "auto-width";
    if (mode === "fixed") continue;
    const f = fontOf(doc, n);
    ctx.font = cssFont(f);
    setSpacing(ctx, f.letterSpacing);
    const lines = linesOf(ctx, n, `${ctx.font}|${f.letterSpacing}`);
    const h = Math.max(1, lines.length) * f.lineHeight;
    if (mode === "auto-height") {
      out[id] = [n.w, Math.round(h * 100) / 100];
      continue;
    }
    let w = 0;
    for (const l of lines) w = Math.max(w, ctx.measureText(l).width);
    out[id] = [Math.round(Math.max(1, w) * 100) / 100, Math.round(h * 100) / 100];
  }
  return out;
}

// ---------- the scene ----------

export interface SceneSize {
  /** CSS px */
  w: number;
  h: number;
  dpr: number;
}

/** A drag's preview: these nodes (and what is under them) shown moved, and these boxes shown resized. */
export interface Preview {
  moved: Set<string>;
  dx: number;
  dy: number;
  override?: Map<string, Box>;
}

export interface SceneOptions {
  /** Draw the artboard names and the top-level shadow (the canvas; not exports). */
  chrome?: boolean;
  /** Canvas background; null leaves it transparent (exports). */
  background?: string | null;
  preview?: Preview | null;
  /** A text being edited in place: not drawn (the editor draws it). */
  skip?: string | null;
}

declare global {
  interface Window {
    __designPerf?: { frames: number; lastMs: number; maxMs: number };
  }
}

const sameClip = (a: Item["clip"], b: Item["clip"]) => a === b || (!!a && !!b && a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h);

function rrect(ctx: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: [number, number, number, number]) {
  ctx.beginPath();
  if (!r[0] && !r[1] && !r[2] && !r[3]) return ctx.rect(x, y, w, h);
  const m = Math.max(0, Math.min(w, h) / 2);
  ctx.roundRect(x, y, w, h, r.map((v) => Math.max(0, Math.min(v, m))));
}

function shapePath(ctx: CanvasRenderingContext2D, n: DNode, x: number, y: number, w: number, h: number) {
  if (n.type === "ellipse") {
    ctx.beginPath();
    ctx.ellipse(x + w / 2, y + h / 2, Math.max(0, w / 2), Math.max(0, h / 2), 0, 0, Math.PI * 2);
  } else rrect(ctx, x, y, w, h, corners(n));
}

function effectiveOpacity(doc: Doc, n: DNode): number {
  let o = n.opacity ?? 1;
  let at = n.parent;
  for (let i = 0; i < 64; i++) {
    const p = doc.nodes[at];
    if (!p) break;
    if (p.opacity !== undefined) o *= p.opacity;
    at = p.parent;
  }
  return o;
}

export function drawScene(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: Colors = themeColors()) {
  const t0 = performance.now();
  const { w, h, dpr } = size;
  const z = cam.zoom;
  const chrome = opts.chrome ?? true;
  const bg = opts.background === undefined ? colors.canvas : opts.background;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.globalAlpha = 1;
  ctx.clearRect(0, 0, w * dpr, h * dpr);
  if (bg) {
    ctx.fillStyle = bg;
    ctx.fillRect(0, 0, w * dpr, h * dpr);
  }
  const view = visibleRect(cam, size);
  const pv = opts.preview ?? null;
  // The camera first, then save: each clip change restores to this state (camera kept, no clip).
  ctx.setTransform(dpr * z, 0, 0, dpr * z, -cam.x * z * dpr, -cam.y * z * dpr);
  ctx.save();
  let curClip: Item["clip"] = null;
  const labels: Item[] = [];
  for (let i = 0; i < items.length; i++) {
    let it = items[i];
    if (it.hidden) continue;
    let dx = 0;
    let dy = 0;
    if (pv) {
      const o = pv.override?.get(it.id);
      if (o) it = { ...it, x: o.x, y: o.y, w: o.w, h: o.h };
      else if (pv.moved.has(it.id)) {
        dx = pv.dx;
        dy = pv.dy;
      }
    }
    const n = it.n;
    if (opts.skip && it.id === opts.skip) continue;
    const x = it.x + dx;
    const y = it.y + dy;
    const sh = dropShadow(n);
    const m = 2 + (sh ? sh.blur + Math.abs(sh.x) + Math.abs(sh.y) : 0) + (chrome && it.depth === 0 ? 24 : 0);
    if (x + it.w + m < view.x || y + it.h + m < view.y || x - m > view.x + view.w || y - m > view.y + view.h) continue;
    if (it.clip) {
      const c = it.clip;
      if (c.x + dx + c.w < view.x || c.y + dy + c.h < view.y || c.x + dx > view.x + view.w || c.y + dy > view.y + view.h) continue;
    }
    if (chrome && it.depth === 0 && (n.type === "frame" || n.type === "component")) labels.push(it);
    if (n.type === "group") continue;
    // A node being dragged is drawn unclipped (it may leave its frame).
    const want = dx || dy ? null : it.clip;
    if (!sameClip(want, curClip)) {
      ctx.restore();
      ctx.save();
      if (want) {
        ctx.beginPath();
        ctx.rect(want.x, want.y, want.w, want.h);
        ctx.clip();
      }
      curClip = want;
    }
    ctx.globalAlpha = effectiveOpacity(doc, n);
    drawNode(ctx, doc, n, it, x, y, z, dpr, assets, colors, chrome);
  }
  ctx.restore();
  ctx.globalAlpha = 1;
  if (chrome) drawFrameLabels(ctx, labels, cam, dpr, colors, pv);
  const ms = performance.now() - t0;
  const perf = (window.__designPerf ??= { frames: 0, lastMs: 0, maxMs: 0 });
  perf.frames++;
  perf.lastMs = ms;
  perf.maxMs = Math.max(perf.maxMs, ms);
}

function drawNode(ctx: CanvasRenderingContext2D, doc: Doc, n: DNode, it: Item, x: number, y: number, z: number, dpr: number, assets: (src: string) => Img | null | undefined, colors: Colors, chrome: boolean) {
  const { w, h } = it;
  const fill = css(doc, fillColor(n));
  const st0 = firstStroke(n);
  const stroke = st0 ? css(doc, st0.color) : null;
  const sw = st0?.width ?? 0;
  const k = z * dpr;
  if (n.type === "line") {
    if (!stroke || sw <= 0) return;
    ctx.beginPath();
    if (n.flip) {
      ctx.moveTo(x, y + h);
      ctx.lineTo(x + w, y);
    } else {
      ctx.moveTo(x, y);
      ctx.lineTo(x + w, y + h);
    }
    ctx.strokeStyle = stroke;
    ctx.lineWidth = sw;
    ctx.lineCap = "round";
    withShadow(ctx, n, doc, k, () => ctx.stroke());
    return;
  }
  if (n.type === "text") return drawText(ctx, doc, n, x, y, w, h, z, k);
  if (w <= 0 || h <= 0) return;
  shapePath(ctx, n, x, y, w, h);
  const top = chrome && it.depth === 0 && (n.type === "frame" || n.type === "component");
  if (fill) {
    ctx.fillStyle = fill;
    if (dropShadow(n)) withShadow(ctx, n, doc, k, () => ctx.fill());
    else if (top && fill.length === 7) {
      ctx.shadowColor = colors.dark ? "rgba(0,0,0,0.55)" : "rgba(0,0,0,0.16)";
      ctx.shadowBlur = 14 * k;
      ctx.shadowOffsetY = 3 * k;
      ctx.fill();
      ctx.shadowColor = "transparent";
      ctx.shadowBlur = 0;
      ctx.shadowOffsetY = 0;
    } else ctx.fill();
  } else if (n.type === "image" && !n.src) {
    ctx.fillStyle = colors.placeholder;
    ctx.fill();
  }
  if (n.type === "image") drawImage(ctx, n, x, y, w, h, assets, colors, z, k);
  if (stroke && sw > 0) {
    // Drawn inside: clip to the shape and stroke twice the width.
    shapePath(ctx, n, x, y, w, h);
    ctx.save();
    ctx.clip();
    shapePath(ctx, n, x, y, w, h);
    ctx.strokeStyle = stroke;
    ctx.lineWidth = sw * 2;
    if (!fill && dropShadow(n)) withShadow(ctx, n, doc, k, () => ctx.stroke());
    else ctx.stroke();
    ctx.restore();
  }
}

function withShadow(ctx: CanvasRenderingContext2D, n: DNode, doc: Doc, k: number, draw: () => void) {
  const s = dropShadow(n);
  const c = s ? css(doc, s.color) : null;
  if (s && c) {
    ctx.shadowColor = c;
    ctx.shadowBlur = Math.max(0, s.blur) * k;
    ctx.shadowOffsetX = s.x * k;
    ctx.shadowOffsetY = s.y * k;
  }
  draw();
  if (s && c) {
    ctx.shadowColor = "transparent";
    ctx.shadowBlur = 0;
    ctx.shadowOffsetX = 0;
    ctx.shadowOffsetY = 0;
  }
}

function drawImage(ctx: CanvasRenderingContext2D, n: DNode, x: number, y: number, w: number, h: number, assets: (src: string) => Img | null | undefined, colors: Colors, z: number, k: number) {
  const img = n.src ? assets(n.src) : null;
  ctx.save();
  shapePath(ctx, n, x, y, w, h);
  ctx.clip();
  if (!img) {
    // A neutral placeholder: loading, missing, or no picture yet.
    ctx.fillStyle = colors.placeholder;
    ctx.fillRect(x, y, w, h);
    ctx.strokeStyle = colors.placeholderLine;
    ctx.lineWidth = 1 / z;
    ctx.beginPath();
    ctx.moveTo(x, y);
    ctx.lineTo(x + w, y + h);
    ctx.moveTo(x + w, y);
    ctx.lineTo(x, y + h);
    ctx.stroke();
  } else {
    const iw = img.naturalWidth || 1;
    const ih = img.naturalHeight || 1;
    const fit = n.fit ?? "cover";
    let dw = w;
    let dh = h;
    if (fit !== "stretch") {
      const s = fit === "cover" ? Math.max(w / iw, h / ih) : Math.min(w / iw, h / ih);
      dw = iw * s;
      dh = ih * s;
    }
    ctx.imageSmoothingQuality = "high";
    ctx.drawImage(img, x + (w - dw) / 2, y + (h - dh) / 2, dw, dh);
  }
  ctx.restore();
  void k;
}

function drawText(ctx: CanvasRenderingContext2D, doc: Doc, n: DNode, x: number, y: number, w: number, _h: number, z: number, k: number) {
  const f = fontOf(doc, n);
  if (f.size * z < 1.5) return;
  const color = css(doc, fillColor(n)) ?? "#111111";
  ctx.font = cssFont(f);
  setSpacing(ctx, f.letterSpacing);
  ctx.fillStyle = color;
  ctx.textBaseline = "middle";
  const lines = linesOf(ctx, n, `${ctx.font}|${f.letterSpacing}`);
  const align = f.align === "center" ? "center" : f.align === "right" ? "right" : "left";
  ctx.textAlign = align;
  const ax = align === "center" ? x + w / 2 : align === "right" ? x + w : x;
  const draw = () => {
    for (let i = 0; i < lines.length; i++) ctx.fillText(lines[i], ax, y + i * f.lineHeight + f.lineHeight / 2);
  };
  withShadow(ctx, n, doc, k, draw);
  ctx.textAlign = "left";
  setSpacing(ctx, 0);
}

// ---------- artboard names ----------

const UI_FONT = `500 11px system-ui, -apple-system, "Helvetica Neue", sans-serif`;

/** An artboard's name label in screen px (above its top-left, constant size), or null when it is too small to show. */
export function labelRect(it: Item, cam: Camera, ctx?: CanvasRenderingContext2D): { x: number; y: number; w: number; h: number; text: string } | null {
  const sw = it.w * cam.zoom;
  if (sw < 28) return null;
  const c = ctx ?? mctx();
  c.font = UI_FONT;
  let text = it.n.name?.trim() || "Frame";
  const max = Math.max(24, sw);
  if (c.measureText(text).width > max) {
    while (text.length > 1 && c.measureText(`${text}…`).width > max) text = text.slice(0, -1);
    text += "…";
  }
  return { x: (it.x - cam.x) * cam.zoom, y: (it.y - cam.y) * cam.zoom - 20, w: Math.min(max, c.measureText(text).width), h: 16, text };
}

function drawFrameLabels(ctx: CanvasRenderingContext2D, labels: Item[], cam: Camera, dpr: number, colors: Colors, pv: Preview | null) {
  ctx.save();
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.font = UI_FONT;
  ctx.textBaseline = "middle";
  for (const it of labels) {
    const moved = pv?.moved.has(it.id);
    const r = labelRect(moved ? { ...it, x: it.x + pv!.dx, y: it.y + pv!.dy } : it, cam, ctx);
    if (!r) continue;
    ctx.fillStyle = it.n.type === "component" ? colors.presence[1] : colors.label;
    ctx.fillText(r.text, r.x, r.y + r.h / 2);
  }
  ctx.restore();
}

// ---------- the overlay ----------

export interface TouchOutline {
  boxes: Box[];
  label: string;
  /** 0..2: the presence tint */
  tint: number;
  alpha: number;
}

export interface OverlayModel {
  selection: Box[];
  union: Box | null;
  handles: boolean;
  hover: Box | null;
  /** Selected / hovered artboards: their names are drawn again in the accent over the scene's. */
  highlightLabels: { it: Item; accent: boolean }[];
  marquee: Box | null;
  guides: Guide[];
  line: { x1: number; y1: number; x2: number; y2: number } | null;
  drawing: Box | null;
  touches: TouchOutline[];
  pins: Pin[];
  pinActive: number | null;
  /** Show the W × H pill under the union. */
  sizeLabel: boolean;
}

export const emptyOverlay = (): OverlayModel => ({ selection: [], union: null, handles: false, hover: null, highlightLabels: [], marquee: null, guides: [], line: null, drawing: null, touches: [], pins: [], pinActive: null, sizeLabel: false });

const HANDLE = 8;
export const HANDLE_SIZE = HANDLE;

function pill(ctx: CanvasRenderingContext2D, text: string, x: number, y: number, bg: string, fg: string, anchor: "center" | "left" = "center") {
  ctx.font = `500 10.5px system-ui, -apple-system, "Helvetica Neue", sans-serif`;
  const tw = ctx.measureText(text).width;
  const w = tw + 10;
  const h = 16;
  const px = anchor === "center" ? x - w / 2 : x;
  ctx.fillStyle = bg;
  ctx.beginPath();
  ctx.roundRect(px, y - h / 2, w, h, 5);
  ctx.fill();
  ctx.fillStyle = fg;
  ctx.textBaseline = "middle";
  ctx.textAlign = "left";
  ctx.fillText(text, px + 5, y + 0.5);
}

export function drawOverlay(ctx: CanvasRenderingContext2D, m: OverlayModel, cam: Camera, size: SceneSize, colors: Colors = themeColors()) {
  const { w, h, dpr } = size;
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.clearRect(0, 0, w, h);
  const z = cam.zoom;
  const sx = (px: number) => (px - cam.x) * z;
  const sy = (py: number) => (py - cam.y) * z;
  const sbox = (b: Box) => ({ x: sx(b.x), y: sy(b.y), w: b.w * z, h: b.h * z });
  ctx.lineJoin = "miter";

  // Artboard names, again in the accent where selected or hovered (over a patch of the canvas colour).
  for (const l of m.highlightLabels) {
    const r = labelRect(l.it, cam, ctx);
    if (!r) continue;
    ctx.fillStyle = colors.canvas;
    ctx.fillRect(r.x - 2, r.y, r.w + 4, r.h);
    ctx.font = UI_FONT;
    ctx.textBaseline = "middle";
    ctx.textAlign = "left";
    ctx.fillStyle = colors.accent;
    ctx.fillText(r.text, r.x, r.y + r.h / 2);
  }

  if (m.hover) {
    const b = sbox(m.hover);
    ctx.strokeStyle = colors.accent;
    ctx.globalAlpha = 0.7;
    ctx.lineWidth = 1;
    ctx.strokeRect(b.x + 0.5, b.y + 0.5, b.w, b.h);
    ctx.globalAlpha = 1;
  }

  // Agent outlines.
  for (const t of m.touches) {
    const col = colors.presence[t.tint % 3];
    ctx.globalAlpha = t.alpha;
    let top: { x: number; y: number } | null = null;
    for (const b of t.boxes) {
      const s = sbox(b);
      ctx.fillStyle = col;
      ctx.globalAlpha = t.alpha * 0.08;
      ctx.fillRect(s.x, s.y, s.w, s.h);
      ctx.globalAlpha = t.alpha;
      ctx.strokeStyle = col;
      ctx.lineWidth = 1.5;
      ctx.strokeRect(s.x + 0.75, s.y + 0.75, Math.max(0, s.w - 1.5), Math.max(0, s.h - 1.5));
      if (!top || s.y < top.y || (s.y === top.y && s.x < top.x)) top = { x: s.x, y: s.y };
    }
    if (top) pill(ctx, t.label, Math.max(2, top.x), Math.max(10, top.y - 11), col, "#FFFFFF", "left");
    ctx.globalAlpha = 1;
  }

  // Selection.
  if (m.selection.length) {
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    for (const b of m.selection) {
      const s = sbox(b);
      ctx.globalAlpha = m.selection.length > 1 ? 0.55 : 1;
      ctx.strokeRect(Math.round(s.x) + 0.5, Math.round(s.y) + 0.5, Math.round(s.w), Math.round(s.h));
    }
    ctx.globalAlpha = 1;
  }
  if (m.union) {
    const u = sbox(m.union);
    if (m.selection.length > 1) {
      ctx.strokeStyle = colors.accent;
      ctx.lineWidth = 1;
      ctx.strokeRect(Math.round(u.x) + 0.5, Math.round(u.y) + 0.5, Math.round(u.w), Math.round(u.h));
    }
    if (m.handles) {
      const pts: [number, number][] = [
        [u.x, u.y], [u.x + u.w / 2, u.y], [u.x + u.w, u.y], [u.x + u.w, u.y + u.h / 2],
        [u.x + u.w, u.y + u.h], [u.x + u.w / 2, u.y + u.h], [u.x, u.y + u.h], [u.x, u.y + u.h / 2],
      ];
      ctx.lineWidth = 1;
      for (let i = 0; i < pts.length; i++) {
        const [hx, hy] = pts[i];
        // Side handles of a small box would sit on its corners: skip them.
        if (i % 2 === 1 && (i === 1 || i === 5 ? u.w : u.h) < HANDLE * 4) continue;
        ctx.fillStyle = colors.handle;
        ctx.strokeStyle = colors.accent;
        ctx.beginPath();
        ctx.roundRect(Math.round(hx - HANDLE / 2) + 0.5, Math.round(hy - HANDLE / 2) + 0.5, HANDLE, HANDLE, 2);
        ctx.fill();
        ctx.stroke();
      }
    }
    if (m.sizeLabel) pill(ctx, `${fmt(m.union.w)} × ${fmt(m.union.h)}`, u.x + u.w / 2, u.y + u.h + 16, colors.pill, colors.pillText);
  }

  // Guides.
  if (m.guides.length) {
    ctx.strokeStyle = colors.guide;
    ctx.fillStyle = colors.guide;
    ctx.lineWidth = 1;
    for (const g of m.guides) {
      ctx.beginPath();
      if (g.kind === "line") {
        if (g.axis === "x") {
          const x = Math.round(sx(g.at)) + 0.5;
          ctx.moveTo(x, sy(g.from));
          ctx.lineTo(x, sy(g.to));
        } else {
          const y = Math.round(sy(g.at)) + 0.5;
          ctx.moveTo(sx(g.from), y);
          ctx.lineTo(sx(g.to), y);
        }
        ctx.stroke();
      } else if (g.axis === "x") {
        const y = Math.round(sy(g.at)) + 0.5;
        const a = sx(g.a);
        const b = sx(g.b);
        ctx.moveTo(a, y);
        ctx.lineTo(b, y);
        ctx.moveTo(a + 0.5, y - 4);
        ctx.lineTo(a + 0.5, y + 4);
        ctx.moveTo(b + 0.5, y - 4);
        ctx.lineTo(b + 0.5, y + 4);
        ctx.stroke();
        if (b - a > 14) pill(ctx, fmt(g.value), (a + b) / 2, y - 12, colors.guide, "#FFFFFF");
      } else {
        const x = Math.round(sx(g.at)) + 0.5;
        const a = sy(g.a);
        const b = sy(g.b);
        ctx.moveTo(x, a);
        ctx.lineTo(x, b);
        ctx.moveTo(x - 4, a + 0.5);
        ctx.lineTo(x + 4, a + 0.5);
        ctx.moveTo(x - 4, b + 0.5);
        ctx.lineTo(x + 4, b + 0.5);
        ctx.stroke();
        if (b - a > 14) pill(ctx, fmt(g.value), x + 18, (a + b) / 2, colors.guide, "#FFFFFF");
      }
    }
  }

  if (m.line) {
    ctx.strokeStyle = colors.accent;
    ctx.fillStyle = colors.accent;
    ctx.lineWidth = 2;
    ctx.lineCap = "round";
    ctx.beginPath();
    ctx.moveTo(sx(m.line.x1), sy(m.line.y1));
    ctx.lineTo(sx(m.line.x2), sy(m.line.y2));
    ctx.stroke();
    for (const [px, py] of [[m.line.x1, m.line.y1], [m.line.x2, m.line.y2]]) {
      ctx.beginPath();
      ctx.arc(sx(px), sy(py), 3, 0, Math.PI * 2);
      ctx.fill();
    }
  }

  if (m.drawing) {
    const b = sbox(m.drawing);
    ctx.strokeStyle = colors.accent;
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.06;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = 1;
    ctx.lineWidth = 1;
    ctx.strokeRect(Math.round(b.x) + 0.5, Math.round(b.y) + 0.5, Math.round(b.w), Math.round(b.h));
    pill(ctx, `${fmt(m.drawing.w)} × ${fmt(m.drawing.h)}`, b.x + b.w / 2, b.y + b.h + 16, colors.pill, colors.pillText);
  }

  if (m.marquee) {
    const b = sbox(m.marquee);
    ctx.fillStyle = colors.accent;
    ctx.globalAlpha = 0.08;
    ctx.fillRect(b.x, b.y, b.w, b.h);
    ctx.globalAlpha = 1;
    ctx.strokeStyle = colors.accent;
    ctx.lineWidth = 1;
    ctx.strokeRect(Math.round(b.x) + 0.5, Math.round(b.y) + 0.5, Math.round(b.w), Math.round(b.h));
  }

  // Pins.
  for (const p of m.pins) {
    const px = sx(p.x);
    const py = sy(p.y);
    if (px < -20 || py < -20 || px > w + 20 || py > h + 20) continue;
    const active = p.n === m.pinActive;
    const r = active ? 11 : 10;
    ctx.fillStyle = colors.accent;
    ctx.strokeStyle = "#FFFFFF";
    ctx.lineWidth = 2;
    ctx.beginPath();
    ctx.arc(px, py, r, 0, Math.PI * 2);
    ctx.fill();
    ctx.stroke();
    ctx.fillStyle = "#FFFFFF";
    ctx.font = `600 11px system-ui, -apple-system, sans-serif`;
    ctx.textAlign = "center";
    ctx.textBaseline = "middle";
    ctx.fillText(String(p.n), px, py + 0.5);
    ctx.textAlign = "left";
  }
}

const fmt = (n: number) => String(Math.round(n * 10) / 10);

// ---------- PNG for exports and design_render ----------

/** A node's subtree as a PNG (base64, no `data:` prefix) at its own origin; the longest side stays within `max` px. */
export async function renderNodePng(doc: Doc, id: string, scale: number, max: number, getAsset: (src: string) => Promise<Img | null>): Promise<string> {
  const n = doc.nodes[id];
  if (!n) throw new Error(`There is no layer [${id}] in this design.`);
  if (!(n.w > 0) || !(n.h > 0)) throw new Error(`[${id}] has no size to draw (${n.w} × ${n.h}).`);
  const s = Math.max(0.01, Math.min(scale > 0 ? scale : 1, max / Math.max(n.w, n.h)));
  const cw = Math.max(1, Math.ceil(n.w * s));
  const ch = Math.max(1, Math.ceil(n.h * s));
  const root: DNode = { ...n, parent: "__render", x: 0, y: 0 };
  const sub: Doc = { ...doc, pages: [{ id: "__render", name: "", children: [id] }], nodes: { ...doc.nodes, [id]: root } };
  const items = drawList(sub, "__render");
  const images = new Map<string, Img | null>();
  await Promise.all(
    items.filter((i) => i.n.type === "image" && i.n.src).map(async (i) => void images.set(i.n.src!, await getAsset(i.n.src!))),
  );
  const canvas = document.createElement("canvas");
  canvas.width = cw;
  canvas.height = ch;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("This computer's canvas isn't available, so the design can't be drawn.");
  drawScene(ctx, sub, items, { x: 0, y: 0, zoom: s }, { w: cw / s, h: ch / s, dpr: s }, (src) => images.get(src), { chrome: false, background: null });
  // The scene counts frames for the panel's perf; renders aren't pans.
  if (window.__designPerf) window.__designPerf.frames--;
  const url = canvas.toDataURL("image/png");
  return url.slice(url.indexOf(",") + 1);
}

/** Whether a node draws something with its own box (used by the outline pass). */
export const drawsBox = (n: DNode) => n.type !== "group" || !!n.children?.length;
void clips;
void isFramelike;
