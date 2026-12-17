// Rotation geometry (APP_SPEC "Design mode", Tools): a node's `rotation` is degrees, clockwise on screen, about the
// centre of its (unrotated) box; children rotate with it and transforms compose. Pure: normalising and snapping
// angles, rotated bounds, hit tests, resizing in a rotated node's own axes, and the document-aware helpers that find a
// node's place on the page through its rotated ancestors.

import type { Doc } from "./types.ts";
import { aabbThrough, apply, IDENT, invert, mul, quadOf, rotAbout, translateMat } from "./xf.ts";
import type { Mat, Rect4 } from "./xf.ts";
import { resizeBox } from "./geometry.ts";
import type { Handle } from "./geometry.ts";

export type { Mat } from "./xf.ts";

/** An angle in degrees as (-180, 180]: 270 → -90, -180 → 180, 360 → 0. Never -0. */
export function normaliseAngle(deg: number): number {
  if (!Number.isFinite(deg)) return 0;
  let a = deg % 360;
  if (a > 180) a -= 360;
  else if (a <= -180) a += 360;
  a = Math.round(a * 1e6) / 1e6;
  return a === 0 ? 0 : a;
}

/** The angle snapped to a multiple of `step` degrees (Shift while rotating: 15). */
export const snapAngle = (deg: number, step = 15) => normaliseAngle(Math.round(deg / step) * step);

/** The axis-aligned box around `box` rotated by `deg` about its centre. */
export function rotatedBounds(box: Rect4, deg: number): Rect4 {
  if (!deg) return box;
  return aabbThrough(box, rotAbout(box.x + box.w / 2, box.y + box.h / 2, deg));
}

/** Whether (x, y) is inside `box` rotated by `deg` about its centre, with `tol` of slack around it. */
export function pointInRotatedBox(box: Rect4, deg: number, x: number, y: number, tol = 0): boolean {
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  const [lx, ly] = deg ? apply(rotAbout(cx, cy, -deg), x, y) : [x, y];
  return lx >= box.x - tol && lx <= box.x + box.w + tol && ly >= box.y - tol && ly <= box.y + box.h + tol;
}

/** A page point rotated about a centre. */
export const rotatePoint = (x: number, y: number, cx: number, cy: number, deg: number): [number, number] => apply(rotAbout(cx, cy, deg), x, y);

/**
 * Resizing a rotated box from a handle, in its own axes: the pointer's page delta is turned back into the box's
 * frame, the box resizes there (the opposite side stays put), and the result is placed so the opposite corner or side
 * has not moved on the page. Returns the new unrotated box (the rotation is unchanged).
 */
export function resizeRotated(box: Rect4, deg: number, handle: Handle, dx: number, dy: number, opts: { ratio?: boolean; center?: boolean; min?: number } = {}): Rect4 {
  const [ldx, ldy] = apply(rotAbout(0, 0, -deg), dx, dy);
  const lb = resizeBox({ x: 0, y: 0, w: box.w, h: box.h }, handle, ldx, ldy, opts);
  const cx = box.x + box.w / 2;
  const cy = box.y + box.h / 2;
  const [ox, oy] = apply(rotAbout(0, 0, deg), lb.x + lb.w / 2 - box.w / 2, lb.y + lb.h / 2 - box.h / 2);
  return { x: cx + ox - lb.w / 2, y: cy + oy - lb.h / 2, w: lb.w, h: lb.h };
}

/** The angle after dragging a rotate handle: the start angle plus how far the pointer swung round the centre. */
export function rotateDrag(centre: { x: number; y: number }, start: { x: number; y: number }, now: { x: number; y: number }, startDeg: number, snap = false): number {
  const a0 = Math.atan2(start.y - centre.y, start.x - centre.x);
  const a1 = Math.atan2(now.y - centre.y, now.x - centre.x);
  const deg = startDeg + ((a1 - a0) * 180) / Math.PI;
  return snap ? snapAngle(deg) : normaliseAngle(deg);
}

const CURSORS: Record<Handle, number> = { n: 0, ne: 45, e: 90, se: 135, s: 180, sw: 225, w: 270, nw: 315 };
/** The resize cursor for a handle on a box turned by `deg` (the nearest of the four double arrows). */
export function resizeCursor(handle: Handle, deg: number): string {
  const a = (((CURSORS[handle] + deg) % 360) + 360) % 360;
  const k = Math.round(a / 45) % 8;
  return ["ns-resize", "nesw-resize", "ew-resize", "nwse-resize", "ns-resize", "nesw-resize", "ew-resize", "nwse-resize"][k];
}

