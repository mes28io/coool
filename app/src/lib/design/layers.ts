// Offscreen layers for the scene: a small pool of canvases, the drawing environment they share, and blur (the
// canvas's `filter` where the engine has it, a down-and-up scale where it doesn't).

import type { Doc } from "./types.ts";
import type { Rect } from "./paint.ts";

export type Img = CanvasImageSource & { naturalWidth: number; naturalHeight: number };

/** The colours the scene needs from the theme (exports pass fixed ones). */
export interface SceneColors {
  dark: boolean;
  canvas: string;
  placeholder: string;
  placeholderLine: string;
}

/** What drawing a node needs. World (x, y) lands on the canvas's device pixel (x * k - cx, y * k - cy). */
export interface Env {
  doc: Doc;
  ctx: CanvasRenderingContext2D;
  /** Device px per world unit (zoom × dpr), and the zoom alone. */
  k: number;
  z: number;
  cx: number;
  cy: number;
  /** Device size of the canvas drawn on. */
  dw: number;
  dh: number;
  assets: (src: string) => Img | null | undefined;
  colors: SceneColors;
  /** The node being drawn (variables resolve by its modes). */
  id: string;
}

export interface Layer {
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  /** The used size, device px. */
  w: number;
  h: number;
}

const free: HTMLCanvasElement[] = [];
const MAX_PIXELS = 48_000_000;

/** A cleared layer of w × h device px (reused when a spare canvas is big enough). */
export function acquire(w: number, h: number): Layer {
  w = Math.max(1, Math.ceil(w));
  h = Math.max(1, Math.ceil(h));
  let canvas: HTMLCanvasElement | undefined;
  const i = free.findIndex((c) => c.width >= w && c.height >= h && c.width * c.height <= w * h * 4 + 4096);
  if (i >= 0) canvas = free.splice(i, 1)[0];
  if (!canvas) {
    canvas = document.createElement("canvas");
    canvas.width = Math.ceil(w / 64) * 64;
    canvas.height = Math.ceil(h / 64) * 64;
  }
  const ctx = canvas.getContext("2d")!;
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.globalAlpha = 1;
  ctx.globalCompositeOperation = "source-over";
  ctx.shadowColor = "transparent";
  ctx.shadowBlur = 0;
  ctx.shadowOffsetX = 0;
  ctx.shadowOffsetY = 0;
  ctx.setLineDash([]);
  ctx.clearRect(0, 0, canvas.width, canvas.height);
  return { canvas, ctx, w, h };
}

export function release(l: Layer) {
  l.ctx.restore?.();
  if (free.length < 6) free.push(l.canvas);
}

/** The device rectangle of a world rect on `env`'s canvas, grown by `pad` px and kept to what could matter. */
export function deviceRect(env: Env, r: Rect, pad = 0): { x: number; y: number; w: number; h: number } | null {
  const x0 = Math.max(-pad, Math.floor(r.x * env.k - env.cx) - pad);
  const y0 = Math.max(-pad, Math.floor(r.y * env.k - env.cy) - pad);
  const x1 = Math.min(env.dw + pad, Math.ceil((r.x + r.w) * env.k - env.cx) + pad);
  const y1 = Math.min(env.dh + pad, Math.ceil((r.y + r.h) * env.k - env.cy) + pad);
  if (x1 <= x0 || y1 <= y0 || (x1 - x0) * (y1 - y0) > MAX_PIXELS) return null;
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

export interface Open {
  layer: Layer;
  env: Env;
  /** Where the layer's top-left sits on the parent canvas (device px). */
  ox: number;
  oy: number;
}

/** A layer for the device rect `d` with world drawing set up on it (the same transform, shifted). */
export function open(env: Env, d: { x: number; y: number; w: number; h: number }): Open {
  const layer = acquire(d.w, d.h);
  const e: Env = { ...env, ctx: layer.ctx, cx: env.cx + d.x, cy: env.cy + d.y, dw: layer.w, dh: layer.h };
  layer.ctx.save();
  layer.ctx.setTransform(env.k, 0, 0, env.k, -e.cx, -e.cy);
  return { layer, env: e, ox: d.x, oy: d.y };
}

/** Puts a layer on its parent canvas (alpha, blend, blur in device px), then gives it back. */
export function close(env: Env, o: Open, alpha: number, op: GlobalCompositeOperation, blurPx = 0) {
  const c = env.ctx;
  c.save();
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = alpha;
  c.globalCompositeOperation = op;
  if (blurPx > 0.05) blurDraw(c, o.layer.canvas, 0, 0, o.layer.w, o.layer.h, o.ox, o.oy, blurPx);
  else c.drawImage(o.layer.canvas, 0, 0, o.layer.w, o.layer.h, o.ox, o.oy, o.layer.w, o.layer.h);
  c.restore();
  release(o.layer);
}

let hasFilter: boolean | null = null;
function filterWorks(): boolean {
  if (hasFilter === null) {
    const c = document.createElement("canvas").getContext("2d")!;
    c.filter = "blur(2px)";
    hasFilter = c.filter === "blur(2px)";
  }
  return hasFilter;
}

/**
 * Draws a source region blurred (a gaussian of `sigma` device px) at (dx, dy). Engines without canvas `filter`
 * get a repeated halve-and-enlarge, which is close enough to a gaussian for a soft effect.
 */
export function blurDraw(c: CanvasRenderingContext2D, src: CanvasImageSource, sx: number, sy: number, sw: number, sh: number, dx: number, dy: number, sigma: number) {
  if (filterWorks()) {
    c.save();
    c.filter = `blur(${sigma}px)`;
    c.drawImage(src, sx, sy, sw, sh, dx, dy, sw, sh);
    c.restore();
    return;
  }
  // Each halving blurs by about 0.9 px of the reduced image; go down until the remaining sigma is ~1 px.
  let f = Math.max(1, sigma);
  f = Math.min(f, Math.max(1, Math.min(sw, sh) / 2));
  const tw = Math.max(1, Math.round(sw / f));
  const th = Math.max(1, Math.round(sh / f));
  const small = acquire(tw, th);
  small.ctx.imageSmoothingQuality = "high";
  small.ctx.drawImage(src, sx, sy, sw, sh, 0, 0, tw, th);
  const mid = acquire(tw, th);
  // A little spread at the small size: five copies a pixel apart, added up.
  mid.ctx.globalAlpha = 1 / 5;
  mid.ctx.globalCompositeOperation = "lighter";
  for (const [ox, oy] of [[0, 0], [-1, 0], [1, 0], [0, -1], [0, 1]]) mid.ctx.drawImage(small.canvas, 0, 0, tw, th, ox, oy, tw, th);
  c.save();
  c.imageSmoothingEnabled = true;
  c.imageSmoothingQuality = "high";
  c.drawImage(mid.canvas, 0, 0, tw, th, dx, dy, sw, sh);
  c.restore();
  release(small);
  release(mid);
}
