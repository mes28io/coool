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

/**
 * A sub-agent's creature: its own body from its own id, in its parent's hue, one of three shades so siblings with the
 * same body still differ. The same id gives the same creature everywhere (chat, Jobs, sidebar).
 */
export type KidMark = Mark & { shade: -1 | 0 | 1 };
export function kidOf(parent: string, id: string): KidMark {
  const h = hash(`kid:${id}`);
  return { body: h % BODIES.length, hue: markOf(parent).hue, shade: ((Math.floor(h / BODIES.length) % 3) - 1) as -1 | 0 | 1 };
}

/** Each creature's own pace (0.88 to 1.12) and where its blinking starts, so several at work never move in step. */
export function paceOf(seed: string): { pace: number; blink: number } {
  const h = hash(`pace:${seed}`);
  return { pace: 0.88 + (h % 25) / 100, blink: -((h >>> 8) % 52) / 10 };
}

/** How long after an agent ended its creature may still hop: long enough for the card to move to its finished place. */
export const HOP_MS = 900;
const SEEN_MAX = 400;
type Seen = Map<string, { mood: string; ended: number }>;
/**
 * Whether a sub-agent's creature hops now: only when it was seen at work and has just finished well. One memory for
 * all its places, so they hop together, and opening an old chat makes nothing hop.
 */
export function justDone(seen: Seen, id: string, mood: string, now: number): boolean {
  // Only what the hop depends on: a sidebar row that already sleeps must not cancel its Jobs card's hop.
  if (mood !== "working" && mood !== "done" && mood !== "failed") return false;
  const was = seen.get(id);
  if (was?.mood !== mood) {
    seen.delete(id);
    seen.set(id, { mood, ended: was?.mood === "working" && mood === "done" ? now : 0 });
    if (seen.size > SEEN_MAX) seen.delete(seen.keys().next().value!);
  }
  return mood === "done" && now - seen.get(id)!.ended < HOP_MS;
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

/** The centres of the two eyes. They sit lower where the body has a gap above them, so looking up stays on the body. */
export function eyesOf(body: number): [number, number][] {
  const b = BODIES[body % BODIES.length];
  const out: [number, number][] = [];
  b.forEach((row, y) => [...row].forEach((c, x) => c === "o" && out.push([x + 0.5, y + 0.5 + (b[y - 1]?.includes(".") ? 0.38 : 0.06)])));
  return out;
}
