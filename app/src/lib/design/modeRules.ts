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

/** Where the card sits until the person drags it: bottom centre. */
export function defaultFloat(card: Size, canvas: Size, margin = FLOAT_MARGIN): Pos {
  return clampFloat({ x: (canvas.w - card.w) / 2, y: canvas.h - card.h - margin * 1.5 }, card, canvas, margin);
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
