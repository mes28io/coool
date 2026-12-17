// Strokes: centre, inside (clip to the shape, double width) and outside (double width, the shape cut out by an
// even-odd clip), with dashes, caps and joins. A boolean's strokes follow the outline of its result: each operand's
// outline is kept only where it is also the result's edge, then cut to the raster for inside and outside.

import { blendOp, imageStyle, strokePaint, styleOf } from "./paint.ts";
import type { PaintEnv, Rect, Style } from "./paint.ts";
import { acquire, release } from "./layers.ts";
import type { Env } from "./layers.ts";
import { keepAgainst } from "./bool.ts";
import type { Shape } from "./shapes.ts";
import type { DNode, Stroke } from "./types.ts";

type Ctx = CanvasRenderingContext2D;

function setLine(c: Ctx, n: DNode, s: Stroke, lw: number, style: Style) {
  c.strokeStyle = style;
  c.lineWidth = lw;
  c.lineCap = s.cap ?? (n.type === "line" ? "round" : "butt");
  c.lineJoin = s.join ?? "miter";
  c.miterLimit = 4;
  c.setLineDash(s.dash?.some((v) => v > 0) ? s.dash.map((v) => Math.max(0, v)) : []);
}

/** One stroke of a node. `alpha` is the node's; the stroke's own opacity and blend are applied here. */
export function strokeShape(env: Env, pe: PaintEnv, n: DNode, sh: Shape, s: Stroke, box: Rect, alpha: number) {
  if (!(s.width > 0)) return;
  const c = env.ctx;
  const paint = strokePaint(s);
  const style = paint.type === "image" ? imageStyle(c, pe, paint, box, env.k) : styleOf(c, pe, paint, box);
  if (!style) return;
  const align = sh.open ? "center" : (s.align ?? "inside");
  const lw = align === "center" ? s.width : s.width * 2;
  const a = alpha * (s.opacity ?? 1);
  const op = blendOp(s.blend);
  if (sh.mask) return strokeBoolean(env, n, sh, s, style, align, lw, a, op);
  c.save();
  c.globalAlpha = a;
  c.globalCompositeOperation = op;
  if (align === "inside") c.clip(sh.path, sh.rule);
  else if (align === "outside") {
    const m = s.width * 2 + 4;
    const out = new Path2D();
    out.rect(box.x - m, box.y - m, box.w + 2 * m, box.h + 2 * m);
    out.addPath(sh.path);
    c.clip(out, "evenodd");
  }
  setLine(c, n, s, lw, style);
  c.stroke(sh.path);
  c.restore();
}

function strokeBoolean(env: Env, n: DNode, sh: Shape, s: Stroke, style: Style, align: string, lw: number, alpha: number, op: GlobalCompositeOperation) {
  const k = env.k;
  const world = (t: Ctx) => t.setTransform(k, 0, 0, k, -env.cx, -env.cy);
  const sum = acquire(env.dw, env.dh);
  const ops = sh.ops ?? [];
  ops.forEach((o, i) => {
    if (o.mask) return;
    const t = acquire(env.dw, env.dh);
    world(t.ctx);
    setLine(t.ctx, n, s, lw, style);
    t.ctx.stroke(o.path);
    t.ctx.fillStyle = "#000";
    ops.forEach((other, j) => {
      const keep = j === i ? null : keepAgainst(sh.boolOp ?? "union", i, j);
      if (!keep) return;
      t.ctx.globalCompositeOperation = keep === "in" ? "destination-in" : "destination-out";
      if (other.mask) {
        t.ctx.save();
        t.ctx.setTransform(1, 0, 0, 1, 0, 0);
        t.ctx.drawImage(other.mask.canvas, 0, 0, other.mask.w, other.mask.h, 0, 0, other.mask.w, other.mask.h);
        t.ctx.restore();
      } else t.ctx.fill(other.path, other.rule);
    });
    t.ctx.globalCompositeOperation = "source-over";
    sum.ctx.drawImage(t.canvas, 0, 0, t.w, t.h, 0, 0, t.w, t.h);
    release(t);
  });
  if (align !== "center") {
    sum.ctx.globalCompositeOperation = align === "inside" ? "destination-in" : "destination-out";
    sum.ctx.drawImage(sh.mask!.canvas, 0, 0, sh.mask!.w, sh.mask!.h, 0, 0, sh.mask!.w, sh.mask!.h);
    sum.ctx.globalCompositeOperation = "source-over";
  }
  const c = env.ctx;
  c.save();
  c.setTransform(1, 0, 0, 1, 0, 0);
  c.globalAlpha = alpha;
  c.globalCompositeOperation = op;
  c.drawImage(sum.canvas, 0, 0, sum.w, sum.h, 0, 0, sum.w, sum.h);
  c.restore();
  release(sum);
}
