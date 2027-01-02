// A project's mark: a round two-colour picture of a small creature, so a project is known by its shape and colours
// before its name is read. A big plain body looks into the circle from below, often tilted; its eyes say how its chat is
// doing. Pure rules here (unit-tested); components/CellMark.tsx draws it.

/** Everything is drawn in a 5 x 5 square (y down); the circle around it has its centre at 2.5 and a radius of 2.75. */
export const GRID = 5;

/** Bodies go on far below the circle, so none shows its end when it jumps. */
const DEEP = 10;
const dome = (x: number, y: number, rx: number, ry: number) => `M${x - rx} ${y}a${rx} ${ry} 0 0 1 ${2 * rx} 0V${DEEP}H${x - rx}Z`;
const ball = (x: number, y: number, r: number) => `M${x - r} ${y}a${r} ${r} 0 1 1 ${2 * r} 0a${r} ${r} 0 1 1 ${-2 * r} 0Z`;
const block = (x: number, y: number, w: number, r: number) => `M${x} ${y + r}a${r} ${r} 0 0 1 ${r} ${-r}h${w - 2 * r}a${r} ${r} 0 0 1 ${r} ${r}V${DEEP}H${x}Z`;

/** Spikes round a head, like a small sun. */
function crown(x: number, y: number, out: number, inner: number, n: number): string {
  let d = `M${x - inner} ${DEEP}`;
  for (let i = 0; i <= 2 * n; i++) {
    const a = Math.PI * (1.08 - (1.16 * i) / (2 * n));
    const r = i % 2 ? out : inner;
    d += `L${(x + r * Math.cos(a)).toFixed(2)} ${(y - r * Math.sin(a)).toFixed(2)}`;
  }
  return `${d}L${x + inner} ${DEEP}Z`;
}

export type EyeKind = "wink" | "cool" | "slant" | "dots";
interface Body {
  d: string;
  /** How far the body leans, in degrees, round the middle of the circle. */
  lean: number;
  /** The middle of its face, and how far that leans. */
  face: [x: number, y: number, lean: number];
  /** Its own eyes: slanted ovals or round dots at any time; a wink or half-closed lids only while it waits. */
  eyes?: EyeKind;
}

