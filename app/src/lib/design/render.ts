// The Design panel's renderer (APP_SPEC "Design panel", "Rendering"): Canvas 2D. `drawScene` paints the page's nodes
// (only what intersects the viewport, in paint order, clipped by their frames); `drawOverlay` paints the person's
// selection, handles, guides, agent outlines and pins on a second canvas above it, so moving a selection never has to
// repaint the whole scene. The same drawing makes PNG exports and the `design_render` pictures (`renderNodePng`), so
// what the agent sees is what the person sees. `measureTexts` measures auto-sized texts with the same font code.

import { api } from "../backend";
import type { Item } from "./doc.ts";
import { boundsOf, drawSceneBody, hasBackdrop, labelItems, recordPerf } from "./scene.ts";
import type { Img, Preview, SceneOptions, SceneSize } from "./scene.ts";
import { SceneTiles } from "./tiles.ts";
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
  const accent = v("--design-select", v("--status-running", "#0a84ff"));
  const key = `${dark}|${accent}|${v("--design-agent-claude", "")}|${v("--design-agent-codex", "")}|${v("--design-agent-opencode", "")}`;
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
    presence: [v("--design-agent-claude", "#F0884F"), v("--design-agent-codex", "#2BB5A0"), v("--design-agent-opencode", "#9B7BF5")],
  };
  cached = { key, colors };
  return colors;
}

// ---------- images ----------

type HImg = HTMLImageElement;

/** A project's pictures, loaded through `designAsset` (a data URL) and kept: `get` answers at once (null while loading). */
export class Assets {
  private m = new Map<string, { img: HImg | null; p: Promise<HImg | null> }>();
  private listeners = new Set<() => void>();
  constructor(readonly cwd: string) {}

  onLoad(f: () => void) {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  }

  get(src: string): HImg | null {
    const e = this.m.get(src) ?? this.start(src);
    return e.img;
  }

  load(src: string): Promise<HImg | null> {
    return (this.m.get(src) ?? this.start(src)).p;
  }

  private start(src: string) {
    const entry: { img: HImg | null; p: Promise<HImg | null> } = { img: null, p: Promise.resolve(null) };
    entry.p = api()
      .designAsset(this.cwd, src)
      .then(
        (url) =>
          new Promise<HImg | null>((res) => {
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

// ---------- measuring ----------

let measureCtx: CanvasRenderingContext2D | null = null;
function mctx(): CanvasRenderingContext2D {
  if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d")!;
  return measureCtx;
}

export { measureTexts } from "./textDraw.ts";

// ---------- the scene ----------

export { renderNodePng, boundsOf, recordPerf, hasBackdrop } from "./scene.ts";
export type { Preview, SceneOptions, SceneSize } from "./scene.ts";

/** Paints the page's nodes on `ctx` directly (no tiles), then the artboard names. */
export function drawScene(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: Colors = themeColors()) {
  drawSceneBody(ctx, doc, items, cam, size, assets, opts, colors);
  if ((opts.chrome ?? true) && !opts.only) drawFrameLabels(ctx, labelItems(items, visibleRect(cam, size)), cam, size.dpr, colors, opts.preview ?? null);
}

/**
 * The canvas's scene painter: tiles while the camera moves (and for the unmoving parts under a drag), direct drawing
 * when `window.__designTiles === false`, when a background blur needs the pixels behind it, or when the view is
 * bigger than the cache.
 */
export class SceneRenderer {
  readonly tiles: SceneTiles;
  private theme = "";
  constructor(again: () => void) {
    this.tiles = new SceneTiles(again);
  }

  dispose() {
    this.tiles.dispose();
  }

  /** The pictures arrived or the theme changed: everything drawn may differ. */
  invalidateAll() {
    this.tiles.invalidateAll();
  }

  draw(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: Colors = themeColors()) {
    const pv = opts.preview ?? null;
    if (window.__designTiles === false || hasBackdrop(doc, items)) return drawScene(ctx, doc, items, cam, size, assets, opts, colors);
    const t0 = performance.now();
    // What a drag moves or resizes (with everything under it) is left out of the tiles and drawn live on top.
    const live = new Set<string>();
    if (pv) {
      for (let i = 0; i < items.length; i++) {
        const it = items[i];
        if (pv.moved.has(it.id)) live.add(it.id);
        else if (pv.override?.has(it.id)) {
          live.add(it.id);
          for (let j = i + 1; j < items.length && items[j].depth > it.depth; j++) live.add(items[j].id);
        }
      }
    }
    const exclude = new Set(live);
    if (opts.skip) exclude.add(opts.skip);
    const theme = `${colors.dark}|${colors.canvas}|${colors.placeholder}`;
    if (theme !== this.theme) {
      this.tiles.invalidateAll();
      this.theme = theme;
    }
    const bounds = (it: Item) => boundsOf(doc, it.n, it.x, it.y, it.w, it.h);
    this.tiles.sync(items, (it) => {
      const b = bounds(it);
      return it.depth === 0 ? { x: b.x - 24, y: b.y - 24, w: b.w + 48, h: b.h + 48 } : b;
    }, [doc.styles, doc.variables], exclude);
    const tileOpts: SceneOptions = { chrome: opts.chrome ?? true, exclude, perf: false };
    const ms = this.tiles.draw(ctx, cam, size, {
      bg: opts.background === undefined ? colors.canvas : (opts.background ?? "#00000000"),
      paintTile: (t, tcam, tsize) => drawSceneBody(t, doc, items, tcam, tsize, assets, tileOpts, colors),
    });
    if (ms === false) return drawScene(ctx, doc, items, cam, size, assets, opts, colors);
    if (live.size) {
      ctx.save();
      drawSceneBody(ctx, doc, items, cam, size, assets, { ...opts, only: live, keep: true, perf: false, skip: null }, colors);
      ctx.restore();
    }
    if (opts.chrome ?? true) drawFrameLabels(ctx, labelItems(items, visibleRect(cam, size), opts.skip ? new Set([opts.skip]) : null), cam, size.dpr, colors, pv);
    recordPerf(performance.now() - t0);
  }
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

/** Whether a node draws something with its own box (used by the outline pass). */
export const drawsBox = (n: DNode) => n.type !== "group" || !!n.children?.length;
