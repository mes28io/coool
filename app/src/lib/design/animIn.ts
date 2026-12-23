// Layers an agent step touched animate in (APP_SPEC "Presence and comments"): created or changed layers fade in and
// rise 4 px over 180 ms, moved layers glide from their old place to the new one over 240 ms (cubic ease-out); with
// reduced motion nothing animates. A step's new layers land one after another (planReveal), so the person sees the
// design being built. Pure timing and planning here; the registry at the bottom holds what is running,
// the scene draws those layers live (bypassing the tile cache) with the override of `frameOverrides`.

import { absOf } from "./doc.ts";
import { isRotated, worldCentre } from "./rotate.ts";
import type { DNode, Doc } from "./types.ts";

export const FADE_MS = 180;
export const RISE_PX = 4;
export const GLIDE_MS = 240;
/** More than this many layers in one step just appear (the step is a bulk change). */
export const MAX_ANIMS = 300;
/** Between one new layer and the next; a big step shortens it so the whole step stays within the spread. */
export const STEP_MS = 70;
export const SPREAD_MS = 1600;
/** For a step the person already watched being drafted: a quick landing, not a second show. */
export const QUICK_SPREAD_MS = 450;
/** Places the agent's cursor visits in one step. */
export const MAX_STOPS = 12;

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

/** Changed in itself: a container whose layers changed, and that grew or shrank with them, stays as it is, or every
 *  small step would flash the whole screen being built. */
function restyled(a: DNode, b: DNode): boolean {
  if (a === b) return false;
  const own = (n: DNode) => JSON.stringify({ ...n, children: 0, ...(n.children?.length ? { w: 0, h: 0 } : {}) });
  return own(a) !== own(b);
}

/** Where a layer is in both documents, to tell how far it moved: its centre, or its corner when it also changed size. */
function places(before: Doc, after: Doc, id: string) {
  const [b, a] = [before.nodes[id], after.nodes[id]];
  const sized = (a.w !== b.w || a.h !== b.h) && !isRotated(before, id) && !isRotated(after, id);
  const at = sized ? absOf : worldCentre;
  return [at(before, id), at(after, id)];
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
    const [a, b] = places(before, after, id);
    const dx = a.x - b.x;
    const dy = a.y - b.y;
    if (Math.abs(dx) > 0.5 || Math.abs(dy) > 0.5) out.push({ id, kind: "glide", t0: now, dx, dy });
    else if (restyled(nb, na)) out.push({ id, kind: "in", t0: now, dx: 0, dy: 0 });
  }
  return out;
}

export interface Reveal {
  anims: Anim[];
  /** The route of the agent's cursor: layers in the order they show, with when. */
  stops: { id: string; at: number }[];
}

/** The ids of `set` as the page paints them: parents before their children, siblings bottom first. */
function inPaintOrder(doc: Doc, set: Set<string>): string[] {
  const out: string[] = [];
  const stack = doc.pages.flatMap((p) => p.children).reverse();
  while (stack.length && out.length < set.size) {
    const id = stack.pop()!;
    if (set.has(id)) out.push(id);
    const kids = doc.nodes[id]?.children;
    if (kids) for (let i = kids.length - 1; i >= 0; i--) stack.push(kids[i]);
  }
  return out;
}

/**
 * A step played out layer by layer: every new layer fades in after the one painted before it (`quick` for a step
 * already seen as a draft), what changed or moved does so at once (planAnims). `stops` is where the cursor goes.
 */
export function planReveal(before: Doc | null | undefined, after: Doc, ids: string[], now: number, reduce: boolean, quick: boolean): Reveal {
  const known = [...new Set(ids)].filter((id) => !!after.nodes[id]);
  const rest = known.length ? [{ id: known[known.length - 1], at: now }] : [];
  if (reduce || !before) return { anims: [], stops: rest };
  const anims = planAnims(before, after, known, now, false).filter((a) => !!before.nodes[a.id]);
  let born = inPaintOrder(after, new Set(known.filter((id) => !before.nodes[id])));
  // Too many to stagger one by one: the outermost ones carry what is inside them.
  if (born.length > MAX_ANIMS) born = outermost(after, born);
  if (born.length > MAX_ANIMS) born = [];
  const step = born.length > 1 ? Math.min(STEP_MS, (quick ? QUICK_SPREAD_MS : SPREAD_MS) / (born.length - 1)) : 0;
  born.forEach((id, i) => anims.push({ id, kind: "in", t0: now + i * step, dx: 0, dy: 0 }));
  // One stop per moment (what changed shares `now` with the first new layer, which wins).
  const times = new Map(anims.map((a) => [a.t0, a.id]));
  let stops = [...times].map(([at, id]) => ({ id, at }));
  if (stops.length > MAX_STOPS) stops = Array.from({ length: MAX_STOPS }, (_, i) => stops[Math.round((i * (stops.length - 1)) / (MAX_STOPS - 1))]);
  return { anims, stops: stops.length ? stops : rest };
}

/**
 * The override of an animation at `now` (`zoom` turns the 4 screen px of rise into page units), or null once it is
 * over. Before its start (a layer waiting its turn) it is the first frame: a new layer is not shown yet.
 */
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

/**
 * The same overrides for every layer under each animating one (`items` in paint order, parents first). A layer with
 * its own inside an animating one has both: opacities multiply (so it stays hidden while its parent is), offsets add.
 */
export function expandToSubtrees(items: { id: string; depth: number }[], roots: Map<string, Ov>): Map<string, Ov> {
  const out = new Map<string, Ov>();
  const above: { depth: number; ov: Ov }[] = [];
  for (const it of items) {
    while (above.length && above[above.length - 1].depth >= it.depth) above.pop();
    const up = above[above.length - 1]?.ov;
    const own = roots.get(it.id);
    const ov = up && own ? { alpha: up.alpha * own.alpha, dx: up.dx + own.dx, dy: up.dy + own.dy } : (own ?? up);
    if (!ov) continue;
    out.set(it.id, ov);
    if (own) above.push({ depth: it.depth, ov });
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
  // A layer's newer animation replaces its older one, which would otherwise take over again once the newer ends.
  const again = new Set(list.map((a) => a.id));
  running.set(path, [...(running.get(path) ?? []).filter((a) => !again.has(a.id)), ...list]);
  if (typeof window !== "undefined") {
    const c = (window.__designAnim ??= { started: 0, batches: 0, active: 0 });
    c.started += list.length;
    c.batches += 1;
  }
  listeners.forEach((f) => f(path));
}

/** The animations of a document that are not over at `now`, those still to start included (finished ones are dropped). */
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

/** The layers of a document that wait their turn to show (a click goes through them), without what is inside them. */
export function waitingIds(path: string, now: number): Set<string> {
  return new Set((running.get(path) ?? []).filter((a) => a.kind === "in" && a.t0 > now).map((a) => a.id));
}

export function onAnims(f: (path: string) => void) {
  listeners.add(f);
  return () => void listeners.delete(f);
}
