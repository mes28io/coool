// Pure helpers for the canvas tools (APP_SPEC "Tools on the canvas"): group resize and scale maths, snapping to guides
// and layout-grid edges, crisp overlay lines, the pen / pencil / vector-edit ops, camera animation and the minimap's
// mapping. No DOM and no React, so node tests them; Canvas.tsx only wires them to pointers.

import { absOf, gridsOf } from "./doc.ts";
import type { Box, Handle } from "./geometry.ts";
import { gridLines } from "./gridSnap.ts";
import { bounds, hitPoint, normalize, reverse } from "./pathEdit.ts";
import { fitCamera } from "./panelRules.ts";
import type { Camera } from "./panelRules.ts";
import type { Doc, Guide, Op, SubPath } from "./types.ts";

const r2 = (n: number) => Math.round(n * 100) / 100;

// ---------- crisp overlay lines ----------

/** The coordinate (CSS px) a `lw`-wide line must sit at so it covers whole device pixels at `dpr` (never blurry). */
export function snapLine(v: number, dpr: number, lw = 1): number {
  const dev = Math.max(1, Math.round(lw * dpr));
  const at = Math.round(v * dpr);
  return (dev % 2 === 1 ? at + 0.5 : at) / dpr;
}

/** A box's outline rectangle (x, y, w, h to stroke with a `lw` line) snapped so every edge is crisp. */
export function crispRect(b: Box, dpr: number, lw = 1): Box {
  const x0 = snapLine(b.x, dpr, lw);
  const y0 = snapLine(b.y, dpr, lw);
  const x1 = snapLine(b.x + b.w, dpr, lw);
  const y1 = snapLine(b.y + b.h, dpr, lw);
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

// ---------- drag maths ----------

/** Shift while dragging a point: the offset snapped to the nearest 45 degrees, same length. */
export function constrain45(dx: number, dy: number): [number, number] {
  const len = Math.hypot(dx, dy);
  if (!len) return [0, 0];
  const a = Math.round(Math.atan2(dy, dx) / (Math.PI / 4)) * (Math.PI / 4);
  return [clean(Math.cos(a) * len), clean(Math.sin(a) * len)];
}
const clean = (n: number) => (Math.abs(n) < 1e-9 ? 0 : n);

/** Shift while moving nodes: the offset along the dominant axis only. */
export function dominantAxis(dx: number, dy: number): [number, number] {
  return Math.abs(dx) > Math.abs(dy) ? [dx, 0] : [0, dy];
}

/** The fixed point of a uniform scale from a handle: the opposite handle, or the centre with Alt. */
export function scaleOrigin(handle: Handle, start: Box, fromCentre: boolean): [number, number] {
  const cx = start.x + start.w / 2;
  const cy = start.y + start.h / 2;
  if (fromCentre) return [cx, cy];
  const x = handle.includes("w") ? start.x + start.w : handle.includes("e") ? start.x : cx;
  const y = handle.includes("n") ? start.y + start.h : handle.includes("s") ? start.y : cy;
  return [x, y];
}

/** The uniform factor a resized box stands for. */
export function scaleFactor(start: Box, box: Box): number {
  if (start.w > 0) return box.w / start.w;
  return start.h > 0 ? box.h / start.h : 1;
}

/** "×1.5" for the size label while scaling. */
export function factorLabel(k: number): string {
  return `×${String(Math.round(k * 100) / 100)}`;
}

// ---------- group resize ----------

/** Kinds whose children are resized with them (their box is the union of the children); frames keep their constraints. */
const FOLLOWS = new Set(["group", "boolean"]);

/**
 * The page boxes every node of the selection takes when the union `from` is resized to `to`: each root maps
 * proportionally; the children of groups and booleans follow (`deep`: every descendant, for a uniform scale).
 */
export function proportionalBoxes(doc: Doc, ids: string[], from: Box, to: Box, deep = false): Map<string, Box> {
  const sx = from.w > 0 ? to.w / from.w : 1;
  const sy = from.h > 0 ? to.h / from.h : 1;
  const map = (b: Box): Box => ({ x: to.x + (b.x - from.x) * sx, y: to.y + (b.y - from.y) * sy, w: b.w * sx, h: b.h * sy });
  const out = new Map<string, Box>();
  const visit = (id: string, follow: boolean) => {
    const n = doc.nodes[id];
    if (!n || out.has(id)) return;
    const a = absOf(doc, id);
    out.set(id, map({ x: a.x, y: a.y, w: n.w, h: n.h }));
    if (follow || FOLLOWS.has(n.type)) for (const c of n.children ?? []) visit(c, deep || FOLLOWS.has(n.type));
  };
  for (const id of ids) visit(id, deep);
  return out;
}

/** `update` ops (x, y, w, h in each parent's own coordinates) for boxes computed by `proportionalBoxes`. */
export function resizeOps(doc: Doc, boxes: Map<string, Box>): Op[] {
  const ops: Op[] = [];
  for (const [id, b] of boxes) {
    const n = doc.nodes[id];
    if (!n) continue;
    const pb = boxes.get(n.parent);
    const po = pb ? { x: pb.x, y: pb.y } : doc.nodes[n.parent] ? absOf(doc, n.parent) : { x: 0, y: 0 };
    ops.push({ op: "update", id, x: r2(b.x - po.x), y: r2(b.y - po.y), w: r2(Math.max(1, b.w)), h: r2(Math.max(n.type === "line" ? 0 : 1, b.h)) });
  }
  return ops;
}

// ---------- snapping to guides and layout grids ----------

/** The page x and y lines of a frame's visible layout grids (columns and rows: both edges of each), in page coordinates. */
export function gridEdges(doc: Doc, frameId: string): { xs: number[]; ys: number[] } {
  const n = doc.nodes[frameId];
  if (!n) return { xs: [], ys: [] };
  const o = absOf(doc, frameId);
  const xs: number[] = [];
  const ys: number[] = [];
  for (const g of gridsOf(doc, n)) {
    if (g.visible === false || g.type === "grid") continue;
    for (const b of gridLines(g, n.w, n.h)) {
      if (g.type === "columns") xs.push(o.x + b.x, o.x + b.x + b.w);
      else ys.push(o.y + b.y, o.y + b.y + b.h);
    }
  }
  return { xs: [...new Set(xs)], ys: [...new Set(ys)] };
}

/** Snap a moving box's near edges and centre to vertical (`xs`) and horizontal (`ys`) lines within `tol`. */
export function snapToLines(box: Box, xs: readonly number[], ys: readonly number[], tol: number): { dx: number; dy: number; x: number | null; y: number | null } {
  const best = (marks: number[], lines: readonly number[]) => {
    let d = 0;
    let at: number | null = null;
    let min = tol + 1e-9;
    for (const m of marks) {
      for (const l of lines) {
        const e = l - m;
        if (Math.abs(e) < min) {
          min = Math.abs(e);
          d = e;
          at = l;
        }
      }
    }
    return { d, at };
  };
  const bx = best([box.x, box.x + box.w / 2, box.x + box.w], xs);
  const by = best([box.y, box.y + box.h / 2, box.y + box.h], ys);
  return { dx: bx.d, dy: by.d, x: bx.at, y: by.at };
}

// ---------- guides ----------

export const guideXs = (guides: readonly Guide[]) => guides.filter((g) => g.axis === "x").map((g) => g.at);
export const guideYs = (guides: readonly Guide[]) => guides.filter((g) => g.axis === "y").map((g) => g.at);

/** The guide list after setting guide `index` (or adding one when null) at `at`; `at` null removes it. */
export function setGuide(guides: readonly Guide[], index: number | null, axis: Guide["axis"], at: number | null): Guide[] {
  const list = guides.map((g) => ({ ...g }));
  if (index === null) return at === null ? list : [...list, { axis, at: Math.round(at) }];
  if (at === null) return list.filter((_, i) => i !== index);
  list[index] = { axis: list[index].axis, at: Math.round(at) };
  return list;
}

// ---------- camera animation and zoom ----------

export const easeOut = (t: number) => 1 - (1 - Math.min(1, Math.max(0, t))) ** 3;

/** The camera `t` of the way from `a` to `b`: the view's centre moves linearly, the zoom geometrically (so a zoom feels even). */
export function lerpCamera(a: Camera, b: Camera, t: number, size: { w: number; h: number }): Camera {
  const z = a.zoom * (b.zoom / a.zoom) ** t;
  const cax = a.x + size.w / 2 / a.zoom;
  const cay = a.y + size.h / 2 / a.zoom;
  const cbx = b.x + size.w / 2 / b.zoom;
  const cby = b.y + size.h / 2 / b.zoom;
  const cx = cax + (cbx - cax) * t;
  const cy = cay + (cby - cay) * t;
  return { x: cx - size.w / 2 / z, y: cy - size.h / 2 / z, zoom: z };
}

/** ⇧2: the camera that frames the selection (more padding than a fit, up to 4x). */
export const selectionCamera = (box: Box | null, size: { w: number; h: number }): Camera =>
  fitCamera(box && { x: box.x, y: box.y, w: Math.max(1, box.w), h: Math.max(1, box.h) }, size, 72, 4);

// ---------- minimap ----------

export interface MiniMap {
  k: number;
  ox: number;
  oy: number;
}

/** How page content maps into a minimap card of `card` px (content fitted and centred, `pad` px around). */
export function miniMap(content: Box | null, card: { w: number; h: number }, pad = 8): MiniMap {
  if (!content || content.w <= 0 || content.h <= 0) return { k: 1, ox: card.w / 2, oy: card.h / 2 };
  const k = Math.min((card.w - pad * 2) / content.w, (card.h - pad * 2) / content.h);
  return { k, ox: (card.w - content.w * k) / 2 - content.x * k, oy: (card.h - content.h * k) / 2 - content.y * k };
}
export const toMini = (m: MiniMap, x: number, y: number): [number, number] => [x * m.k + m.ox, y * m.k + m.oy];
export const fromMini = (m: MiniMap, x: number, y: number): [number, number] => [(x - m.ox) / m.k, (y - m.oy) / m.k];

/** The content the minimap shows: the page's boxes plus the current view, so the viewport rectangle is always inside it. */
export function miniContent(boxes: Box[], view: Box): Box {
  let x0 = view.x, y0 = view.y, x1 = view.x + view.w, y1 = view.y + view.h;
  for (const b of boxes) {
    x0 = Math.min(x0, b.x);
    y0 = Math.min(y0, b.y);
    x1 = Math.max(x1, b.x + b.w);
    y1 = Math.max(y1, b.y + b.h);
  }
  return { x: x0, y: y0, w: x1 - x0, h: y1 - y0 };
}

// ---------- vectors: creating, editing, continuing ----------

export const STROKE_INK = "#111111";

const penStroke = (width: number) => ({ color: STROKE_INK, width, align: "center", cap: "round", join: "round" });

/**
 * The `create` op for a drawn path: `paths` in page coordinates, `origin` the parent's page position. The node box is
 * the paths' bounds; an open path gets a 2px centre stroke, a closed one a light fill.
 */
export function vectorCreateOp(id: string, parent: string, origin: { x: number; y: number }, paths: readonly SubPath[], name?: string): Op {
  const n = normalize(paths);
  const closed = paths.every((p) => p.closed);
  const op: Op = {
    op: "create", type: "vector", id, parent,
    x: r2(n.dx - origin.x), y: r2(n.dy - origin.y), w: r2(Math.max(1, n.w)), h: r2(Math.max(1, n.h)),
    paths: roundPaths(n.paths),
  };
  if (closed) {
    op.fills = ["#D9D9D9"];
    op.strokes = [];
  } else op.strokes = [penStroke(2)];
  if (name) op.name = name;
  return op;
}

/** An `update` for edited paths in the node's own coordinates: re-normalised, the node's x/y/w/h following the bounds. */
export function vectorUpdateOp(id: string, node: { x: number; y: number }, paths: readonly SubPath[]): Op {
  const n = normalize(paths);
  return { op: "update", id, paths: roundPaths(n.paths), x: r2(node.x + n.dx), y: r2(node.y + n.dy), w: r2(Math.max(1, n.w)), h: r2(Math.max(1, n.h)) };
}

function roundPaths(paths: readonly SubPath[]): SubPath[] {
  const rv = (v: [number, number] | undefined) => (v ? ([r2(v[0]), r2(v[1])] as [number, number]) : undefined);
  return paths.map((p) => ({
    ...p,
    points: p.points.map((pt) => {
      const o: SubPath["points"][number] = { x: r2(pt.x), y: r2(pt.y) };
      if (pt.in) o.in = rv(pt.in);
      if (pt.out) o.out = rv(pt.out);
      return o;
    }),
  }));
}

/** Paths moved by an offset (page ↔ node coordinates). */
export function shiftPaths(paths: readonly SubPath[], dx: number, dy: number): SubPath[] {
  return paths.map((p) => ({ ...p, points: p.points.map((pt) => ({ ...pt, x: pt.x + dx, y: pt.y + dy })) }));
}

/** Which end of an open sub-path a point is on (within `radius`): the pen continues from it. */
export function endpointHit(paths: readonly SubPath[], x: number, y: number, radius: number): { sub: number; end: "start" | "end" } | null {
  let best: { sub: number; end: "start" | "end" } | null = null;
  let bestD = Infinity;
  for (let sub = 0; sub < paths.length; sub++) {
    const p = paths[sub];
    if (p.closed || p.points.length < 2) continue;
    for (const end of ["start", "end"] as const) {
      const pt = end === "start" ? p.points[0] : p.points[p.points.length - 1];
      const d = Math.hypot(pt.x - x, pt.y - y);
      if (d <= radius && d < bestD) {
        best = { sub, end };
        bestD = d;
      }
    }
  }
  return best;
}

/** The sub-path the pen continues: reversed when it grows from its start, so the new points always append. */
export function continueFrom(paths: readonly SubPath[], hit: { sub: number; end: "start" | "end" }): { paths: SubPath[]; sub: number } {
  return { paths: hit.end === "start" ? reverse(paths, hit.sub) : [...paths], sub: hit.sub };
}

/** Points closer than `min` to the last kept one are dropped (a freehand drag has many); the last point always stays. */
export function thinPoints(points: readonly [number, number][], min: number): [number, number][] {
  const out: [number, number][] = [];
  for (const p of points) {
    const last = out[out.length - 1];
    if (!last || Math.hypot(p[0] - last[0], p[1] - last[1]) >= min) out.push(p);
  }
  const end = points[points.length - 1];
  if (end && out.length && (out[out.length - 1][0] !== end[0] || out[out.length - 1][1] !== end[1])) {
    if (out.length > 1 && Math.hypot(end[0] - out[out.length - 1][0], end[1] - out[out.length - 1][1]) < min / 2) out[out.length - 1] = end;
    else out.push(end);
  }
  return out;
}

/** Only the handles of selected points (the ones the editor draws and lets the pointer grab). */
export function handlesOfSelected(paths: readonly SubPath[], selected: ReadonlySet<string>): SubPath[] {
  return paths.map((p, sub) => ({ ...p, points: p.points.map((pt, i) => (selected.has(`${sub}:${i}`) ? pt : { x: pt.x, y: pt.y })) }));
}

/** The points of `paths` inside a box (marquee). */
export function pointsIn(paths: readonly SubPath[], box: Box): { sub: number; i: number }[] {
  const out: { sub: number; i: number }[] = [];
  paths.forEach((p, sub) =>
    p.points.forEach((pt, i) => {
      if (pt.x >= box.x && pt.x <= box.x + box.w && pt.y >= box.y && pt.y <= box.y + box.h) out.push({ sub, i });
    }));
  return out;
}

export { bounds, hitPoint };

// ---------- booleans, slices ----------

export type BoolOp = "union" | "subtract" | "intersect" | "exclude";
/** ⌥⇧ + key (by physical key code, as Option changes the typed letter). */
export const BOOL_CODES: Record<string, BoolOp> = { KeyU: "union", KeyS: "subtract", KeyI: "intersect", KeyX: "exclude" };
export const BOOL_LABEL: Record<BoolOp, string> = { union: "Union", subtract: "Subtract", intersect: "Intersect", exclude: "Exclude" };

/** The `create` op of a slice dragged out over `box` (page coordinates). */
export function sliceOp(id: string, parent: string, origin: { x: number; y: number }, box: Box, name: string): Op {
  return {
    op: "create", type: "slice", id, parent, name,
    x: r2(box.x - origin.x), y: r2(box.y - origin.y), w: r2(Math.max(1, box.w)), h: r2(Math.max(1, box.h)),
    exports: [{ format: "png", scale: 2, suffix: "" }],
  };
}

/** The extent of a box on a ruler axis (x: the top ruler, y: the left one) in screen px, for the highlight band. */
export function rulerBand(box: Box | null, cam: Camera, axis: "x" | "y"): [number, number] | null {
  if (!box) return null;
  const a = axis === "x" ? (box.x - cam.x) * cam.zoom : (box.y - cam.y) * cam.zoom;
  const len = (axis === "x" ? box.w : box.h) * cam.zoom;
  return [a, a + len];
}

// ---------- exporting a slice ----------

/**
 * A copy of the document in which a slice is a clipping frame holding the page's top-level layers, shifted so the
 * slice's corner is the origin: `renderNodePng(doc, "__slice", …)` then draws exactly the region (slices draw nothing).
 */
export function regionDoc(doc: Doc, page: string, sliceId: string): Doc | null {
  const s = doc.nodes[sliceId];
  const pg = doc.pages.find((p) => p.id === page);
  if (!s || !pg) return null;
  const a = absOf(doc, sliceId);
  const kids = pg.children.filter((c) => c !== sliceId && doc.nodes[c] && doc.nodes[c].type !== "slice");
  const nodes = { ...doc.nodes };
  for (const k of kids) nodes[k] = { ...doc.nodes[k], parent: "__slice", x: doc.nodes[k].x - a.x, y: doc.nodes[k].y - a.y };
  nodes.__slice = { type: "frame", parent: page, name: s.name, x: a.x, y: a.y, w: s.w, h: s.h, fills: [], clip: true, children: kids };
  return { ...doc, nodes };
}
