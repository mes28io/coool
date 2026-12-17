// The scene: the page's nodes painted in order on a canvas (APP_SPEC "Rendering and quality"). Paints, strokes,
// effects, blends, text, vectors and booleans live in their own modules; this one walks the draw list, clips by
// frames, isolates what needs a layer (blur, blend), and makes the PNGs of exports and `design_render`.

import { acquire, close, deviceRect, open, release } from "./layers.ts";
import type { Env, Img, SceneColors } from "./layers.ts";
import { boundsOf, backdropBlur, dropShadow, innerShadow, sigmaOf, spreadPath, visibleEffects } from "./fx.ts";
import { blendOp, drawPicture, imageRect, styleOf, visiblePaints } from "./paint.ts";
import type { PaintEnv, Rect } from "./paint.ts";
import { boolShape, releaseShape } from "./bool.ts";
import { plainShape } from "./shapes.ts";
import type { Shape } from "./shapes.ts";
import { strokeShape } from "./strokes.ts";
import { layoutOf, paintText } from "./textDraw.ts";
import { drawList, fontOf, isContainer } from "./doc.ts";
import type { Item } from "./doc.ts";
import type { Box } from "./geometry.ts";
import { visibleRect } from "./panelRules.ts";
import type { Camera } from "./panelRules.ts";
import type { DNode, Doc, Effect } from "./types.ts";

export type { Env, Img, SceneColors } from "./layers.ts";
export { boundsOf } from "./fx.ts";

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
  /** Draw the artboard shadow of top-level frames (the canvas; not exports). */
  chrome?: boolean;
  /** Canvas background; null leaves it transparent (exports). */
  background?: string | null;
  preview?: Preview | null;
  /** A text being edited in place: not drawn (the editor draws it). */
  skip?: string | null;
  /** More nodes not to draw (tiles leave out what a drag is moving). */
  exclude?: Set<string> | null;
  /** Draw only these (the live part of a drag, over tiles). */
  only?: Set<string> | null;
  /** Keep what is on the canvas: no clearing, no background. */
  keep?: boolean;
  /** Count this draw in `window.__designPerf` (default yes). */
  perf?: boolean;
}

declare global {
  interface Window {
    __designPerf?: { frames: number; lastMs: number; maxMs: number };
    /** Set to false to draw the scene directly instead of through cached tiles. */
    __designTiles?: boolean;
  }
}

/** Notes one frame of `ms` for the self-test's numbers. */
export function recordPerf(ms: number) {
  const perf = (window.__designPerf ??= { frames: 0, lastMs: 0, maxMs: 0 });
  perf.frames++;
  perf.lastMs = ms;
  perf.maxMs = Math.max(perf.maxMs, ms);
}

/** Where an item is drawn now: its box with a drag's preview applied. */
function placed(it: Item, pv: Preview | null): { x: number; y: number; w: number; h: number; dx: number; dy: number } {
  const o = pv?.override?.get(it.id);
  if (o) return { x: o.x, y: o.y, w: o.w, h: o.h, dx: 0, dy: 0 };
  const m = pv?.moved.has(it.id);
  return { x: it.x + (m ? pv!.dx : 0), y: it.y + (m ? pv!.dy : 0), w: it.w, h: it.h, dx: m ? pv!.dx : 0, dy: m ? pv!.dy : 0 };
}

/** Opacity of a node times its ancestors' (stopping below `root`, whose own opacity a layer applies). */
function effectiveOpacity(doc: Doc, id: string, root: string | null): number {
  let o = 1;
  let at: string | undefined = id;
  for (let i = 0; i < 64 && at && at !== root; i++) {
    const p: DNode | undefined = doc.nodes[at];
    if (!p) break;
    if (p.opacity !== undefined) o *= p.opacity;
    at = p.parent;
  }
  return o;
}

const sameClip = (a: Item["clip"], b: Item["clip"]) => a === b || (!!a && !!b && a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h);
const isTop = (it: Item) => it.depth === 0 && (it.n.type === "frame" || it.n.type === "component");
const hits = (a: Rect, b: Rect) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

