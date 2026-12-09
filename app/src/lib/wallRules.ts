// The live wall behind a chat (components/WallBackdrop.tsx): a grid of small rounded cells, and ribbons of colour
// that drift across it while the chat's agent works. Pure rules here, unit-tested: the grid, the drifting field
// whose near-zero band is the ribbons, what a cell shows (the chat's real tool calls), and which cells are clear of the text.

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
  /** 0..1, rolled anew every second or two while lit: which of the chat's recent doings the cell shows. */
  pick: number;
  /** When (in field time) the cell picks its next colour. */
  next: number;
}

export const CELL_H = 16;
export const CELL_GAP = 5;
const WIDTHS = [1, 1.7, 2.4, 3.1, 4.2];

/** The cells of a `w` × `h` area: rows of cells of a few widths, each row starting a little differently. */
export function layoutCells(w: number, h: number, pad = 12): Cell[] {
  const cells: Cell[] = [];
  if (w < pad * 2 + CELL_H || h < CELL_H) return cells;
  for (let row = 0, y = pad; y + CELL_H <= h - pad; row++, y += CELL_H + CELL_GAP) {
    let x = pad + Math.floor(hash(row * 5.1) * 14);
    for (let i = 0; x < w - pad - CELL_H; i++) {
      const id = row * 997 + i;
      const k = hash(id * 1.7);
      const cw = Math.round(CELL_H * WIDTHS[k < 0.3 ? 0 : k < 0.52 ? 1 : k < 0.72 ? 2 : k < 0.88 ? 3 : 4]);
      if (x + cw <= w - pad) cells.push({ x, y, w: cw, id, ghost: hash(id * 9.3) < 0.13, a: 0, on: false, pick: 0, next: 0 });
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

/** What a cell can show: a short word for something the agent did, and that word's colour. */
export interface Chip {
  col: string;
  label: string;
}

/** The ribbons' colours. A thing keeps its colour (`colourOf`), so the mix on the wall is the mix of what the
 *  agent is touching; red is kept for what failed. */
export const PALETTE = ["#a020f0", "#2fbf55", "#f5b301", "#28c7c0", "#3b82f6"];
export const FAILED = "#e8173a";

/** A tool call of the chat, as much as the wall needs. */
export interface WallTool {
  name: string;
  input: unknown;
  ok: boolean | null;
  stopped?: boolean;
  agent?: boolean;
  ts: number;
}

const RUNS = /^(bash|shell|exec|exec_command|local_shell)$/i;

/** The colour of a word on the wall: always the same for the same word. */
export function colourOf(label: string): string {
  let n = 0;
  for (let i = 0; i < label.length; i++) n = (n * 31 + label.charCodeAt(i)) >>> 0;
  return PALETTE[n % PALETTE.length];
}

const short = (s: string, n = 9) => (s.length > n ? s.slice(0, n - 1) + "…" : s);

/** The words for a tool call: its name (an MCP tool's last part), and what it touched when that is short and
 *  safe to show: a file's name, a command's first word. Never arguments or contents. */
export function wordsOf(t: WallTool): string[] {
  const name = t.name.startsWith("mcp__") ? t.name.split("__").pop() || t.name : t.name;
  const out = [short(name)];
  const input = (t.input && typeof t.input === "object" ? t.input : {}) as Record<string, unknown>;
  const path = [input.file_path, input.path, input.notebook_path].find((v) => typeof v === "string") as string | undefined;
  if (path) {
    const base = path.split("/").filter(Boolean).pop();
    if (base) out.push(short(base));
  }
  if (typeof input.command === "string" && RUNS.test(t.name)) {
    const first = /^\s*(?:cd\s+\S+\s*&&\s*)?([A-Za-z0-9_.-]+)/.exec(input.command)?.[1];
    if (first) out.push(short(first));
  }
  return out;
}

/** The chips of a chat's latest tool calls (the last `keep`), newest counted twice so the wall leans to now.
 *  A failed call's chips are red. No tool calls yet: one unlabelled chip (the agent is thinking). */
export function chipsOf(tools: WallTool[], keep = 14): Chip[] {
  const last = tools.slice(-keep);
  const chips: Chip[] = [];
  last.forEach((t, i) => {
    const failed = t.ok === false && !t.stopped;
    const times = i >= last.length - 4 ? 2 : 1;
    for (let k = 0; k < times; k++) for (const label of wordsOf(t)) chips.push({ col: failed ? FAILED : colourOf(label), label });
  });
  return chips.length ? chips : [{ col: PALETTE[0], label: "" }];
}

/** How wide the ribbons are (the field's half-width) for `n` tool calls in the last half minute: a quiet agent
 *  (thinking, one long command) has thin ribbons, a busy one thick. */
export const widthFor = (n: number): number => 0.32 + Math.min(0.14, n * 0.014);

/** Where the chat's text is, in the wall's own coordinates: the column's edges and the bottom of the last line. */
export interface TextBox {
  left: number;
  right: number;
  bottom: number;
}

/** Whether a cell (its box) is clear of the chat's text: under the last line, or beside the column. Only such
 *  cells carry a word; behind the text a cell is colour alone. */
export function free(x: number, y: number, w: number, box: TextBox | null): boolean {
  if (!box) return false;
  return y > box.bottom + 6 || x + w < box.left - 6 || x > box.right + 6;
}

/** Advances the cells by `dt` seconds to field time `t`: which are lit, their fade and their pick. Returns
 *  whether anything is still visible (so the loop can stop when the wall has faded out). */
export function step(cells: Cell[], t: number, dt: number, width: number): boolean {
  let any = false;
  for (const c of cells) {
    const inside = lit(c, t, width);
    if (inside && !c.on) c.next = 0;
    c.on = inside;
    if (inside && t >= c.next) {
      c.pick = hash(c.id + t * 13.37);
      c.next = t + 0.5 + hash(c.id + t) * 2.2;
    }
    c.a += ((inside ? 1 : 0) - c.a) * Math.min(1, dt * (inside ? 9 : 5));
    if (c.a < 0.004) c.a = 0;
    if (c.a > 0) any = true;
  }
  return any;
}
