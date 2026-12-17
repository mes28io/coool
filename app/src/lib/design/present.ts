import { absOf, subtree } from "./doc.ts";
import type { Box } from "./geometry.ts";
import type { Doc, Link, Page, Transition } from "./types.ts";

export function linksAt(doc: Doc, frameId: string): { id: string; box: Box; links: Link[] }[] {
  const frame = doc.nodes[frameId];
  if (frame?.type !== "frame") return [];
  const origin = absOf(doc, frameId);
  return subtree(doc, frameId).flatMap((id) => {
    const { w, h, links } = doc.nodes[id];
    if (!links?.length) return [];
    const { x, y } = absOf(doc, id);
    return [{ id, box: { x: x - origin.x, y: y - origin.y, w, h }, links }];
  });
}

export function startFrame(doc: Doc, page: Page): string | null {
  const isFrame = (id: string) => doc.nodes[id]?.type === "frame";
  if (page.start && page.children.includes(page.start) && isFrame(page.start)) return page.start;
  return page.children.find(isFrame) ?? null;
}

export function follow(history: readonly string[], link: Link): string[] {
  if (link.to === "back") return history.slice(0, Math.max(1, history.length - 1));
  return [...history, link.to];
}

/** x is the displacement on the transition axis (vertical for slide-up and slide-down). */
export function transitionFrames(transition: Transition, progress: number, w: number) {
  const t = Math.max(0, Math.min(1, progress));
  const from = { x: 0, opacity: 1 }, to = { x: 0, opacity: 1 };
  if (transition === "instant") from.opacity = 0;
  else if (transition === "dissolve") {
    from.opacity = 1 - t;
    to.opacity = t;
  } else {
    const direction = transition.endsWith("left") || transition.endsWith("up") ? 1 : -1;
    to.x = direction * (1 - t) * w || 0;
    if (transition.startsWith("push")) from.x = -direction * t * w || 0;
  }
  return { from, to };
}

export function ease(name: Link["easing"], t: number): number {
  t = Math.max(0, Math.min(1, t));
  switch (name) {
    case "ease-out": return 1 - (1 - t) ** 3;
    case "ease-in": return t ** 3;
    case "ease-in-out": return t < 0.5 ? 4 * t ** 3 : 1 - 4 * (1 - t) ** 3;
    case "spring": return 1 - (1 - t) * Math.exp(-6 * t) * Math.cos(12 * t);
    default: return t;
  }
}

// ---------- the stage: each frame at its own size ----------

export interface StageRect {
  x: number;
  y: number;
  w: number;
  h: number;
  /** The scale of the frame (window px per design unit). */
  s: number;
  /** How far a 1:1 frame can scroll (0 when it fits). */
  maxX: number;
  maxY: number;
}

/**
 * Where a frame of size (fw × fh) sits in a window `win` that keeps `pad` at the sides and top and `bar` at the bottom.
 * Fit mode scales it to fit and never above 1x, so a frame smaller than the area shows at 1x, centred. 1:1 mode is
 * always 1x: centred when it fits an axis, else from the top-left of the area, moved by `scroll` (clamped).
 */
export function stageRect(fw: number, fh: number, win: { w: number; h: number }, pad: number, bar: number, oneToOne = false, scroll = { x: 0, y: 0 }): StageRect {
  const aw = Math.max(1, win.w - pad * 2);
  const ah = Math.max(1, win.h - pad - bar);
  const w0 = Math.max(1, fw || 1);
  const h0 = Math.max(1, fh || 1);
  const s = oneToOne ? 1 : Math.min(1, aw / w0, ah / h0);
  const w = w0 * s;
  const h = h0 * s;
  const maxX = Math.max(0, w - aw);
  const maxY = Math.max(0, h - ah);
  const sx = Math.max(0, Math.min(maxX, scroll.x));
  const sy = Math.max(0, Math.min(maxY, scroll.y));
  const x = maxX > 0 ? pad - sx : (win.w - w) / 2;
  const y = maxY > 0 ? pad - sy : pad + (ah - h) / 2;
  return { x, y, w, h, s, maxX, maxY };
}

/** A frame (fw × fh) while the stage moves from rect `a` to rect `b`: scale and centre blend, the frame keeps its own shape. */
export function morphStage(a: StageRect, b: StageRect, t: number, fw: number, fh: number): StageRect {
  const u = Math.max(0, Math.min(1, t));
  const mix = (p: number, q: number) => p + (q - p) * u;
  const s = mix(a.s, b.s);
  const w = fw * s;
  const h = fh * s;
  const cx = mix(a.x + a.w / 2, b.x + b.w / 2);
  const cy = mix(a.y + a.h / 2, b.y + b.h / 2);
  return { x: cx - w / 2, y: cy - h / 2, w, h, s, maxX: 0, maxY: 0 };
}

export const sizeLabel = (w: number, h: number) => `${Math.round(w)}x${Math.round(h)}`;