/** Which corner's rotate zone (just outside a corner of the box, `lo`..`hi` px away) a screen point is in, or null. */
export function rotateZone(corners: [number, number][], x: number, y: number, lo = 6, hi = 16): number | null {
  for (let i = 0; i < corners.length; i++) {
    const [cx, cy] = corners[i];
    const d = Math.hypot(x - cx, y - cy);
    if (d < lo || d > hi) continue;
    // Outside the box: on the far side of both edges that meet at this corner.
    const p = corners[(i + corners.length - 1) % corners.length];
    const n = corners[(i + 1) % corners.length];
    const out = (ax: number, ay: number) => (x - cx) * (cx - ax) + (y - cy) * (cy - ay);
    if (out(p[0], p[1]) > 0 || out(n[0], n[1]) > 0) return i;
  }
  return null;
}

// ---------- the document: where a node is on the page ----------

const rotOf = (doc: Doc, id: string) => doc.nodes[id]?.rotation ?? 0;

/** The chain from the page-level ancestor down to `id`. */
function chain(doc: Doc, id: string): string[] {
  const out: string[] = [];
  let at: string | undefined = id;
  for (let i = 0; at && doc.nodes[at] && i < 1000; i++) {
    out.push(at);
    at = doc.nodes[at].parent;
  }
  return out.reverse();
}

/** Whether the node or any ancestor is rotated. */
export function isRotated(doc: Doc, id: string): boolean {
  let at: string | undefined = id;
  for (let i = 0; at && doc.nodes[at] && i < 1000; i++) {
    if (doc.nodes[at].rotation) return true;
    at = doc.nodes[at].parent;
  }
  return false;
}

/** Maps a node's own coordinates (0..w, 0..h from its top-left) to the page. */
export function contentMat(doc: Doc, id: string): Mat {
  let m: Mat = IDENT;
  for (const a of chain(doc, id)) {
    const n = doc.nodes[a];
    m = mul(m, translateMat(n.x, n.y));
    if (n.rotation) m = mul(m, rotAbout(n.w / 2, n.h / 2, n.rotation));
  }
  return m;
}

/** Maps the coordinates children (and this node's `x`, `y`) live in to the page: the parent's content. */
export const parentMat = (doc: Doc, id: string): Mat => {
  const p = doc.nodes[id]?.parent;
  return p && doc.nodes[p] ? contentMat(doc, p) : IDENT;
};

/** The node's turn on the page: its own rotation plus its ancestors'. */
export function worldAngle(doc: Doc, id: string): number {
  let a = 0;
  for (const c of chain(doc, id)) a += rotOf(doc, c);
  return normaliseAngle(a);
}

/** The node's four corners on the page (top-left, top-right, bottom-right, bottom-left). */
export const worldQuad = (doc: Doc, id: string): [number, number][] => quadOf({ x: 0, y: 0, w: doc.nodes[id].w, h: doc.nodes[id].h }, contentMat(doc, id));

/** The axis-aligned box around the node as it appears on the page. */
export const worldBox = (doc: Doc, id: string): Rect4 => aabbThrough({ x: 0, y: 0, w: doc.nodes[id].w, h: doc.nodes[id].h }, contentMat(doc, id));

/** The centre of the node on the page. */
export function worldCentre(doc: Doc, id: string): { x: number; y: number } {
  const [x, y] = apply(contentMat(doc, id), doc.nodes[id].w / 2, doc.nodes[id].h / 2);
  return { x, y };
}

/** A page delta turned into the axes children of `parentId` live in (for moving a node inside a rotated parent). */
export function localDelta(doc: Doc, parentId: string, dx: number, dy: number): [number, number] {
  const m = doc.nodes[parentId] ? contentMat(doc, parentId) : IDENT;
  return apply(invert([m[0], m[1], m[2], m[3], 0, 0]), dx, dy);
}

/**
 * The fields that put node `id` (size w × h) with its centre at (cx, cy) on the page, turned `world` degrees on the
 * page: its `x`, `y`, `w`, `h` and `rotation` in its parent's own coordinates.
 */
export function placeWorld(doc: Doc, id: string, centre: { x: number; y: number }, world: number, w: number, h: number): { x: number; y: number; w: number; h: number; rotation: number } {
  const [lx, ly] = apply(invert(parentMat(doc, id)), centre.x, centre.y);
  const parentTurn = normaliseAngle(worldAngle(doc, id) - rotOf(doc, id));
  const r = (v: number) => Math.round(v * 100) / 100;
  return { x: r(lx - w / 2), y: r(ly - h / 2), w, h, rotation: Math.round(normaliseAngle(world - parentTurn) * 100) / 100 };
}
