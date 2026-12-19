import type { Item } from "./doc.ts";
import { aabbThrough, apply, inverseOf } from "./xf.ts";

export interface Box { x: number; y: number; w: number; h: number }

export type Guide =
  | { kind: "line"; axis: "x" | "y"; at: number; from: number; to: number }
  | { kind: "gap"; axis: "x" | "y"; a: number; b: number; at: number; value: number };

export type Handle = "nw" | "n" | "ne" | "e" | "se" | "s" | "sw" | "w";

type Axis = "x" | "y";
type Placement = { id: string; box: Box };

function span(box: Box, axis: Axis): [number, number] {
  return [box[axis], box[axis] + (axis === "x" ? box.w : box.h)];
}

function cross(axis: Axis): Axis {
  return axis === "x" ? "y" : "x";
}

function lines(box: Box, axis: Axis): number[] {
  const [start, end] = span(box, axis);
  return [start, start + (end - start) / 2, end];
}

/** Enclose all the boxes. */
export function union(boxes: Box[]): Box | null {
  if (!boxes.length) return null;
  let x = Infinity, y = Infinity, right = -Infinity, bottom = -Infinity;
  for (const box of boxes) {
    x = Math.min(x, box.x);
    y = Math.min(y, box.y);
    right = Math.max(right, box.x + box.w);
    bottom = Math.max(bottom, box.y + box.h);
  }
  return { x, y, w: right - x, h: bottom - y };
}

export function touches(a: Box, b: Box): boolean {
  return a.x <= b.x + b.w && b.x <= a.x + a.w && a.y <= b.y + b.h && b.y <= a.y + a.h;
}

export function inside(b: Box, x: number, y: number): boolean {
  return x >= b.x && x <= b.x + b.w && y >= b.y && y <= b.y + b.h;
}

/** An item's box as it appears on the page (the box itself unless it, or an ancestor, is rotated). */
export const itemBox = (item: Item): Box => (item.xf ? aabbThrough(item, item.xf) : item);

function hitsShape(item: Item, x0: number, y0: number, tol: number): boolean {
  const { w, h, n } = item;
  let x = x0;
  let y = y0;
  if (item.xf) [x, y] = apply(inverseOf(item.xf), x0, y0);
  if (n.type === "line") {
    const px = x - item.x;
    const py = y - item.y - (n.flip ? h : 0);
    const vy = n.flip ? -h : h;
    const lengthSquared = w * w + vy * vy;
    const t = lengthSquared ? Math.max(0, Math.min(1, (px * w + py * vy) / lengthSquared)) : 0;
    return Math.hypot(px - t * w, py - t * vy) <= tol;
  }
  if (!inside(item, x, y)) return false;
  if (n.type !== "ellipse") return true;
  const ex = w ? (x - item.x) / w * 2 - 1 : 0;
  const ey = h ? (y - item.y) / h * 2 - 1 : 0;
  return ex * ex + ey * ey <= 1;
}

/** Find visible hits from top to bottom. */
export function hitsAt(items: Item[], x: number, y: number, tol = 3): string[] {
  const hits: string[] = [];
  for (let i = items.length - 1; i >= 0; i--) {
    const item = items[i];
    if (!item.hidden && (!item.clip || inside(item.clip, ...(item.clipXf ? apply(inverseOf(item.clipXf), x, y) : [x, y]) as [number, number])) && hitsShape(item, x, y, tol)) {
      hits.push(item.id);
    }
  }
  return hits;
}

export function marquee(items: Item[], rect: Box): string[] {
  return items.filter((item) => !item.hidden && touches(itemBox(item), rect)).map((item) => item.id);
}

function nearest(sources: number[], targets: number[], threshold: number, low = -Infinity, high = Infinity): number {
  let best: number | undefined;
  for (const source of sources) {
    for (const target of targets) {
      const delta = target - source;
      if (delta >= low && delta <= high && Math.abs(delta) <= threshold &&
          (best === undefined || Math.abs(delta) < Math.abs(best))) best = delta;
    }
  }
  return best ?? 0;
}

function lineGuides(box: Box, axis: Axis, sources: number[], others: Box[]): Guide[] {
  const [start, end] = span(box, cross(axis));
  const guides: Guide[] = [];
  const seen = new Set<string>();
  for (const other of others) {
    const [a, b] = span(other, cross(axis));
    for (const at of lines(other, axis)) {
      if (!sources.some((source) => Math.abs(source - at) <=
        Number.EPSILON * Math.max(1, Math.abs(source), Math.abs(at)) * 4)) continue;
      const from = Math.min(start, a);
      const to = Math.max(end, b);
      const key = [at, from, to].join(",");
      if (seen.has(key)) continue;
      seen.add(key);
      guides.push({ kind: "line", axis, at, from, to });
    }
  }
  return guides;
}

