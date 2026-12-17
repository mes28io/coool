import type { Box } from "./geometry.ts";
import type { Guide } from "./types.ts";

export interface MeasureLine { x1: number; y1: number; x2: number; y2: number; label: number }

const horizontal = (x1: number, x2: number, y: number): MeasureLine =>
  ({ x1, y1: y, x2, y2: y, label: x2 - x1 });
const vertical = (y1: number, y2: number, x: number): MeasureLine =>
  ({ x1: x, y1, x2: x, y2, label: y2 - y1 });

function contains(a: Box, b: Box) {
  return a.x <= b.x && a.y <= b.y && a.x + a.w >= b.x + b.w && a.y + a.h >= b.y + b.h;
}

/** For partial overlap, measure the extent of the intersection on both axes. */
export function measure(a: Box, b: Box): MeasureLine[] {
  if (contains(b, a)) [a, b] = [b, a];
  const ar = a.x + a.w, ab = a.y + a.h;
  const br = b.x + b.w, bb = b.y + b.h;
  if (contains(a, b)) {
    const cx = b.x + b.w / 2, cy = b.y + b.h / 2;
    return [horizontal(a.x, b.x, cy), horizontal(br, ar, cy), vertical(a.y, b.y, cx), vertical(bb, ab, cx)];
  }

  const left = Math.max(a.x, b.x), right = Math.min(ar, br);
  const top = Math.max(a.y, b.y), bottom = Math.min(ab, bb);
  const cx = (left + right) / 2, cy = (top + bottom) / 2;
  const lines: MeasureLine[] = [];
  if (right <= left) lines.push(horizontal(right, left, bottom < top ? bottom : cy));
  if (bottom <= top) {
    const lower = a.y > b.y ? a : b;
    const at = right < left ? (lower.x === left ? left : right) : cx;
    lines.push(vertical(bottom, top, at));
  }
  if (right > left && bottom > top) lines.push(horizontal(left, right, cy), vertical(top, bottom, cx));
  return lines;
}

export interface RulerTick { at: number; major: boolean; label?: string }

export function rulerTicks(start: number, end: number, zoom: number): RulerTick[] {
  const target = 60 / zoom;
  if (!(target > 0) || ![target, start, end].every(Number.isFinite) || start > end) return [];
  const power = Math.floor(Math.log10(target));
  const decade = 10 ** power;
  const factor = [1, 2, 5, 10].find((n) => n * decade >= target) ?? 10;
  const step = factor * decade / 5;
  const ticks: RulerTick[] = [];
  const first = Math.ceil(start / step - 1e-9), last = Math.floor(end / step + 1e-9);
  if (!Number.isSafeInteger(first) || !Number.isSafeInteger(last)) return ticks;
  for (let i = first; i <= last; i++) {
    const at = Number((i * step).toPrecision(15));
    const major = i % 5 === 0;
    ticks.push({ at, major, ...(major ? { label: String(at) } : {}) });
  }
  return ticks;
}

export function guideHit(guides: readonly Guide[], axis: Guide["axis"], value: number, tol: number): Guide | null {
  let best: Guide | null = null;
  for (const guide of guides) {
    const distance = Math.abs(guide.at - value);
    if (guide.axis === axis && distance <= tol && (!best || distance < Math.abs(best.at - value))) best = guide;
  }
  return best;
}