/** Whether the page has a background blur (it needs the pixels behind: tiles can't give them at their edges). */
export function hasBackdrop(doc: Doc, items: Item[]): boolean {
  for (const it of items) if (!it.hidden && (it.n.effects || it.n.effectStyle) && visibleEffects(doc, it.n).some((e) => e.type === "background-blur")) return true;
  return false;
}

/** The artboards whose names are drawn over the scene (top-level frames in view). */
export function labelItems(items: Item[], view: Rect, exclude?: Set<string> | null): Item[] {
  const out: Item[] = [];
  for (const it of items) if (isTop(it) && !it.hidden && !exclude?.has(it.id) && it.x < view.x + view.w && it.x + it.w > view.x - 400 && it.y - 60 < view.y + view.h && it.y + it.h > view.y) out.push(it);
  return out;
}

interface RangeOpts {
  pv: Preview | null;
  exclude: Set<string> | null;
  only: Set<string> | null;
  chrome: boolean;
  view: Rect;
  /** The node whose subtree is on its own layer (its blur and blend are the layer's). */
  iso: string | null;
}

/** Paints the scene into `ctx`. Returns nothing; labels are drawn by the caller (render.ts). */
export function drawSceneBody(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: SceneColors): void {
  const t0 = performance.now();
  const { w, h, dpr } = size;
  const z = cam.zoom;
  const k = z * dpr;
  const bg = opts.background === undefined ? colors.canvas : opts.background;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.globalAlpha = 1;
  ctx.globalCompositeOperation = "source-over";
  if (!opts.keep) {
    ctx.clearRect(0, 0, w * dpr, h * dpr);
    if (bg) {
      ctx.fillStyle = bg;
      ctx.fillRect(0, 0, w * dpr, h * dpr);
    }
  }
  // The camera first, then save: each clip change restores to this state (camera kept, no clip).
  ctx.setTransform(k, 0, 0, k, -cam.x * k, -cam.y * k);
  const env: Env = { doc, ctx, k, z, cx: cam.x * k, cy: cam.y * k, dw: Math.ceil(w * dpr), dh: Math.ceil(h * dpr), assets, colors, id: "" };
  const skip = opts.skip ? new Set([opts.skip, ...(opts.exclude ?? [])]) : (opts.exclude ?? null);
  drawRange(env, items, 0, items.length, { pv: opts.preview ?? null, exclude: skip, only: opts.only ?? null, chrome: opts.chrome ?? true, view: visibleRect(cam, size), iso: null });
  ctx.globalAlpha = 1;
  if (opts.perf !== false) recordPerf(performance.now() - t0);
}

function drawRange(env: Env, items: Item[], i0: number, i1: number, o: RangeOpts) {
  const ctx = env.ctx;
  const doc = env.doc;
  ctx.save();
  let curClip: Item["clip"] = null;
  let hideDepth = -1;
  for (let i = i0; i < i1; i++) {
    const it = items[i];
    // A boolean's operands only show through the boolean.
    if (hideDepth >= 0) {
      if (it.depth > hideDepth) continue;
      hideDepth = -1;
    }
    const n = it.n;
    if (n.type === "boolean") hideDepth = it.depth;
    if (it.hidden || n.type === "slice") continue;
    if (o.exclude?.has(it.id)) continue;
    if (o.only && !o.only.has(it.id)) {
      // Containers of live nodes aren't live themselves, but their layers may hold some: nothing to do.
      continue;
    }
    const p = placed(it, o.pv);
    const fx = visibleEffects(doc, n);
    const box = { x: p.x, y: p.y, w: p.w, h: p.h };
    const b = boundsOf(doc, n, p.x, p.y, p.w, p.h);
    const m = o.chrome && it.depth === 0 ? 24 : 0;
    if (!hits({ x: b.x - m, y: b.y - m, w: b.w + 2 * m, h: b.h + 2 * m }, o.view)) continue;
    if (it.clip) {
      const c = it.clip;
      if (!hits({ x: c.x + p.dx, y: c.y + p.dy, w: c.w, h: c.h }, o.view)) continue;
    }
    // A node being dragged is drawn unclipped (it may leave its frame).
    const want = p.dx || p.dy ? null : it.clip;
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
    const alpha = effectiveOpacity(doc, it.id, o.iso);
    // A container with a blur or a blend mode paints its whole subtree on a layer first.
    const blur = fx.find((e) => e.type === "layer-blur");
    const op = blendOp(n.blend);
    if (o.iso !== it.id && isContainer(n) && n.type !== "boolean" && (blur || op !== "source-over")) {
      let end = i + 1;
      while (end < i1 && items[end].depth > it.depth) end++;
      const rect = unionBounds(doc, items, i, end, o.pv, boundsOf(doc, n, p.x, p.y, p.w, p.h));
      const sigma = sigmaOf(blur?.blur) * env.k;
      const d = deviceRect(env, rect, Math.ceil(sigma * 3));
      if (d) {
        const lo = open(env, d);
        drawRange(lo.env, items, i, end, { ...o, iso: it.id });
        close(env, lo, effectiveOpacity(doc, it.id, null), op, sigma);
        i = end - 1;
        // Layers leave the clip state alone, but the loop's own clip stays valid.
        continue;
      }
    }
    env.id = it.id;
    drawNode(env, it, box, alpha, fx, o);
    ctx.globalAlpha = 1;
  }
  ctx.restore();
}