function gapSnap(box: Box, axis: Axis, others: Box[], threshold: number, lineDelta: number) {
  const [start, end] = span(box, axis);
  const [rowStart, rowEnd] = span(box, cross(axis));
  const row = others.filter((other) => {
    const [a, b] = span(other, cross(axis));
    return Math.min(b, rowEnd) > Math.max(a, rowStart);
  }).map((other) => span(other, axis)).sort((a, b) => a[0] - b[0] || a[1] - b[1]);

  let left = -Infinity;
  let right = Infinity;
  for (const [a, b] of row) {
    if (b <= start) left = Math.max(left, b);
    if (a >= end) right = Math.min(right, a);
  }

  let best: { delta: number; guides: Guide[] } | undefined;
  const at = rowStart + (rowEnd - rowStart) / 2;
  const gap = (a: number, b: number): Guide => ({ kind: "gap", axis, a, b, at, value: b - a });
  for (let i = 1; i < row.length; i++) {
    const a = row[i - 1][1];
    const b = row[i][0];
    if (b < a || (a < end && b > start)) continue;
    const value = b - a;
    for (const side of [-1, 1]) {
      const correction = side === -1 ? left + value - start : right - value - end;
      const delta = Math.abs(correction) <= 0.5 ? 0 : correction;
      if (!Number.isFinite(delta) || Math.abs(delta) > threshold ||
          Math.abs(lineDelta + delta) > threshold ||
          (best && Math.abs(delta) >= Math.abs(best.delta))) continue;
      if (row.some(([lo, hi]) => lo < end + delta && hi > start + delta)) continue;
      const movingGap = side === -1 ? gap(left, start + delta) : gap(end + delta, right);
      best = { delta, guides: [gap(a, b), movingGap] };
    }
  }
  return best;
}

/** Snap a move to alignment lines and nearby matching gaps. */
export function snapMove(moving: Box, others: Box[], threshold: number): { dx: number; dy: number; guides: Guide[] } {
  const lineX = nearest(lines(moving, "x"), others.flatMap((box) => lines(box, "x")), threshold);
  const lineY = nearest(lines(moving, "y"), others.flatMap((box) => lines(box, "y")), threshold);
  let dx = lineX;
  let dy = lineY;
  const box = { ...moving, x: moving.x + dx, y: moving.y + dy };
  const horizontal = gapSnap(box, "x", others, threshold, dx);
  dx += horizontal?.delta ?? 0;
  box.x = moving.x + dx;
  const vertical = gapSnap(box, "y", others, threshold, dy);
  dy += vertical?.delta ?? 0;
  box.y = moving.y + dy;
  if (horizontal && !gapSnap(box, "x", others, 0, 0)) {
    dy = lineY;
    box.y = moving.y + dy;
  }
  const guides = (["x", "y"] as const).flatMap((axis) => [
    ...lineGuides(box, axis, lines(box, axis), others),
    ...(gapSnap(box, axis, others, 0, 0)?.guides ?? []),
  ]);
  return { dx, dy, guides };
}

/** Snap the requested edges while keeping the box from inverting. */
export function snapResize(box: Box, edges: { l?: boolean; r?: boolean; t?: boolean; b?: boolean }, others: Box[], threshold: number): { box: Box; guides: Guide[] } {
  const resize = (axis: Axis, low?: boolean, high?: boolean) => {
    let [start, end] = span(box, axis);
    const targets = others.flatMap((other) => lines(other, axis));
    if (low) start += nearest([start], targets, threshold, -Infinity, end - start);
    if (high) end += nearest([end], targets, threshold, start - end);
    return { start, end, active: [...(low ? [start] : []), ...(high ? [end] : [])] };
  };
  const x = resize("x", edges.l, edges.r);
  const y = resize("y", edges.t, edges.b);
  const result = { x: x.start, y: y.start, w: x.end - x.start, h: y.end - y.start };
  return { box: result, guides: [...lineGuides(result, "x", x.active, others), ...lineGuides(result, "y", y.active, others)] };
}

/**
 * Pixel-snap a resized box: only the edges that moved are rounded, and only when that edge started on a whole unit
 * (like moving, a box that began between pixels stays there). The size never collapses below one unit.
 */
export function snapResizePixels(start: Box, box: Box): Box {
  const edge = (from: number, to: number) => (from !== to && Number.isInteger(from) ? Math.round(to) : to);
  const L = edge(start.x, box.x);
  const T = edge(start.y, box.y);
  const R = edge(start.x + start.w, box.x + box.w);
  const B = edge(start.y + start.h, box.y + box.h);
  return R - L >= 1 && B - T >= 1 ? { x: L, y: T, w: R - L, h: B - T } : box;
}

