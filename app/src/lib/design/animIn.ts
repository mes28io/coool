// Layers an agent step touched animate in (APP_SPEC "Presence and comments"): created or changed layers fade in and
// rise 4 px over 180 ms, moved layers glide from their old place to the new one over 240 ms (cubic ease-out); with
// reduced motion nothing animates. Pure timing and planning here; the registry at the bottom holds what is running,
// the scene draws those layers live (bypassing the tile cache) with the override of `frameOverrides`.

import { worldCentre } from "./rotate.ts";
import type { Doc } from "./types.ts";

export const FADE_MS = 180;
export const RISE_PX = 4;
export const GLIDE_MS = 240;
/** More than this many layers in one step just appear (the step is a bulk change). */
export const MAX_ANIMS = 300;

export const easeOutCubic = (t: number) => 1 - (1 - Math.min(1, Math.max(0, t))) ** 3;

export interface Anim {
  id: string;
  kind: "in" | "glide";
  /** performance.now() at the start. */
  t0: number;
  /** The glide's offset at the start, page units: where it was minus where it is. */
  dx: number;
  dy: number;
}

/** What the scene does to a layer (and everything under it) this frame: opacity factor and a page offset. */
export interface Ov {
  alpha: number;
  dx: number;
  dy: number;
}

export const durationOf = (a: Anim) => (a.kind === "in" ? FADE_MS : GLIDE_MS);

/** The ids with no ancestor in the list. */
function outermost(doc: Doc, ids: string[]): string[] {
  const set = new Set(ids);
  return ids.filter((id) => {
    let at = doc.nodes[id]?.parent;
    for (let k = 0; at && k < 64; k++) {
      if (set.has(at)) return false;
      at = doc.nodes[at]?.parent;
    }
    return !!doc.nodes[id];
  });
}

/**
 * What to animate for a step that touched `ids`, from the document before and after: layers that are new or changed
 * fade in, layers whose place on the page changed glide from the old place. Only the outermost touched layers (what is
 * inside follows). Nothing under reduced motion, without a "before", or for a bulk change.
 */
export function planAnims(before: Doc | null | undefined, after: Doc, ids: string[], now: number, reduce: boolean): Anim[] {
  if (reduce || !before) return [];
  const roots = outermost(after, ids);
  if (roots.length > MAX_ANIMS) return [];
  const out: Anim[] = [];
  for (const id of roots) {
    const nb = before.nodes[id];
    const na = after.nodes[id];
    if (!na) continue;
    if (!nb) {
      out.push({ id, kind: "in", t0: now, dx: 0, dy: 0 });
      continue;
    }
    const a = worldCentre(before, id);
    const b = worldCentre(after, id);
    const dx = a.x - b.x;
    const dy = a.y - b.y;
    if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) out.push({ id, kind: "glide", t0: now, dx, dy });
    else if (nb !== na) out.push({ id, kind: "in", t0: now, dx: 0, dy: 0 });
  }
  return out;
}

/** The override of an animation at `now` (`zoom` turns the 4 screen px of rise into page units), or null once it is over. */
export function overrideAt(a: Anim, now: number, zoom: number): Ov | null {
  const age = now - a.t0;
  if (age >= durationOf(a)) return null;
  const e = easeOutCubic(age / durationOf(a));
  if (a.kind === "in") return { alpha: e, dx: 0, dy: (RISE_PX / Math.max(zoom, 1e-6)) * (1 - e) };
  return { alpha: 1, dx: a.dx * (1 - e), dy: a.dy * (1 - e) };
}

/** The running animations' overrides by layer id, and whether any is still going. */
export function frameOverrides(anims: Anim[], now: number, zoom: number): { map: Map<string, Ov>; live: boolean } {
  const map = new Map<string, Ov>();
  for (const a of anims) {
    const o = overrideAt(a, now, zoom);
    if (o) map.set(a.id, o);
  }
  return { map, live: map.size > 0 };
}

/** The same overrides for every layer under each animating one (`items` in paint order, parents first). */
export function expandToSubtrees(items: { id: string; depth: number }[], roots: Map<string, Ov>): Map<string, Ov> {
  const out = new Map<string, Ov>();
  let cur: Ov | null = null;
  let depth = -1;
  for (const it of items) {
    if (cur && it.depth > depth) {
      out.set(it.id, cur);
      continue;
    }
    cur = roots.get(it.id) ?? null;
    depth = it.depth;
    if (cur) out.set(it.id, cur);
  }
  return out;
}

// ---------- what is running ----------

declare global {
  interface Window {
    /** Animations started (layers), steps (batches) and layers animating now: for the self-test. */
    __designAnim?: { started: number; batches: number; active: number };
  }
}

const running = new Map<string, Anim[]>();
const listeners = new Set<(path: string) => void>();

/** Starts animations on a document (by path); the canvas hears of it and draws on. */
export function startAnims(path: string, list: Anim[]) {
  if (!list.length) return;
  running.set(path, [...(running.get(path) ?? []), ...list]);
  if (typeof window !== "undefined") {
    const c = (window.__designAnim ??= { started: 0, batches: 0, active: 0 });
    c.started += list.length;
    c.batches += 1;
  }
  listeners.forEach((f) => f(path));
}

/** The animations of a document that are not over at `now` (finished ones are dropped). */
export function liveAnims(path: string, now: number): Anim[] {
  const list = running.get(path);
  if (!list) return [];
  const keep = list.filter((a) => now - a.t0 < durationOf(a));
  if (keep.length !== list.length) {
    if (keep.length) running.set(path, keep);
    else running.delete(path);
  }
  if (typeof window !== "undefined" && window.__designAnim) window.__designAnim.active = keep.length;
  return keep;
}

export function onAnims(f: (path: string) => void) {
  listeners.add(f);
  return () => void listeners.delete(f);
}