const BODIES: Body[] = [
  // flower
  { d: ball(2.5, 1.65, 1.05) + ball(1.1, 2.35, 1) + ball(3.9, 2.35, 1) + ball(0.2, 3.9, 1.05) + ball(4.8, 3.9, 1.05) + block(0.3, 2.3, 4.4, 0.4), lean: 0, face: [2.5, 2.6, 0], eyes: "wink" },
  // slab
  { d: block(-2, 1.2, 5.6, 0.75), lean: 14, face: [1.9, 2.5, 12], eyes: "slant" },
  // block
  { d: block(1.15, 0.75, 5, 0.95), lean: -9, face: [3.05, 2.3, -8], eyes: "cool" },
  // sun
  { d: crown(2.5, 3.5, 3.05, 1.95, 7), lean: -5, face: [2.4, 2.75, -6] },
  // egg
  { d: dome(2.25, 3.1, 1.95, 2.2), lean: -12, face: [1.95, 2.4, 14], eyes: "dots" },
  // hill
  { d: dome(3.1, 4.3, 3.1, 2.5), lean: -16, face: [3.05, 2.8, -14], eyes: "slant" },
  // dune
  { d: dome(1.9, 4.2, 3.2, 2.5), lean: 16, face: [2.05, 2.75, 14], eyes: "cool" },
  // tent
  { d: `M1.85 1.25Q2.5 0.25 3.15 1.25L6 6V${DEEP}H-1V6Z`, lean: 9, face: [2.45, 2.65, 6], eyes: "dots" },
  // pebble
  { d: dome(2.05, 2.9, 2.15, 2.25), lean: 14, face: [2.25, 2.1, 10], eyes: "wink" },
  // clover
  { d: ball(2.5, 1.55, 1.1) + ball(1.25, 2.65, 1.1) + ball(3.75, 2.65, 1.1) + block(1, 2.4, 3, 0.4), lean: 0, face: [2.5, 2.45, 0] },
  // cat
  { d: `M0.55 3.4V1.15Q0.6 0.5 1.15 0.9L2 1.5Q2.5 1.4 3 1.5L3.85 0.9Q4.4 0.5 4.45 1.15V${DEEP}H0.55Z`, lean: -7, face: [2.45, 2.6, -6] },
  // bear
  { d: ball(1.05, 1.85, 0.7) + ball(3.95, 1.85, 0.7) + dome(2.5, 3.5, 2, 2), lean: 7, face: [2.5, 2.8, 6], eyes: "dots" },
  // bunny
  { d: block(1.1, 0.2, 1.05, 0.5) + block(2.85, 0.5, 1.05, 0.5) + dome(2.5, 3.6, 2, 1.8), lean: -6, face: [2.5, 2.95, -5] },
  // drop
  { d: `M2.5 0.55Q4.7 2.7 4.7 4.2V${DEEP}H0.3V4.2Q0.3 2.7 2.5 0.55Z`, lean: 10, face: [2.45, 2.85, 8], eyes: "slant" },
  // heart
  { d: ball(1.5, 2, 1.2) + ball(3.5, 2, 1.2) + block(0.3, 2, 4.4, 0.3), lean: -8, face: [2.5, 2.55, -7], eyes: "wink" },
  // crown
  { d: `M0.6 ${DEEP}V1.1L1.6 2.1L2.5 0.7L3.4 2.1L4.4 1.1V${DEEP}Z`, lean: 6, face: [2.5, 2.9, 5] },
  // mushroom
  { d: "M0.1 2.5a2.4 1.75 0 0 1 4.8 0q0 0.5 -0.5 0.5H0.6q-0.5 0 -0.5 -0.5Z" + block(1.35, 2.6, 2.3, 0.3), lean: 8, face: [2.5, 2.1, 7], eyes: "dots" },
  // robot
  { d: ball(2.5, 0.6, 0.36) + "M2.36 0.6h0.28v1.2h-0.28Z" + block(0.75, 1.55, 3.5, 0.9), lean: -5, face: [2.5, 2.7, -4], eyes: "cool" },
  // imp
  { d: "M0.85 2.6L0.8 0.75L2.1 1.7Z" + "M4.15 2.6L4.2 0.75L2.9 1.7Z" + dome(2.5, 3.3, 2, 2), lean: 6, face: [2.5, 2.75, 5], eyes: "slant" },
  // sprout
  { d: "M2.5 1.5Q2.2 0.45 3.45 0.3Q3.5 1.3 2.5 1.5Z" + dome(2.5, 3.4, 2, 2.05), lean: -9, face: [2.45, 2.8, -8] },
  // cloud
  { d: ball(1.15, 2.7, 1.05) + ball(2.6, 1.95, 1.3) + ball(4, 2.8, 0.95) + block(0.1, 2.7, 4.85, 0.3), lean: 5, face: [2.55, 2.75, 4], eyes: "dots" },
  // steps
  { d: block(2.2, 0.85, 2.4, 0.6) + block(0.4, 2.25, 4.2, 0.6), lean: -7, face: [2.6, 2.95, -6] },
  // punk
  { d: "M1.45 2.2L1.9 0.65L2.35 1.65L2.75 0.4L3.15 1.65L3.55 0.85L3.6 2.2Z" + block(0.8, 1.85, 3.4, 0.85), lean: 8, face: [2.5, 2.9, 7], eyes: "cool" },
  // snowman
  { d: ball(2.5, 1.85, 1.3) + dome(2.5, 4.5, 2.5, 1.6), lean: -10, face: [2.45, 1.9, -9], eyes: "dots" },
];

export const BODY_COUNT = BODIES.length;

/**
 * The colours, always two that stand well apart: the circle, the creature on it, and a third circle for sub-agents.
 * `hue` is the pair's own, for the soft light in the project's room. A state never shows in these colours: it has its
 * own badge.
 */
export const PAIRS = [
  { disc: "#2fe0ff", skin: "#0a52f0", alt: "#bfeaff", hue: 262 },
  { disc: "#ff2f64", skin: "#ffa9d4", alt: "#8c1150", hue: 350 },
  { disc: "#0b84d0", skin: "#2be9d0", alt: "#06466f", hue: 190 },
  { disc: "#ff731c", skin: "#ffe21f", alt: "#a93a00", hue: 60 },
  { disc: "#c91f6e", skin: "#ffe07a", alt: "#6d1457", hue: 340 },
  { disc: "#06a05f", skin: "#bdf230", alt: "#07573f", hue: 140 },
  { disc: "#1546b8", skin: "#ffe21f", alt: "#10225f", hue: 255 },
  { disc: "#ffd34d", skin: "#ff5a22", alt: "#ffe9ae", hue: 48 },
  { disc: "#2f52ff", skin: "#62d3ff", alt: "#1a2a8f", hue: 232 },
  { disc: "#70efcd", skin: "#06705f", alt: "#c9f7e6", hue: 172 },
  { disc: "#6a3bf0", skin: "#cdb0ff", alt: "#35187f", hue: 295 },
  { disc: "#ffb5dd", skin: "#8a22d8", alt: "#ffe0f1", hue: 312 },
] as const;

/** The eyes, and every dark line. */
export const INK = "#1b1240";

