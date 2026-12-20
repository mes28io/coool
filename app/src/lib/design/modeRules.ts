// Design mode's small rules (pure, so node can test them): which chat the mode works on, and where the floating chat
// may sit.

export interface LeafChat {
  id: string;
  chat: number | null;
}

/** The pane Design mode works on: the focused one when it has a chat, else the first pane of the tab that has one, else none. */
export function designLeaf(leaves: LeafChat[], focus: string): { leaf: string; chat: number } | null {
  const own = leaves.find((l) => l.id === focus);
  if (own && own.chat !== null) return { leaf: own.id, chat: own.chat };
  const other = leaves.find((l) => l.chat !== null);
  return other && other.chat !== null ? { leaf: other.id, chat: other.chat } : null;
}

export interface Size {
  w: number;
  h: number;
}
/** A position of the floating card inside the canvas: its top-left, in canvas pixels. */
export interface Pos {
  x: number;
  y: number;
}
export const FLOAT_MARGIN = 12;

/** Keeps the card (its box `card`) fully inside the canvas with a margin; a canvas smaller than the card pins it to the margin. */
export function clampFloat(p: Pos, card: Size, canvas: Size, margin = FLOAT_MARGIN): Pos {
  const maxX = Math.max(margin, canvas.w - card.w - margin);
  const maxY = Math.max(margin, canvas.h - card.h - margin);
  return { x: Math.round(Math.min(maxX, Math.max(margin, p.x))), y: Math.round(Math.min(maxY, Math.max(margin, p.y))) };
}

/** The collapsed chat: a 36 px pill, 16 px above the canvas bottom, centred. */
export const PILL_H = 36;
export const PILL_GAP = 16;

/** The pill's stable home: bottom centre, `PILL_GAP` above the canvas bottom; never outside the canvas. */
export function homeFloat(card: Size, canvas: Size, gap = PILL_GAP): Pos {
  return clampFloat({ x: (canvas.w - card.w) / 2, y: canvas.h - card.h - gap }, card, canvas, Math.min(FLOAT_MARGIN, gap));
}

/** A saved position read before the canvas is measured: keeps at least a 48 x 36 grab inside the window, so one saved in a larger window is never off-screen. */
export function clampSaved(p: Pos, win: Size): Pos {
  return clampFloat(p, { w: 48, h: PILL_H }, win);
}

/**
 * Where the card sits until the person drags it: bottom centre, unless that covers `avoid` (the selection on screen);
 * then the first of bottom left, bottom right, top centre that doesn't, else the one that covers least of it. `stay`
 * (where it sits now) wins while it is clear, and with no selection it stays put too.
 */
export function defaultFloat(card: Size, canvas: Size, margin = FLOAT_MARGIN, avoid?: { x: number; y: number; w: number; h: number } | null, stay?: Pos | null): Pos {
  const bottom = canvas.h - card.h - margin * 1.5;
  const centre = clampFloat({ x: (canvas.w - card.w) / 2, y: bottom }, card, canvas, margin);
  if (!avoid || !(avoid.w > 0) || !(avoid.h > 0)) return stay ? clampFloat(stay, card, canvas, margin) : centre;
  const hits = (p: Pos) => p.x < avoid.x + avoid.w + 8 && p.x + card.w > avoid.x - 8 && p.y < avoid.y + avoid.h + 8 && p.y + card.h > avoid.y - 8;
  // Where it already sits, while that stays clear: a new selection doesn't make it jump.
  if (stay) {
    const s = clampFloat(stay, card, canvas, margin);
    if (!hits(s)) return s;
  }
  const spots = [centre, { x: margin, y: bottom }, { x: canvas.w - card.w - margin, y: bottom }, { x: (canvas.w - card.w) / 2, y: margin * 1.5 }].map((p) => clampFloat(p, card, canvas, margin));
  const free = spots.find((p) => !hits(p));
  if (free) return free;
  const cover = (p: Pos) => Math.max(0, Math.min(p.x + card.w, avoid.x + avoid.w) - Math.max(p.x, avoid.x)) * Math.max(0, Math.min(p.y + card.h, avoid.y + avoid.h) - Math.max(p.y, avoid.y));
  return spots.reduce((best, p) => (cover(p) < cover(best) - 1 ? p : best), centre);
}

/** The left rail's width, within 200..360. */
export const RAIL_MIN = 200;
export const RAIL_MAX = 360;
export const RAIL_DEFAULT = 240;
export const clampRail = (w: number) => (Number.isFinite(w) ? Math.round(Math.min(RAIL_MAX, Math.max(RAIL_MIN, w))) : RAIL_DEFAULT);

/** The next free page id and name: `page-3` / `Page 3`. */
export function nextPage(pages: { id: string; name: string }[]): { id: string; name: string } {
  let n = pages.length + 1;
  while (pages.some((p) => p.id === `page-${n}`)) n++;
  return { id: `page-${n}`, name: `Page ${n}` };
}
