// Effects on the canvas: how far a node's look reaches (bounds), drop and inner shadows, background blur.
// Shadows come from the shape's silhouette once, under all of its fills: the silhouette is drawn far off the
// canvas and only its shadow, offset back, lands in view (so the shape itself never shows through).

import { effectsOf } from "./doc.ts";
import { acquire, blurDraw, deviceRect, release } from "./layers.ts";
import type { Env } from "./layers.ts";
import { cssAt } from "./paint.ts";
import type { Rect } from "./paint.ts";
import { grownPath, growsExactly } from "./shapes.ts";
import type { Shape } from "./shapes.ts";
import type { DNode, Doc, Effect } from "./types.ts";

type Ctx = CanvasRenderingContext2D;

/** The node's visible effects, bottom first. */
export const visibleEffects = (doc: Doc, n: DNode): Effect[] => (n.effects?.length || n.effectStyle ? effectsOf(doc, n).filter((e) => e.visible !== false) : []);

/** Blur radius → gaussian sigma (Figma and CSS: sigma is half the radius). */
export const sigmaOf = (blur: number | undefined) => Math.max(0, blur ?? 0) / 2;

/** How far a node's look reaches past its box: shadows, blur, strokes outside the shape. */
export function reachOf(n: DNode, fx: Effect[]): number {
  let r = 0;
  for (const e of fx) {
    if (e.type === "drop-shadow") r = Math.max(r, (e.blur ?? 0) + Math.max(0, e.spread ?? 0) + Math.max(Math.abs(e.x ?? 0), Math.abs(e.y ?? 0)));
    else if (e.type === "layer-blur") r = Math.max(r, (e.blur ?? 0) * 1.5);
  }
  for (const s of n.strokes ?? []) {
    if (s.visible === false) continue;
    const a = s.align ?? "inside";
    r = Math.max(r, n.type === "line" || n.type === "vector" ? s.width : a === "outside" ? s.width : a === "center" ? s.width / 2 : 0);
  }
  return r;
}

/** The box a node can paint in (its box plus its reach), in page coordinates. */
export function boundsOf(doc: Doc, n: DNode, x: number, y: number, w: number, h: number): Rect {
  const r = n.effects || n.effectStyle || n.strokes ? reachOf(n, visibleEffects(doc, n)) + 1 : 1;
  return { x: x - r, y: y - r, w: w + 2 * r, h: h + 2 * r };
}

/** Throws the silhouette off the canvas to the left; `draw` paints it (black) with the shadow set up. */
export function dropShadow(env: Env, e: Effect, alpha: number, right: number, draw: (c: Ctx, shift: number) => void) {
  const col = cssAt(env.doc, env.id, e.color ?? "#00000033");
  if (!col) return;
  const blur = Math.max(0, e.blur ?? 0) * env.k;
  const shift = Math.ceil(right * env.k - env.cx + blur * 2 + 64);
  const c = env.ctx;
  c.save();
  c.globalAlpha = alpha;
  c.shadowColor = col;
  c.shadowBlur = blur;
  c.shadowOffsetX = shift + (e.x ?? 0) * env.k;
  c.shadowOffsetY = (e.y ?? 0) * env.k;
  c.fillStyle = "#000";
  c.translate(-shift / env.k, 0);
  draw(c, shift);
  c.restore();
}

/** The shape's outline grown (spread > 0) or shrunk by `spread`, as a path to fill. */
export function spreadPath(n: DNode, sh: Shape, box: Rect, spread: number): Path2D {
  return spread && growsExactly(n) && !sh.mask ? grownPath(n, box.x, box.y, box.w, box.h, spread) : sh.path;
}

/** An inner shadow: the shadow of the area around the shape, kept inside it. */
export function innerShadow(env: Env, e: Effect, alpha: number, n: DNode, sh: Shape, box: Rect) {
  const col = cssAt(env.doc, env.id, e.color ?? "#00000033");
  if (!col) return;
  const k = env.k;
  const blur = Math.max(0, e.blur ?? 0) * k;
  const shift = Math.ceil((box.x + box.w) * k - env.cx + blur * 2 + 64);
  const c = env.ctx;
  const setShadow = (t: Ctx) => {
    t.shadowColor = col;
    t.shadowBlur = blur;
    t.shadowOffsetX = shift + (e.x ?? 0) * k;
    t.shadowOffsetY = (e.y ?? 0) * k;
    t.fillStyle = "#000";
  };
  if (!sh.mask) {
    c.save();
    c.clip(sh.path, sh.rule);
    c.globalAlpha = alpha;
    setShadow(c);
    c.translate(-shift / k, 0);
    const m = (e.blur ?? 0) + Math.abs(e.x ?? 0) + Math.abs(e.y ?? 0) + Math.abs(e.spread ?? 0) + 8;
    const ring = new Path2D();
    ring.rect(box.x - m, box.y - m, box.w + 2 * m, box.h + 2 * m);
    ring.addPath(spreadPath(n, sh, box, -(e.spread ?? 0)));
    c.fill(ring, "evenodd");
    c.restore();
    return;
  }
  // A boolean: the inverse of its raster casts the shadow, and the result is cut to the raster.
  const inv = acquire(env.dw, env.dh);
  inv.ctx.fillStyle = "#000";
  inv.ctx.fillRect(0, 0, env.dw, env.dh);
  inv.ctx.globalCompositeOperation = "destination-out";
  inv.ctx.drawImage(sh.mask.canvas, 0, 0, sh.mask.w, sh.mask.h, 0, 0, sh.mask.w, sh.mask.h);
  inv.ctx.globalCompositeOperation = "source-over";
  const out = acquire(env.dw, env.dh);
  out.ctx.save();
  setShadow(out.ctx);
  out.ctx.drawImage(inv.canvas, 0, 0, inv.w, inv.h, -shift, 0, inv.w, inv.h);
  out.ctx.restore();
  out.ctx.globalCompositeOperation = "destination-in";
  out.ctx.drawImage(sh.mask.canvas, 0, 0, sh.mask.w, sh.mask.h, 0, 0, sh.mask.w, sh.mask.h);
  c.save();
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = alpha;
  c.drawImage(out.canvas, 0, 0, out.w, out.h, 0, 0, out.w, out.h);
  c.restore();
  release(inv);
  release(out);
}

/** Background blur: the pixels already on the canvas behind the shape, blurred and put back inside it. */
export function backdropBlur(env: Env, e: Effect, alpha: number, sh: Shape, box: Rect) {
  const sigma = sigmaOf(e.blur) * env.k;
  if (sigma < 0.05 || sh.mask) return;
  const d = deviceRect(env, box, Math.ceil(sigma * 3));
  if (!d) return;
  const c = env.ctx;
  const copy = acquire(d.w, d.h);
  copy.ctx.drawImage(c.canvas, d.x, d.y, d.w, d.h, 0, 0, d.w, d.h);
  const blurred = acquire(d.w, d.h);
  blurDraw(blurred.ctx, copy.canvas, 0, 0, d.w, d.h, 0, 0, sigma);
  c.save();
  c.clip(sh.path, sh.rule);
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = alpha;
  c.drawImage(blurred.canvas, 0, 0, d.w, d.h, d.x, d.y, d.w, d.h);
  c.restore();
  release(copy);
  release(blurred);
}