/** How light a colour looks (WCAG's relative luminance). */
function light(hex: string): number {
  const [r, g, b] = [1, 3, 5].map((i) => {
    const v = parseInt(hex.slice(i, i + 2), 16) / 255;
    return v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}
export function contrast(a: string, b: string): number {
  const [hi, lo] = [light(a), light(b)].sort((x, y) => y - x);
  return (hi + 0.05) / (lo + 0.05);
}

/** What a creature is painted with. The eyes are dark, or white on a dark body. */
export function coloursOf({ pair, shade = 0 }: { pair: number; shade?: number }): { disc: string; skin: string; eye: string } {
  const p = PAIRS[pair % PAIRS.length];
  const [disc, skin] = shade === 1 ? [p.skin, p.disc] : [shade === -1 ? p.alt : p.disc, p.skin];
  return { disc, skin, eye: contrast(skin, INK) >= contrast(skin, "#ffffff") ? INK : "#ffffff" };
}

/** FNV-1a: the same path always gives the same number. */
function hash(s: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193) >>> 0;
  // The low bits of FNV-1a follow the last characters; mixing spreads neighbouring folder names apart.
  h ^= h >>> 15;
  h = Math.imul(h, 0x2c1b3c6d) >>> 0;
  return (h ^ (h >>> 12)) >>> 0;
}

export type Mark = { body: number; pair: number; hue: number };
export function markOf(path: string): Mark {
  const h = hash(path.replace(/\/+$/, ""));
  const pair = Math.floor(h / BODIES.length) % PAIRS.length;
  return { body: h % BODIES.length, pair, hue: PAIRS[pair].hue };
}

/**
 * A sub-agent's creature: its own body from its own id, in its parent's two colours: as they are (0), changed round (1)
 * or on the pair's third circle (-1). The same id gives the same creature everywhere (chat, Jobs, sidebar).
 */
export type KidMark = Mark & { shade: -1 | 0 | 1 };
export function kidOf(parent: string, id: string): KidMark {
  const h = hash(`kid:${id}`);
  const { pair, hue } = markOf(parent);
  return { body: h % BODIES.length, pair, hue, shade: ((Math.floor(h / BODIES.length) % 3) - 1) as -1 | 0 | 1 };
}

/** Each creature's own pace (0.88 to 1.12) and where its blinking starts, so several at work never move in step. */
export function paceOf(seed: string): { pace: number; blink: number } {
  const h = hash(`pace:${seed}`);
  return { pace: 0.88 + (h % 25) / 100, blink: -((h >>> 8) % 52) / 10 };
}

/** How long a creature stays with one activity: an agent that reads, searches and reads again within a second would
 *  only make it twitch. */
export const HOLD_MS = 1400;
/** How long the next activity still has to wait, when the one on show began at `since`. */
export function holdLeft(since: number, now: number): number {
  return Math.min(HOLD_MS, Math.max(0, since + HOLD_MS - now));
}

/** How long a creature shows that its work just ended (two bounces, or a shake of the head). */
export const END_MS = 1300;
const SEEN_MAX = 400;
type Seen = Map<string, { mood: string; ended: number }>;
/**
 * Whether a sub-agent's creature shows its ending now (cheers, or shakes its head): only when it was seen at work just
 * before. One memory for all its places, so they do it together, and opening an old chat sets nothing off.
 */
export function justEnded(seen: Seen, id: string, mood: string, now: number): boolean {
  // Only what the ending depends on: a sidebar row that already sleeps must not cancel its Jobs card's cheer.
  if (mood !== "working" && mood !== "done" && mood !== "failed") return false;
  const was = seen.get(id);
  if (was?.mood !== mood) {
    seen.delete(id);
    seen.set(id, { mood, ended: was?.mood === "working" && mood !== "working" ? now : -Infinity });
    if (seen.size > SEEN_MAX) seen.delete(seen.keys().next().value!);
  }
  return mood !== "working" && now - seen.get(id)!.ended < END_MS;
}

/** The body: its outline and how it leans. */
export function bodyOf(body: number): { d: string; lean: number; eyes?: EyeKind } {
  return BODIES[body % BODIES.length];
}

/**
 * How much bigger a small creature's moves are: a move under a pixel reads as dead, so what is 5% at 60 px has to be
 * more at 17. `squash` grows less, or small ones would flatten.
 */
export function strengthOf(size: number): { move: number; squash: number } {
  return size <= 20 ? { move: 1.6, squash: 1.3 } : size <= 30 ? { move: 1.3, squash: 1.2 } : { move: 1, squash: 1 };
}

/** The centres of the two eyes and how far the face leans. `upTo` lifts a low face, to look over what is in front. */
export function eyesOf(body: number, upTo: number = GRID): { at: [number, number][]; y: number; lean: number } {
  const [x, own, lean] = BODIES[body % BODIES.length].face;
  const y = Math.min(own, upTo);
  const a = (lean * Math.PI) / 180;
  const [dx, dy] = [0.64 * Math.cos(a), 0.64 * Math.sin(a)];
  return { at: [[x - dx, y - dy], [x + dx, y + dy]], y, lean };
}
