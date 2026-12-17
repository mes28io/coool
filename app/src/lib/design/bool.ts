// Booleans: the operands drawn onto an offscreen layer with composite operations (union: source-over, subtract:
// destination-out, intersect: source-in, exclude: xor); the layer is the shape's mask for its own fills and strokes.

import { acquire, release } from "./layers.ts";
import type { Env } from "./layers.ts";
import { plainShape } from "./shapes.ts";
import type { Operand, Shape } from "./shapes.ts";
import type { DNode } from "./types.ts";

export const BOOL_OPS: Record<string, GlobalCompositeOperation> = {
  union: "source-over",
  subtract: "destination-out",
  intersect: "source-in",
  exclude: "xor",
};

/** The operands of boolean `id` (its visible children that have an area), outlines at (x, y). */
function operandsOf(env: Env, id: string, x: number, y: number): Operand[] {
  const out: Operand[] = [];
  for (const kid of env.doc.nodes[id]?.children ?? []) {
    const k = env.doc.nodes[kid];
    if (!k || k.visible === false || k.type === "text" || k.type === "slice" || k.type === "line") continue;
    const kx = x + k.x;
    const ky = y + k.y;
    const sh = k.type === "boolean" ? boolShape(env, kid, k, kx, ky, k.w, k.h) : plainShape(k.type === "group" ? { ...k, type: "rect" } : k, kx, ky, k.w, k.h);
    if (!sh) continue;
    // A nested boolean keeps only its result; its own operand rasters are done with.
    for (const o of sh.ops ?? []) if (o.mask) release(o.mask);
    out.push({ path: sh.path, rule: sh.rule, mask: sh.mask ?? null });
  }
  return out;
}

/** A boolean's shape: the union outline (for bounds) and the mask raster of the combined result. */
export function boolShape(env: Env, id: string, n: DNode, x: number, y: number, _w: number, _h: number): Shape | null {
  const ops = operandsOf(env, id, x, y);
  if (!ops.length) return null;
  const mask = acquire(env.dw, env.dh);
  const c = mask.ctx;
  c.setTransform(env.k, 0, 0, env.k, -env.cx, -env.cy);
  c.fillStyle = "#000";
  const kind = BOOL_OPS[n.boolOp ?? "union"] ?? "source-over";
  ops.forEach((o, i) => {
    c.globalCompositeOperation = i === 0 ? "source-over" : kind;
    if (o.mask) {
      c.save();
      c.setTransform(1, 0, 0, 1, 0, 0);
      c.drawImage(o.mask.canvas, 0, 0, o.mask.w, o.mask.h, 0, 0, o.mask.w, o.mask.h);
      c.restore();
    } else c.fill(o.path, o.rule);
  });
  c.globalCompositeOperation = "source-over";
  const path = new Path2D();
  for (const o of ops) path.addPath(o.path);
  return { path, rule: "nonzero", open: false, mask, ops, boolOp: n.boolOp ?? "union" };
}

/** Gives the shape's rasters back to the pool. */
export function releaseShape(s: Shape) {
  if (s.mask) release(s.mask);
  for (const o of s.ops ?? []) if (o.mask) release(o.mask);
}

/** Whether an operand's outline piece belongs to the result's outline, against operand `j`: "in" / "out" / null (always). */
export function keepAgainst(kind: string, i: number, j: number): "in" | "out" | null {
  if (kind === "intersect") return "in";
  if (kind === "subtract") return i === 0 ? "out" : j === 0 ? "in" : "out";
  if (kind === "exclude") return null;
  return "out";
}
