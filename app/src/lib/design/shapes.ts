// Shape geometry for the canvas: rounded rectangles with corner smoothing (superellipse-style squircle corners as
// Figma draws them), vector paths with bézier handles, and the operands of a boolean. The segment builders are pure
// (tested in shapes.test.ts); `pathOf` turns segments into a Path2D when drawing.

import { corners } from "./doc.ts";
import type { Layer } from "./layers.ts";
import type { DNode, SubPath } from "./types.ts";

export type Seg = ["M" | "L", number, number] | ["C", number, number, number, number, number, number] | ["Z"];
export type Radii = [number, number, number, number];

const rad = (d: number) => (d * Math.PI) / 180;

/** One corner in a canonical frame: the corner at (0, 0), the edge arriving along +x from (-p, 0), leaving down +y to (0, p). */
export function cornerCurves(r: number, smoothing: number, budget: number): { p: number; curves: number[][] } {
  if (r <= 0) return { p: 0, curves: [] };
  const xi = Math.max(0, Math.min(smoothing, budget / r - 1));
  const p = (1 + xi) * r;
  const arcMeasure = 90 * (1 - xi);
  const arcLen = Math.sin(rad(arcMeasure / 2)) * r * Math.SQRT2;
  const alpha = (90 - arcMeasure) / 2;
  const p3p4 = r * Math.tan(rad(alpha / 2));
  const beta = 45 * xi;
  const c = p3p4 * Math.cos(rad(beta));
  const d = c * Math.tan(rad(beta));
  const b = (p - arcLen - c - d) / 3;
  const a = 2 * b;
  const s0 = [-p, 0];
  const p1 = [-p + a + b + c, d];
  // The far half mirrors the near half across the corner's diagonal: (u, v) -> (-v, -u).
  const mir = (q: number[]) => [-q[1], -q[0]];
  const p2 = mir(p1);
  const th = rad(arcMeasure);
  const bt = rad(beta);
  const k = (4 / 3) * Math.tan(th / 4) * r;
  const arc = [p1[0] + k * Math.cos(bt), p1[1] + k * Math.sin(bt), p2[0] - k * Math.cos(bt + th), p2[1] - k * Math.sin(bt + th), p2[0], p2[1]];
  const near = [s0[0] + a, s0[1], s0[0] + a + b, s0[1], p1[0], p1[1]];
  const far = [...mir([s0[0] + a + b, s0[1]]), ...mir([s0[0] + a, s0[1]]), 0, p];
  return { p, curves: [near, arc, far] };
}

/**
 * A rounded rectangle as segments, corners in the canvas's order (top-left, top-right, bottom-right, bottom-left).
 * `smoothing` 0 gives plain circular arcs; 0.6 is the iOS look; 1 the softest.
 */
export function roundedRectSegs(x: number, y: number, w: number, h: number, radii: Radii, smoothing: number): Seg[] {
  const budget = Math.max(0, Math.min(w, h) / 2);
  const [tl, tr, br, bl] = radii.map((v) => Math.max(0, Math.min(v, budget)));
  const s = Math.max(0, Math.min(1, smoothing));
  // Canonical corner (u, v) -> the real one: rotate by the corner's quarter turn, then move to the corner.
  const place: [number, number, (u: number, v: number) => [number, number]][] = [
    [x + w, y, (u, v) => [u, v]],
    [x + w, y + h, (u, v) => [-v, u]],
    [x, y + h, (u, v) => [-u, -v]],
    [x, y, (u, v) => [v, -u]],
  ];
  const out: Seg[] = [];
  [tr, br, bl, tl].forEach((r, i) => {
    const [cx, cy, f] = place[i];
    const at = (u: number, v: number): [number, number] => {
      const [a, b] = f(u, v);
      return [cx + a, cy + b];
    };
    const { p, curves } = cornerCurves(r, s, budget);
    const start = at(-p, 0);
    out.push([out.length ? "L" : "M", start[0], start[1]]);
    for (const c of curves) {
      const q1 = at(c[0], c[1]);
      const q2 = at(c[2], c[3]);
      const q3 = at(c[4], c[5]);
      out.push(["C", q1[0], q1[1], q2[0], q2[1], q3[0], q3[1]]);
    }
  });
  out.push(["Z"]);
  return out;
}

