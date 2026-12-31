// A project's mark: a small creature made of the same rounded cells as the live wall (WallBackdrop.tsx), so a project
// is known by its shape and colour before its name is read. Its eyes say how its chat is doing: awake and looking
// around while it works, wide open when it needs you, open while it waits, closed when it has ended. Pure rules here
// (unit-tested); components/CellMark.tsx draws it.

/** Bodies on a 5 x 5 grid, drawn by hand (random patterns come out as noise). `o`: the eyes, always two. */
const BODIES = [
  // round
  [".###.", "#####", "#o#o#", "#####", ".###."],
  // cat
  ["#...#", "#####", "#o#o#", "#####", ".#.#."],
  // ghost
  [".###.", "#####", "#o#o#", "#####", "#.#.#"],
  // robot
  ["..#..", "#####", "#o#o#", "#####", ".#.#."],
  // crab
  ["#...#", ".###.", "#o#o#", "#####", "#...#"],
  // sprout
  [".#.#.", "..#..", "#####", "#o#o#", ".###."],
  // jelly
  [".###.", "#####", "#o#o#", ".###.", "#.#.#"],
  // fox
  ["#...#", "##.##", "#o#o#", "#####", ".###."],
  // onion
  ["..#..", ".###.", "#####", "#o#o#", "#####"],
  // frog
  ["##.##", "#o#o#", "#####", "#####", ".#.#."],
  // squid
  ["..#..", ".###.", "#o#o#", "#####", "#.#.#"],
  // bear
  ["##.##", "#####", "#o#o#", "#####", ".###."],
] as const;

export const BODY_COUNT = BODIES.length;
export const GRID = 5;

/** The hues marks use: even steps around the wheel at one lightness, without the needs-you yellow and the error red,
 *  which mean something else. */
export const HUES = [262, 300, 338, 48, 128, 158, 186, 222] as const;

/** FNV-1a: the same path always gives the same number. */
function hash(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193) >>> 0;
  // The low bits of FNV-1a follow the last characters; mixing spreads neighbouring folder names apart.
  h ^= h >>> 15;
  h = Math.imul(h, 0x2c1b3c6d) >>> 0;
  return (h ^ (h >>> 12)) >>> 0;
}

export type Mark = { body: number; hue: number };
export function markOf(path: string): Mark {
  const h = hash(path.replace(/\/+$/, ""));
  return { body: h % BODIES.length, hue: HUES[Math.floor(h / BODIES.length) % HUES.length] };
}

const filled = (b: readonly string[], x: number, y: number) => (b[y]?.[x] ?? ".") !== ".";

/**
 * The body as one path: every cell a unit square, a corner rounded only where the silhouette turns outward, and a
 * small fillet where it turns inward, so the cells melt into one shape instead of reading as a grid.
 */
export function bodyPath(body: number, r = 0.42, f = 0.2): string {
  const b = BODIES[body % BODIES.length];
  let d = "";
  for (let y = 0; y < GRID; y++)
    for (let x = 0; x < GRID; x++) {
      const up = filled(b, x, y - 1);
      const dn = filled(b, x, y + 1);
      const lf = filled(b, x - 1, y);
      const rt = filled(b, x + 1, y);
      if (filled(b, x, y)) {
        const tl = !up && !lf ? r : 0;
        const tr = !up && !rt ? r : 0;
        const br = !dn && !rt ? r : 0;
        const bl = !dn && !lf ? r : 0;
        const c = (rad: number, ex: number, ey: number) => (rad ? `a${rad} ${rad} 0 0 1 ${ex} ${ey}` : "");
        d += `M${x + tl} ${y}H${x + 1 - tr}${c(tr, tr, tr)}V${y + 1 - br}${c(br, -br, br)}H${x + bl}${c(bl, -bl, -bl)}V${y + tl}${c(tl, tl, -tl)}Z`;
      } else {
        // An empty cell inside a bend (both neighbours and the cell between them filled) gets its inner corner filled by a small curve.
        if (up && lf && filled(b, x - 1, y - 1)) d += `M${x} ${y}h${f}a${f} ${f} 0 0 0 ${-f} ${f}Z`;
        if (up && rt && filled(b, x + 1, y - 1)) d += `M${x + 1} ${y}v${f}a${f} ${f} 0 0 0 ${-f} ${-f}Z`;
        if (dn && rt && filled(b, x + 1, y + 1)) d += `M${x + 1} ${y + 1}h${-f}a${f} ${f} 0 0 0 ${f} ${-f}Z`;
        if (dn && lf && filled(b, x - 1, y + 1)) d += `M${x} ${y + 1}v${-f}a${f} ${f} 0 0 0 ${f} ${f}Z`;
      }
    }
  return d;
}

/** The centres of the two eyes. */
export function eyesOf(body: number): [number, number][] {
  const out: [number, number][] = [];
  BODIES[body % BODIES.length].forEach((row, y) => [...row].forEach((c, x) => c === "o" && out.push([x + 0.5, y + 0.5])));
  return out;
}
