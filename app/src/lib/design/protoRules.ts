// Prototype rules, pure: which frames a link may point at, editing a node's link list, the curve of an arrow between
// two boxes, which frame is under a point, stepping through a page's frames in Present.

import { absOf } from "./doc.ts";
import type { Box } from "./geometry.ts";
import type { DNode, Doc, Link, Page } from "./types.ts";

export const TRIGGERS: Link["trigger"][] = ["click", "hover", "drag"];
export const TRANSITIONS: Link["transition"][] = ["instant", "dissolve", "slide-left", "slide-right", "slide-up", "slide-down", "push-left", "push-right"];
export const EASINGS: NonNullable<Link["easing"]>[] = ["ease-out", "ease-in", "ease-in-out", "linear", "spring"];
export const TRANSITION_LABEL: Record<Link["transition"], string> = {
  instant: "Instant", dissolve: "Dissolve", "slide-left": "Slide left", "slide-right": "Slide right", "slide-up": "Slide up", "slide-down": "Slide down", "push-left": "Push left", "push-right": "Push right",
};

/** The page's top-level frames, in order (what a link may go to and what Present steps through). */
export const topFrames = (doc: Doc, page: Page | undefined): string[] => (page ? page.children.filter((id) => doc.nodes[id]?.type === "frame") : []);

/** The top-level frame a node lives in (itself when it is one), or null. */
export function frameOf(doc: Doc, id: string): string | null {
  let at: string | undefined = id;
  for (let k = 0; at && doc.nodes[at] && k < 10_000; k++) {
    const n: DNode = doc.nodes[at];
    if (doc.pages.some((p) => p.id === n.parent)) return n.type === "frame" ? at : null;
    at = n.parent;
  }
  return null;
}

export function newLink(to: string): Link {
  return { trigger: "click", to, transition: "dissolve", duration: 300, easing: "ease-out" };
}

/** The frame a fresh link on `nodeId` points at: the next top-level frame after its own, wrapping; null when it has nowhere to go. */
export function defaultDestination(doc: Doc, page: Page | undefined, nodeId: string): string | null {
  const frames = topFrames(doc, page);
  const own = frameOf(doc, nodeId);
  const others = frames.filter((f) => f !== own);
  if (!others.length) return null;
  const i = own ? frames.indexOf(own) : -1;
  return frames.slice(i + 1).find((f) => f !== own) ?? others[0];
}

export const addLink = (links: readonly Link[] | undefined, link: Link): Link[] => [...(links ?? []), link];
export const removeLink = (links: readonly Link[] | undefined, i: number): Link[] => (links ?? []).filter((_, k) => k !== i);
export function patchLink(links: readonly Link[] | undefined, i: number, patch: Partial<Link>): Link[] {
  return (links ?? []).map((l, k) => {
    if (k !== i) return l;
    const next = { ...l, ...patch };
    if (next.duration !== undefined) next.duration = Math.max(0, Math.min(10_000, Math.round(next.duration)));
    return next;
  });
}
/** The value for the `update` op: an empty list clears the field. */
export const linksValue = (links: Link[]): Link[] | null => (links.length ? links : null);

/** Links whose destination frame no longer exists (and isn't "back"). */
export const brokenLinks = (doc: Doc, links: readonly Link[]): number[] => links.flatMap((l, i) => (l.to === "back" || doc.nodes[l.to]?.type === "frame" ? [] : [i]));

/** A cubic from `a` (a node) to `b` (a frame), in whatever unit the boxes are in (screen px for drawing). */
export interface Curve {
  x1: number; y1: number; c1x: number; c1y: number; c2x: number; c2y: number; x2: number; y2: number;
}
export function linkCurve(a: Box, b: Box): Curve {
  const ay = a.y + a.h / 2;
  const by = b.y + b.h / 2;
  if (b.x >= a.x + a.w - 1) {
    const x1 = a.x + a.w, x2 = b.x, k = Math.max(40, (x2 - x1) / 2);
    return { x1, y1: ay, c1x: x1 + k, c1y: ay, c2x: x2 - k, c2y: by, x2, y2: by };
  }
  if (b.x + b.w <= a.x + 1) {
    const x1 = a.x, x2 = b.x + b.w, k = Math.max(40, (x1 - x2) / 2);
    return { x1, y1: ay, c1x: x1 - k, c1y: ay, c2x: x2 + k, c2y: by, x2, y2: by };
  }
  // Overlapping columns: leave by the right edge and come back to the destination's right edge in a C.
  const x1 = a.x + a.w, x2 = b.x + b.w, k = 48 + Math.abs(by - ay) / 4;
  return { x1, y1: ay, c1x: Math.max(x1, x2) + k, c1y: ay, c2x: Math.max(x1, x2) + k, c2y: by, x2, y2: by };
}
export const curvePath = (c: Curve) => `M${c.x1} ${c.y1} C${c.c1x} ${c.c1y} ${c.c2x} ${c.c2y} ${c.x2} ${c.y2}`;

/** The top-most top-level frame under a page point (skipping `exclude`). */
export function frameAtPoint(doc: Doc, page: Page | undefined, x: number, y: number, exclude?: string | null): string | null {
  const frames = topFrames(doc, page);
  for (let i = frames.length - 1; i >= 0; i--) {
    const id = frames[i];
    const n = doc.nodes[id];
    if (id === exclude || !n || n.visible === false) continue;
    const o = absOf(doc, id);
    if (x >= o.x && x <= o.x + n.w && y >= o.y && y <= o.y + n.h) return id;
  }
  return null;
}

/** The next / previous frame in the page's order (clamped at the ends); null when `frames` is empty. */
export function stepFrame(frames: string[], current: string | null, dir: 1 | -1): string | null {
  if (!frames.length) return null;
  const i = current ? frames.indexOf(current) : -1;
  if (i < 0) return frames[0];
  return frames[Math.max(0, Math.min(frames.length - 1, i + dir))];
}

/** Fit a frame of w × h into an area, never above `max` scale (device pixels are for the render, not the layout). */
export function fitScale(w: number, h: number, area: { w: number; h: number }, max = 4): number {
  if (!(w > 0) || !(h > 0) || !(area.w > 0) || !(area.h > 0)) return 1;
  return Math.min(max, area.w / w, area.h / h);
}

/** Hotspot stacking: bigger boxes first so smaller ones sit on top and stay reachable. */
export const byAreaDesc = <T extends { box: Box }>(list: T[]): T[] => [...list].sort((a, b) => b.box.w * b.box.h - a.box.w * a.box.h);

export const DRAG_PX = 24;
export const isDrag = (dx: number, dy: number) => Math.hypot(dx, dy) >= DRAG_PX;
