// The live wall behind a chat (components/WallBackdrop.tsx): a grid of small rounded cells, and ribbons of colour
// that drift across it while the chat's agent works. Pure rules here, unit-tested: the grid, the drifting field
// whose near-zero band is the ribbons, and what a cell shows.

/** A stable pseudo-random number in [0, 1) from a number. */
export const hash = (n: number): number => {
  const x = Math.sin(n * 127.1 + 311.7) * 43758.5453;
  return x - Math.floor(x);
};

export interface Cell {
  x: number;
  y: number;
  w: number;
  id: number;
  /** One of the few cells that show faintly when no ribbon is on them. */
  ghost: boolean;
  /** 0..1, eased toward 1 while a ribbon is on the cell. */
  a: number;
  on: boolean;
  col: number;
  /** When (in field time) the cell picks its next colour. */
  next: number;
}

export const CELL_H = 16;
export const CELL_GAP = 5;
const WIDTHS = [1, 1.7, 2.4, 3.1];

/** The cells of a `w` × `h` area: rows of cells of a few widths, each row starting a little differently. */
export function layoutCells(w: number, h: number, pad = 12): Cell[] {
  const cells: Cell[] = [];
  if (w < pad * 2 + CELL_H || h < CELL_H) return cells;
  for (let row = 0, y = pad; y + CELL_H <= h - pad; row++, y += CELL_H + CELL_GAP) {
    let x = pad + Math.floor(hash(row * 5.1) * 14);
    for (let i = 0; x < w - pad - CELL_H; i++) {
      const id = row * 997 + i;
      const k = hash(id * 1.7);
      const cw = Math.round(CELL_H * WIDTHS[k < 0.34 ? 0 : k < 0.6 ? 1 : k < 0.85 ? 2 : 3]);
      if (x + cw <= w - pad) cells.push({ x, y, w: cw, id, ghost: hash(id * 9.3) < 0.13, a: 0, on: false, col: 0, next: 0 });
      x += cw + CELL_GAP;
    }
  }
  return cells;
}

/** The field at a point (px) and time (s): smooth, drifting, about -2.8..2.8. Ribbons are where it is near zero,
 *  so they bend, split and close into loops as it moves. */
export function field(x: number, y: number, t: number, scale = 300): number {
  const px = x / scale;
  const py = y / scale;
  const qx = px + 0.55 * Math.sin(py * 1.15 + t * 0.11) + 0.25 * Math.sin(py * 2.3 - t * 0.07);
  const qy = py + 0.55 * Math.sin(px * 0.95 - t * 0.09) + 0.25 * Math.sin(px * 2.1 + t * 0.05);
  return Math.sin(qx * 1.25 + t * 0.16) + Math.sin(qy * 1.45 - t * 0.12) + 0.8 * Math.sin((qx + qy) * 0.8 + t * 0.07);
}

/** Whether a ribbon of half-width `width` (0: none, 0.42: full) is on the cell. A few cells never light, so a
 *  ribbon has holes like a wall of chips, not a solid band. */
export function lit(c: Cell, t: number, width: number): boolean {
  return width > 0.01 && Math.abs(field(c.x + c.w / 2, c.y + CELL_H / 2, t)) < width && hash(c.id * 3.7) > 0.05;
}

/** The ribbons' colours: two each of the three that carry it, one each of the accents. */
export const PALETTE = ["#a020f0", "#a020f0", "#2fbf55", "#2fbf55", "#f5b301", "#f5b301", "#28c7c0", "#e8173a"];

/** Advances the cells by `dt` seconds to field time `t`: which are lit, their fade and their colour. Returns
 *  whether anything is still visible (so the loop can stop when the wall has faded out). */
export function step(cells: Cell[], t: number, dt: number, width: number): boolean {
  let any = false;
  for (const c of cells) {
    const inside = lit(c, t, width);
    if (inside && !c.on) c.next = 0;
    c.on = inside;
    if (inside && t >= c.next) {
      c.col = Math.floor(hash(c.id + t * 13.37) * PALETTE.length);
      c.next = t + 0.4 + hash(c.id + t) * 1.8;
    }
    c.a += ((inside ? 1 : 0) - c.a) * Math.min(1, dt * (inside ? 9 : 5));
    if (c.a < 0.004) c.a = 0;
    if (c.a > 0) any = true;
  }
  return any;
}