/** Resize from a handle, preserving the anchor through flips. */
export function resizeBox(start: Box, handle: Handle, dx: number, dy: number, opts: { ratio?: boolean; center?: boolean; min?: number }): Box {
  const horizontal = handle.includes("w") ? -1 : handle.includes("e") ? 1 : 0;
  const vertical = handle.includes("n") ? -1 : handle.includes("s") ? 1 : 0;
  const factor = opts.center ? 2 : 1;
  const signedW = start.w + horizontal * dx * factor;
  const signedH = start.h + vertical * dy * factor;
  const min = Math.max(Number.MIN_VALUE, opts.min ?? 1);
  let w = Math.max(min, Math.abs(signedW));
  let h = Math.max(min, Math.abs(signedH));
  if (opts.ratio && start.w > 0 && start.h > 0) {
    const sx = signedW / start.w;
    const sy = signedH / start.h;
    const scale = Math.max(
      min / start.w,
      min / start.h,
      Math.abs(Math.abs(sx - 1) >= Math.abs(sy - 1) ? sx : sy),
    );
    w = start.w * scale;
    h = start.h * scale;
  }
  const position = (at: number, size: number, next: number, direction: number, signed: number) => {
    if (opts.center || !direction) return at + (size - next) / 2;
    const anchor = direction < 0 ? at + size : at;
    const side = signed < 0 ? -direction : direction;
    return side < 0 ? anchor - next : anchor;
  };
  return { x: position(start.x, start.w, w, horizontal, signedW), y: position(start.y, start.h, h, vertical, signedH), w, h };
}

export function align(boxes: Placement[], how: "left" | "hcenter" | "right" | "top" | "vcenter" | "bottom", within?: Box): { id: string; dx: number; dy: number }[] {
  const target = boxes.length === 1 ? within : union(boxes.map(({ box }) => box));
  if (!target) return [];
  const axis = how === "left" || how === "hcenter" || how === "right" ? "x" : "y";
  const index = how === "left" || how === "top" ? 0 : how === "right" || how === "bottom" ? 2 : 1;
  const at = lines(target, axis)[index];
  return boxes.map(({ id, box }) => offset(id, axis, at - lines(box, axis)[index]))
    .filter(({ dx, dy }) => dx !== 0 || dy !== 0);
}

function offset(id: string, axis: Axis, delta: number) {
  return { id, dx: axis === "x" ? delta : 0, dy: axis === "y" ? delta : 0 };
}

/** Space the boxes evenly between the two outer boxes. */
export function distribute(boxes: Placement[], axis: "h" | "v"): { id: string; dx: number; dy: number }[] {
  if (boxes.length < 3) return [];
  const key = axis === "h" ? "x" : "y";
  const size = axis === "h" ? "w" : "h";
  const ordered = [...boxes].sort((a, b) => a.box[key] - b.box[key] ||
    a.box[size] - b.box[size] || (a.id < b.id ? -1 : Number(a.id > b.id)));
  const first = ordered[0].box;
  const last = ordered[ordered.length - 1].box;
  const total = ordered.reduce((sum, { box }) => sum + box[size], 0);
  const gap = (last[key] + last[size] - first[key] - total) / (ordered.length - 1);
  let at = first[key] + first[size] + gap;
  return ordered.slice(1, -1).map(({ id, box }) => {
    const move = offset(id, key, at - box[key]);
    at += box[size] + gap;
    return move;
  });
}

export function handleAt(box: Box, x: number, y: number, size: number): Handle | null {
  const [l, cx, r] = lines(box, "x");
  const [t, cy, b] = lines(box, "y");
  const handles: [Handle, number, number][] = [
    ["nw", l, t], ["ne", r, t], ["se", r, b], ["sw", l, b],
    ["n", cx, t], ["e", r, cy], ["s", cx, b], ["w", l, cy],
  ];
  const at = handles.find(([, hx, hy]) => Math.abs(x - hx) <= size / 2 && Math.abs(y - hy) <= size / 2)?.[0];
  if (at) return at;
  // The edges resize along their whole length (as in Figma, where the side handles are hidden): a band of `size` across
  // each edge, on boxes big enough that the band still leaves room to grab the box itself.
  if (box.w < size * 2 || box.h < size * 2) return null;
  const h = size / 2;
  const inX = x > l && x < r;
  const inY = y > t && y < b;
  if (inX && Math.abs(y - t) <= h) return "n";
  if (inX && Math.abs(y - b) <= h) return "s";
  if (inY && Math.abs(x - l) <= h) return "w";
  if (inY && Math.abs(x - r) <= h) return "e";
  return null;
}

export function nudge(key: "ArrowLeft" | "ArrowRight" | "ArrowUp" | "ArrowDown", big: boolean): { dx: number; dy: number } {
  const step = big ? 10 : 1;
  return {
    dx: key === "ArrowLeft" ? -step : key === "ArrowRight" ? step : 0,
    dy: key === "ArrowUp" ? -step : key === "ArrowDown" ? step : 0,
  };
}

/** The scale a PNG render is drawn at: the longest side never passes `max` px and the whole picture stays within `maxPixels`. A bad `scale` means 1. */
export function renderScale(w: number, h: number, scale: number, max: number, maxPixels = 4096 * 4096): number {
  const longest = Math.max(w, h);
  if (!(longest > 0)) return 1;
  let s = scale > 0 && Number.isFinite(scale) ? scale : 1;
  if (max > 0 && Number.isFinite(max)) s = Math.min(s, max / longest);
  if (w * h > 0) s = Math.min(s, Math.sqrt(maxPixels / (w * h)));
  return s;
}