/** Vector sub-paths as segments, moved by (ox, oy). A point's `in`/`out` are handles relative to it. */
export function vectorSegs(paths: SubPath[], ox: number, oy: number): Seg[] {
  const out: Seg[] = [];
  for (const sp of paths) {
    const pts = sp.points;
    if (pts.length < 2) continue;
    out.push(["M", ox + pts[0].x, oy + pts[0].y]);
    const link = (a: (typeof pts)[number], b: (typeof pts)[number]) => {
      const o = a.out ?? [0, 0];
      const i = b.in ?? [0, 0];
      if (!o[0] && !o[1] && !i[0] && !i[1]) out.push(["L", ox + b.x, oy + b.y]);
      else out.push(["C", ox + a.x + o[0], oy + a.y + o[1], ox + b.x + i[0], oy + b.y + i[1], ox + b.x, oy + b.y]);
    };
    for (let i = 1; i < pts.length; i++) link(pts[i - 1], pts[i]);
    if (sp.closed) {
      link(pts[pts.length - 1], pts[0]);
      out.push(["Z"]);
    }
  }
  return out;
}

/** Whether any sub-path is closed (an all-open vector has no inside to fill or to stroke inside/outside). */
export const hasClosed = (paths: SubPath[]) => paths.some((p) => p.closed && p.points.length > 1);

/** Segments → a Path2D. */
export function pathOf(segs: Seg[], into: Path2D = new Path2D()): Path2D {
  for (const s of segs) {
    if (s[0] === "M") into.moveTo(s[1], s[2]);
    else if (s[0] === "L") into.lineTo(s[1], s[2]);
    else if (s[0] === "C") into.bezierCurveTo(s[1], s[2], s[3], s[4], s[5], s[6]);
    else into.closePath();
  }
  return into;
}

/** A rounded rectangle path; plain circular corners use the canvas's own roundRect. */
export function rectPath(x: number, y: number, w: number, h: number, r: Radii, smoothing = 0): Path2D {
  const p = new Path2D();
  if (!r[0] && !r[1] && !r[2] && !r[3]) {
    p.rect(x, y, w, h);
    return p;
  }
  if (smoothing > 0.001) return pathOf(roundedRectSegs(x, y, w, h, r, smoothing), p);
  const m = Math.max(0, Math.min(w, h) / 2);
  p.roundRect(x, y, w, h, r.map((v) => Math.max(0, Math.min(v, m))));
  return p;
}

/** The node's outline grown by `d` px on every side (negative: shrunk); radii follow, so corners stay concentric. */
export function grownPath(n: DNode, x: number, y: number, w: number, h: number, d: number): Path2D {
  const gw = Math.max(0, w + 2 * d);
  const gh = Math.max(0, h + 2 * d);
  if (n.type === "ellipse") {
    const p = new Path2D();
    p.ellipse(x + w / 2, y + h / 2, gw / 2, gh / 2, 0, 0, Math.PI * 2);
    return p;
  }
  const r = corners(n).map((v) => (v > 0 ? Math.max(0, v + d) : 0)) as Radii;
  return rectPath(x - d, y - d, gw, gh, r, n.smoothing ?? 0);
}

/** Whether growing by `d` can be drawn exactly (rectangles, ellipses and frames); others are stroked instead. */
export const growsExactly = (n: DNode) => n.type !== "vector" && n.type !== "boolean" && n.type !== "line";

/** One operand of a boolean: its outline, or (a nested boolean) the raster of its result. */
export interface Operand {
  path: Path2D;
  rule: CanvasFillRule;
  mask: Layer | null;
}
/** What a node draws on: its outline in world coordinates (a boolean also has the raster of its result). */
export interface Shape {
  path: Path2D;
  rule: CanvasFillRule;
  /** A line or an unclosed vector: strokes only, always centred. */
  open: boolean;
  /** Same size and transform as the canvas it was made for; the shape's pixels (alpha). Booleans only. */
  mask?: Layer;
  ops?: Operand[];
  boolOp?: string;
}

/** The outline of every node but a boolean. Null when there is nothing to draw (a vector with no points). */
export function plainShape(n: DNode, x: number, y: number, w: number, h: number): Shape | null {
  if (n.type === "line") {
    const p = new Path2D();
    p.moveTo(x, n.flip ? y + h : y);
    p.lineTo(x + w, n.flip ? y : y + h);
    return { path: p, rule: "nonzero", open: true };
  }
  if (n.type === "vector") {
    const segs = vectorSegs(n.paths ?? [], x, y);
    if (!segs.length) return null;
    return { path: pathOf(segs), rule: n.winding === "evenodd" ? "evenodd" : "nonzero", open: !hasClosed(n.paths ?? []) };
  }
  if (n.type === "ellipse") {
    const p = new Path2D();
    p.ellipse(x + w / 2, y + h / 2, Math.max(0, w / 2), Math.max(0, h / 2), 0, 0, Math.PI * 2);
    return { path: p, rule: "nonzero", open: false };
  }
  return { path: rectPath(x, y, w, h, corners(n), n.smoothing ?? 0), rule: "nonzero", open: false };
}