function unionBounds(doc: Doc, items: Item[], from: number, to: number, pv: Preview | null, start: Rect): Rect {
  let x0 = start.x;
  let y0 = start.y;
  let x1 = start.x + start.w;
  let y1 = start.y + start.h;
  for (let i = from + 1; i < to; i++) {
    const it = items[i];
    if (it.hidden) continue;
    const p = placed(it, pv);
    const b = boundsOf(doc, it.n, p.x, p.y, p.w, p.h);
    x0 = Math.min(x0, b.x);
    y0 = Math.min(y0, b.y);
    x1 = Math.max(x1, b.x + b.w);
    y1 = Math.max(y1, b.y + b.h);
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

/** The artboard's soft shadow on the canvas (not part of the document). */
function artboardShadow(env: Env, n: DNode, fx: Effect[]): Effect | null {
  if (fx.some((e) => e.type === "drop-shadow")) return null;
  const bottom = visiblePaints(n.fills)[0];
  const solid = bottom && bottom.type === "solid" && (bottom.opacity ?? 1) >= 1 && bottom.color && bottom.color.length <= 7 && !bottom.color.startsWith("$") ? bottom : null;
  return solid ? { type: "drop-shadow", x: 0, y: 3, blur: 14, color: env.colors.dark ? "#0000008C" : "#00000029" } : null;
}

/** One node: its own layer when it blends or blurs (or is a boolean), else straight onto the canvas. */
function drawNode(env: Env, it: Item, box: Rect, alpha: number, fx: Effect[], o: RangeOpts) {
  const n = it.n;
  if (n.type === "group") return;
  if (n.type !== "line" && (box.w <= 0 || box.h <= 0) && n.type !== "text") return;
  const shadows = fx.filter((e) => e.type === "drop-shadow");
  if (o.chrome && isTop(it)) {
    const a = artboardShadow(env, n, fx);
    if (a) shadows.push(a);
  }
  const own = o.iso === it.id;
  const blur = own ? undefined : fx.find((e) => e.type === "layer-blur");
  const op = own || isContainer(n) ? "source-over" : blendOp(n.blend);
  const sigma = sigmaOf(blur?.blur) * env.k;
  const layered = n.type === "boolean" || sigma > 0.05 || op !== "source-over";
  if (layered) {
    const b = boundsOf(env.doc, n, box.x, box.y, box.w, box.h);
    const d = deviceRect(env, b, Math.ceil(sigma * 3));
    if (d) {
      const lo = open(env, d);
      lo.env.id = env.id;
      body(lo.env, it, box, 1, fx, shadows);
      close(env, lo, alpha, op, sigma);
      return;
    }
    if (n.type === "boolean") return;
  }
  body(env, it, box, alpha, fx, shadows);
}

function body(env: Env, it: Item, box: Rect, alpha: number, fx: Effect[], shadows: Effect[]) {
  const n = it.n;
  const c = env.ctx;
  const pe: PaintEnv = { doc: env.doc, id: it.id, assets: env.assets };
  if (n.type === "text") {
    if (fontOf(env.doc, n).size * env.z < 1.5) return;
    for (const e of shadows) dropShadow(env, e, alpha, box.x + box.w, (t) => paintText(t, pe, n, box.x, box.y, box, alpha, true));
    paintText(c, pe, n, box.x, box.y, box, alpha);
    return;
  }
  const sh: Shape | null = n.type === "boolean" ? boolShape(env, it.id, n, box.x, box.y, box.w, box.h) : plainShape(n, box.x, box.y, box.w, box.h);
  if (!sh) return;
  const fills = n.type === "line" ? [] : visiblePaints(n.fills);
  const strokes = (n.strokes ?? []).filter((s) => s.visible !== false && s.width > 0);
  const paints = fills.length > 0 || n.type === "image";

  const backdrop = fx.find((e) => e.type === "background-blur");
  if (backdrop) backdropBlur(env, backdrop, alpha, sh, box);
  if (paints || strokes.length) {
    for (const e of shadows) {
      dropShadow(env, e, alpha, box.x + box.w + Math.max(0, e.spread ?? 0), (t, shift) => {
        if (sh.mask) {
          t.setTransform(1, 0, 0, 1, -shift, 0);
          t.drawImage(sh.mask.canvas, 0, 0, sh.mask.w, sh.mask.h, 0, 0, sh.mask.w, sh.mask.h);
        } else if (paints) {
          t.fill(spreadPath(n, sh, box, e.spread ?? 0), sh.rule);
          if ((e.spread ?? 0) > 0 && !sh.mask && !sh.open && (n.type === "vector")) {
            t.lineWidth = (e.spread ?? 0) * 2;
            t.lineJoin = "round";
            t.stroke(sh.path);
          }
        } else {
          t.lineWidth = Math.max(...strokes.map((s) => s.width));
          t.lineCap = n.type === "line" ? "round" : "butt";
          t.stroke(sh.path);
        }
      });
    }
  }
  for (const p of fills) fillShape(env, pe, sh, p, box, alpha);
  if (n.type === "image") imageNode(env, n, sh, box, alpha);
  for (const e of fx) if (e.type === "inner-shadow" && (paints || strokes.length)) innerShadow(env, e, alpha, n, sh, box);
  for (const s of strokes) strokeShape(env, pe, n, sh, s, box, alpha);
  releaseShape(sh);
}

/** One fill paint over the shape (through the raster for booleans). */
function fillShape(env: Env, pe: PaintEnv, sh: Shape, p: ReturnType<typeof visiblePaints>[number], box: Rect, alpha: number) {
  const c = env.ctx;
  const a = alpha * (p.opacity ?? 1);
  const op = blendOp(p.blend);
  const paintInto = (t: CanvasRenderingContext2D, clip: boolean) => {
    if (p.type === "image" && p.fit !== "tile") {
      if (clip) {
        t.save();
        t.clip(sh.path, sh.rule);
      }
      if (!drawPicture(t, pe, p, box)) {
        t.fillStyle = env.colors.placeholder;
        t.fillRect(box.x, box.y, box.w, box.h);
      }
      if (clip) t.restore();
      return;
    }
    const s = styleOf(c, pe, p, box);
    t.fillStyle = s ?? (p.type === "image" ? env.colors.placeholder : "transparent");
    if (clip) t.fill(sh.path, sh.rule);
    else t.fillRect(env.cx / env.k, env.cy / env.k, env.dw / env.k, env.dh / env.k);
  };
  if (!sh.mask) {
    c.globalAlpha = a;
    c.globalCompositeOperation = op;
    paintInto(c, true);
    c.globalAlpha = 1;
    c.globalCompositeOperation = "source-over";
    return;
  }
  const t = acquire(env.dw, env.dh);
  t.ctx.setTransform(env.k, 0, 0, env.k, -env.cx, -env.cy);
  paintInto(t.ctx, false);
  t.ctx.setTransform(1, 0, 0, 1, 0, 0);
  t.ctx.globalCompositeOperation = "destination-in";
  t.ctx.drawImage(sh.mask.canvas, 0, 0, sh.mask.w, sh.mask.h, 0, 0, sh.mask.w, sh.mask.h);
  c.save();
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = a;
  c.globalCompositeOperation = op;
  c.drawImage(t.canvas, 0, 0, t.w, t.h, 0, 0, t.w, t.h);
  c.restore();
  release(t);
}

/** An image node's picture (or a neutral placeholder while it loads) inside its shape. */
function imageNode(env: Env, n: DNode, sh: Shape, box: Rect, alpha: number) {
  const c = env.ctx;
  const img = n.src ? env.assets(n.src) : null;
  c.save();
  c.globalAlpha = alpha;
  c.clip(sh.path, sh.rule);
  if (!img) {
    c.fillStyle = env.colors.placeholder;
    c.fillRect(box.x, box.y, box.w, box.h);
    c.strokeStyle = env.colors.placeholderLine;
    c.lineWidth = 1 / env.z;
    c.beginPath();
    c.moveTo(box.x, box.y);
    c.lineTo(box.x + box.w, box.y + box.h);
    c.moveTo(box.x + box.w, box.y);
    c.lineTo(box.x, box.y + box.h);
    c.stroke();
  } else {
    const fit = n.fit ?? "cover";
    const r = imageRect(fit === "cover" ? "fill" : fit === "contain" ? "fit" : "stretch", box, img.naturalWidth || 1, img.naturalHeight || 1);
    c.imageSmoothingQuality = "high";
    c.drawImage(img, r.sx, r.sy, r.sw, r.sh, r.dx, r.dy, r.dw, r.dh);
  }
  c.restore();
}

// ---------- PNG for exports and design_render ----------

/** The look exports and renders have, whatever the app's theme. */
export const EXPORT_COLORS: SceneColors = { dark: false, canvas: "#FFFFFF", placeholder: "#DADADD", placeholderLine: "#C8C8CC" };

/** A node's subtree as a PNG (base64, no `data:` prefix) at its own origin; the longest side stays within `max` px. */
export async function renderNodePng(doc: Doc, id: string, scale: number, max: number, getAsset: (src: string) => Promise<Img | null>): Promise<string> {
  const n = doc.nodes[id];
  if (!n) throw new Error(`There is no layer [${id}] in this design.`);
  if (!(n.w > 0) || !(n.h > 0)) throw new Error(`[${id}] has no size to draw (${n.w} × ${n.h}).`);
  const s = Math.max(0.01, Math.min(scale > 0 ? scale : 1, max / Math.max(n.w, n.h)));
  // Room for what spills past the box (shadows, outside strokes, blur): the picture is the node's bounds.
  const root: DNode = { ...n, parent: "__render", x: 0, y: 0 };
  const sub: Doc = { ...doc, pages: [{ id: "__render", name: "", children: [id] }], nodes: { ...doc.nodes, [id]: root } };
  const items = drawList(sub, "__render");
  const cw = Math.max(1, Math.ceil(n.w * s));
  const ch = Math.max(1, Math.ceil(n.h * s));
  const images = new Map<string, Img | null>();
  const srcs = new Set<string>();
  for (const i of items) {
    if (i.n.type === "image" && i.n.src) srcs.add(i.n.src);
    for (const f of [...(i.n.fills ?? []), ...(i.n.strokes ?? [])]) if (typeof f !== "string" && f.type === "image" && f.src) srcs.add(f.src);
  }
  await Promise.all([...srcs].map(async (src) => void images.set(src, await getAsset(src))));
  const canvas = document.createElement("canvas");
  canvas.width = cw;
  canvas.height = ch;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("This computer's canvas isn't available, so the design can't be drawn.");
  // Zoom 1 with the device ratio as the scale: one design unit is `s` pixels.
  drawSceneBody(ctx, sub, items, { x: 0, y: 0, zoom: 1 }, { w: cw / s, h: ch / s, dpr: s }, (src) => images.get(src), { chrome: false, background: null, perf: false }, EXPORT_COLORS);
  const url = canvas.toDataURL("image/png");
  return url.slice(url.indexOf(",") + 1);
}

/** Text boxes the layout made (re-exported for the panel's measuring). */
export { layoutOf };
