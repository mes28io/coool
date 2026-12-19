// The inspector's rules, pure (no DOM, no React) so node tests them: number expressions and scrubbing, mixed text
// styles as non-overlapping runs, gradient stops, blend mode groups, component property lists, font style menus.

import { mixColors } from "./color.ts";
import { paint } from "./doc.ts";
import type { BlendMode, DNode, Doc, Font, FontFamily, Paint, PaintObj, PropDef, Run, Stop } from "./types.ts";

// ---------- numbers ----------

/** A field's text as a number: "12", "12px", "12*2", "(4+4)/2", and, with a leading operator, relative to `current` ("+8", "*2", "/2"; "-3" is the number -3). Null when it isn't one. */
export function evalNumber(text: string, current = 0): number | null {
  let s = text.trim().replace(/px$/i, "").replace(/×/g, "*").replace(/÷/g, "/").replace(/−/g, "-").replace(/,/g, ".");
  if (!s) return null;
  if (/^[+*/]/.test(s)) s = `${current}${s}`;
  if (!/^[0-9+\-*/().\s]+$/.test(s)) return null;
  let i = 0;
  const peek = () => {
    while (s[i] === " ") i++;
    return s[i];
  };
  let bad = false;
  const num = (): number => {
    const c = peek();
    if (c === "(") {
      i++;
      const v = expr();
      if (peek() !== ")") bad = true;
      i++;
      return v;
    }
    if (c === "-") {
      i++;
      return -num();
    }
    if (c === "+") {
      i++;
      return num();
    }
    const m = /^\d*\.?\d+|^\d+\./.exec(s.slice(i));
    if (!m) {
      bad = true;
      return 0;
    }
    i += m[0].length;
    return Number(m[0]);
  };
  const term = (): number => {
    let v = num();
    for (;;) {
      const c = peek();
      if (c === "*") {
        i++;
        v *= num();
      } else if (c === "/") {
        i++;
        const d = num();
        if (d === 0) bad = true;
        v = d === 0 ? 0 : v / d;
      } else return v;
    }
  };
  const expr = (): number => {
    let v = term();
    for (;;) {
      const c = peek();
      if (c === "+") {
        i++;
        v += term();
      } else if (c === "-") {
        i++;
        v -= term();
      } else return v;
    }
  };
  const v = expr();
  if (bad || peek() !== undefined || !Number.isFinite(v)) return null;
  return v;
}

/** The value while scrubbing a label: `dx` pixels dragged, Shift ×10, Alt ×0.1, snapped to the step and clamped. */
export function scrubValue(start: number, dx: number, step: number, mods: { shift?: boolean; alt?: boolean }, lo = -Infinity, hi = Infinity): number {
  const k = mods.shift ? 10 : mods.alt ? 0.1 : 1;
  const unit = step * k;
  const v = start + dx * unit;
  const snapped = Math.round(v / unit) * unit;
  // Float dust off: 0.1 steps must not show 0.30000000000000004.
  return Math.min(hi, Math.max(lo, Math.round(snapped * 1e6) / 1e6));
}

/** An arrow key's change: ±step, Shift ±10×, Alt ±0.1×. */
export const arrowDelta = (up: boolean, step: number, mods: { shift?: boolean; alt?: boolean }) => (up ? 1 : -1) * step * (mods.shift ? 10 : mods.alt ? 0.1 : 1);

export function reorder<T>(list: T[], from: number, to: number): T[] {
  if (from === to || from < 0 || from >= list.length) return list;
  const out = list.slice();
  const [x] = out.splice(from, 1);
  out.splice(Math.min(Math.max(to, 0), out.length), 0, x);
  return out;
}

export function uniqueId(prefix: string, taken: string[]): { id: string; n: number } {
  for (let i = 1; ; i++) if (!taken.includes(`${prefix}-${i}`)) return { id: `${prefix}-${i}`, n: i };
}

// ---------- mixed text styles: runs ----------

/** Code-point count (the unit runs use). */
export const cpLen = (s: string) => Array.from(s).length;

/** A UTF-16 index (a textarea's selection) as a code-point index. */
export function cpIndex(text: string, utf16: number): number {
  return Array.from(text.slice(0, Math.max(0, utf16))).length;
}

/** A change to a range: font fields (null removes one) and/or fills (null removes). */
export interface RunPatch {
  font?: { [K in keyof Font]?: Font[K] | null };
  fills?: Paint[] | null;
}

type Style = { font?: Font; fills?: Paint[] };
interface Piece extends Style {
  start: number;
  end: number;
}

const emptyStyle = (s: Style) => !s.fills?.length && (!s.font || !Object.keys(s.font).length);
const sameStyle = (a: Style, b: Style) => JSON.stringify([a.font ?? {}, a.fills ?? []]) === JSON.stringify([b.font ?? {}, b.fills ?? []]);

/** Runs sorted, clamped to the text, overlaps resolved (a later run wins), empty ones dropped. */
export function normalizeRuns(len: number, runs: Run[] | undefined): Run[] {
  const sorted = (runs ?? []).filter((r) => r.end > r.start).map((r, i) => ({ r, i })).sort((a, b) => a.r.start - b.r.start || a.i - b.i);
  const owner: (Run | null)[] = Array.from({ length: len }, () => null);
  for (const { r } of sorted) for (let k = Math.max(0, r.start); k < Math.min(len, r.end); k++) owner[k] = r;
  const out: Run[] = [];
  let k = 0;
  while (k < len) {
    const r = owner[k];
    let e = k + 1;
    while (e < len && owner[e] === r) e++;
    if (r && !emptyStyle(r)) out.push({ start: k, end: e, ...(r.font && Object.keys(r.font).length ? { font: r.font } : {}), ...(r.fills?.length ? { fills: r.fills } : {}) });
    k = e;
  }
  return mergeAdjacent(out);
}

function mergeAdjacent(rs: Run[]): Run[] {
  const out: Run[] = [];
  for (const r of rs) {
    const last = out[out.length - 1];
    if (last && last.end === r.start && sameStyle(last, r)) last.end = r.end;
    else out.push({ ...r });
  }
  return out;
}

/** The text's runs after styling [start, end) (code points) with `patch`: runs are split at the edges, the patch merged into every piece inside (gaps become new runs), equal neighbours rejoin, empty styles vanish. Stays sorted and non-overlapping. */
export function applyRunStyle(text: string, runs: Run[] | undefined, start: number, end: number, patch: RunPatch): Run[] {
  const len = cpLen(text);
  const cur = normalizeRuns(len, runs);
  const a = Math.max(0, Math.min(len, Math.min(start, end)));
  const b = Math.max(0, Math.min(len, Math.max(start, end)));
  if (a >= b) return cur;
  // The whole text as pieces (gaps included), cut at a and b.
  const whole: Piece[] = [];
  let at = 0;
  for (const r of cur) {
    if (r.start > at) whole.push({ start: at, end: r.start });
    whole.push({ ...r });
    at = r.end;
  }
  if (at < len) whole.push({ start: at, end: len });
  const patched = (s: Style): Style => {
    const out: Style = s.fills ? { fills: s.fills } : {};
    const font: Record<string, unknown> = { ...s.font };
    for (const [k, v] of Object.entries(patch.font ?? {})) {
      if (v === null || v === undefined) delete font[k];
      else font[k] = v;
    }
    if (Object.keys(font).length) out.font = font as Font;
    if (patch.fills === null) delete out.fills;
    else if (patch.fills) out.fills = patch.fills;
    return out;
  };
  const out: Run[] = [];
  for (const p of whole) {
    const cuts = [p.start, ...[a, b].filter((x) => x > p.start && x < p.end), p.end];
    for (let k = 0; k + 1 < cuts.length; k++) {
      const s = cuts[k], e = cuts[k + 1];
      const st: Style = s >= a && e <= b ? patched(p) : { font: p.font, fills: p.fills };
      if (emptyStyle(st)) continue;
      out.push({ start: s, end: e, ...(st.font && Object.keys(st.font).length ? { font: st.font } : {}), ...(st.fills?.length ? { fills: st.fills } : {}) });
    }
  }
  return mergeAdjacent(out);
}

/** The style of a range: each font field's value when every character agrees (undefined when not set), and which fields differ. */
export function rangeFont(text: string, runs: Run[] | undefined, start: number, end: number): { font: Font; mixed: string[]; fills: Paint[] | undefined; fillsMixed: boolean } {
  const len = cpLen(text);
  const cur = normalizeRuns(len, runs);
  const a = Math.max(0, Math.min(len, Math.min(start, end)));
  const b = Math.max(a + 1, Math.min(len, Math.max(start, end)));
  const segs: Style[] = [];
  let at = a;
  for (const r of cur) {
    if (r.end <= a || r.start >= b) continue;
    if (r.start > at) segs.push({});
    segs.push(r);
    at = Math.min(r.end, b);
  }
  if (at < b) segs.push({});
  const keys = new Set<string>();
  for (const s of segs) for (const k of Object.keys(s.font ?? {})) keys.add(k);
  const font: Record<string, unknown> = {};
  const mixed: string[] = [];
  for (const k of keys) {
    const vals = segs.map((s) => JSON.stringify((s.font as Record<string, unknown> | undefined)?.[k] ?? null));
    if (vals.every((v) => v === vals[0])) {
      const v = (segs[0].font as Record<string, unknown> | undefined)?.[k];
      if (v !== undefined) font[k] = v;
    } else mixed.push(k);
  }
  const f0 = JSON.stringify(segs[0]?.fills ?? null);
  const fillsMixed = !segs.every((s) => JSON.stringify(s.fills ?? null) === f0);
  return { font: font as Font, mixed, fills: fillsMixed ? undefined : segs[0]?.fills, fillsMixed };
}

/** Runs after the text changed from `oldText` to `newText` (one edit, found by the common prefix and suffix): styles stay on their characters. */
export function shiftRuns(oldText: string, newText: string, runs: Run[] | undefined): Run[] {
  const o = Array.from(oldText), n = Array.from(newText);
  if (!runs?.length) return [];
  let p = 0;
  while (p < o.length && p < n.length && o[p] === n[p]) p++;
  let s = 0;
  while (s < o.length - p && s < n.length - p && o[o.length - 1 - s] === n[n.length - 1 - s]) s++;
  const oldEnd = o.length - s;
  const newMid = n.length - s - p;
  const delta = n.length - o.length;
  const insertion = oldEnd === p;
  const mapStart = (x: number) => (x < p || (x === p && !insertion) ? x : x >= oldEnd ? x + delta : p + newMid);
  const mapEnd = (x: number) => (x <= p ? x : x >= oldEnd ? x + delta : p);
  const moved = runs.map((r) => ({ ...r, start: mapStart(r.start), end: mapEnd(r.end) })).filter((r) => r.end > r.start);
  return normalizeRuns(n.length, moved);
}

// ---------- gradients ----------

export function defaultStops(color = "#000000"): Stop[] {
  return [
    { at: 0, color },
    { at: 1, color: color.length > 7 ? color.slice(0, 7) + "00" : color + "00" },
  ];
}

const sortStops = (s: Stop[]) => s.slice().sort((a, b) => a.at - b.at);

/** The colour of a gradient at `at` (0..1). */
export function colorAtStop(stops: Stop[], at: number): string {
  const s = sortStops(stops);
  if (!s.length) return "#000000";
  if (at <= s[0].at) return s[0].color;
  for (let i = 1; i < s.length; i++) {
    if (at <= s[i].at) {
      const a = s[i - 1], b = s[i];
      return mixColors(a.color, b.color, b.at === a.at ? 0 : (at - a.at) / (b.at - a.at));
    }
  }
  return s[s.length - 1].color;
}

/** A stop added at `at` with the colour the gradient already has there. */
export function addStop(stops: Stop[], at: number): Stop[] {
  const x = Math.min(1, Math.max(0, Math.round(at * 1000) / 1000));
  return sortStops([...stops, { at: x, color: colorAtStop(stops, x) }]);
}
export function moveStop(stops: Stop[], i: number, at: number): Stop[] {
  const x = Math.min(1, Math.max(0, Math.round(at * 1000) / 1000));
  return stops.map((s, k) => (k === i ? { ...s, at: x } : s));
}
/** A gradient keeps two stops. */
export function removeStop(stops: Stop[], i: number): Stop[] {
  return stops.length <= 2 ? stops : stops.filter((_, k) => k !== i);
}
export function setStopColor(stops: Stop[], i: number, color: string): Stop[] {
  return stops.map((s, k) => (k === i ? { ...s, color } : s));
}

type Pt = [number, number];
/** The gradient handles turned 90° clockwise about the box centre. */
export function rotateHandles(from: Pt | undefined, to: Pt | undefined, kind: "linear" | "radial" | "angular"): { from: Pt; to: Pt } {
  const f: Pt = from ?? (kind === "linear" ? [0.5, 0] : [0.5, 0.5]);
  const t: Pt = to ?? (kind === "linear" ? [0.5, 1] : [1, 0.5]);
  const r = (p: Pt): Pt => [round3(0.5 - (p[1] - 0.5)), round3(0.5 + (p[0] - 0.5))];
  return { from: r(f), to: r(t) };
}
const round3 = (n: number) => Math.round(n * 1000) / 1000;

/** A paint switched to another type, keeping what carries over (a gradient's first stop colour is the solid's). */
export function convertPaint(p: Paint, type: PaintObj["type"], fallbackColor = "#000000"): PaintObj {
  const o: PaintObj = typeof p === "string" ? { type: "solid", color: p } : p;
  if (o.type === type) return o;
  const base: PaintObj = { type, ...(o.opacity !== undefined ? { opacity: o.opacity } : {}), ...(o.blend ? { blend: o.blend } : {}), ...(o.visible === false ? { visible: false } : {}) };
  if (type === "solid") return { ...base, color: o.color ?? o.stops?.[0]?.color ?? fallbackColor };
  if (type === "image") return { ...base, src: o.src ?? "", fit: o.fit ?? "fill" };
  const c = o.color ?? o.stops?.[0]?.color ?? fallbackColor;
  const stops = o.stops?.length ? o.stops : defaultStops(c);
  const h = type === "linear" ? { from: [0.5, 0] as Pt, to: [0.5, 1] as Pt } : { from: [0.5, 0.5] as Pt, to: [1, 0.5] as Pt };
  return { ...base, stops, ...(o.from && o.to && o.type !== "solid" && o.type !== "image" ? { from: o.from, to: o.to } : h) };
}

// ---------- blend modes ----------

export const BLEND_GROUPS: { label: string; modes: { value: BlendMode; label: string }[] }[] = [
  { label: "Normal", modes: [{ value: "pass-through", label: "Pass through" }, { value: "normal", label: "Normal" }] },
  { label: "Darken", modes: [{ value: "darken", label: "Darken" }, { value: "multiply", label: "Multiply" }, { value: "color-burn", label: "Colour burn" }] },
  { label: "Lighten", modes: [{ value: "lighten", label: "Lighten" }, { value: "screen", label: "Screen" }, { value: "color-dodge", label: "Colour dodge" }] },
  { label: "Contrast", modes: [{ value: "overlay", label: "Overlay" }, { value: "soft-light", label: "Soft light" }, { value: "hard-light", label: "Hard light" }] },
  { label: "Inversion", modes: [{ value: "difference", label: "Difference" }, { value: "exclusion", label: "Exclusion" }] },
  { label: "Component", modes: [{ value: "hue", label: "Hue" }, { value: "saturation", label: "Saturation" }, { value: "color", label: "Colour" }, { value: "luminosity", label: "Luminosity" }] },
];
export const blendLabel = (m: BlendMode | undefined) => BLEND_GROUPS.flatMap((g) => g.modes).find((x) => x.value === (m ?? "normal"))?.label ?? "Normal";

// ---------- fonts ----------

export const SYSTEM_FONT = "system-ui";

/** Families with the system font first, the rest by name. */
export function sortFamilies(fams: FontFamily[]): FontFamily[] {
  const rest = fams.filter((f) => f.family !== SYSTEM_FONT).sort((a, b) => a.family.localeCompare(b.family));
  return [{ family: SYSTEM_FONT, styles: fams.find((f) => f.family === SYSTEM_FONT)?.styles ?? [] }, ...rest];
}
export function filterFamilies(fams: FontFamily[], q: string): FontFamily[] {
  const t = q.trim().toLowerCase();
  if (!t) return fams;
  const label = (f: FontFamily) => (f.family === SYSTEM_FONT ? "system" : f.family).toLowerCase();
  return fams.filter((f) => label(f).includes(t) || f.family.toLowerCase().includes(t));
}

export const WEIGHT_NAMES: Record<number, string> = { 100: "Thin", 200: "Extra light", 300: "Light", 400: "Regular", 500: "Medium", 600: "Semibold", 700: "Bold", 800: "Extra bold", 900: "Black" };
const STD_WEIGHTS = [300, 400, 500, 600, 700, 800].map((w) => ({ weight: w, italic: false, label: WEIGHT_NAMES[w] }));

/** The weight/italic choices of a family: its real styles (no duplicates), else the standard weights. */
export function styleOptions(fam: FontFamily | undefined): { weight: number; italic: boolean; label: string }[] {
  if (!fam?.styles.length) return STD_WEIGHTS;
  const seen = new Set<string>();
  const out: { weight: number; italic: boolean; label: string }[] = [];
  for (const s of fam.styles) {
    const w = Math.round(s.weight / 100) * 100;
    const k = `${w}${s.italic}`;
    if (seen.has(k)) continue;
    seen.add(k);
    out.push({ weight: s.weight, italic: s.italic, label: s.name || `${WEIGHT_NAMES[w] ?? w}${s.italic ? " italic" : ""}` });
  }
  return out.sort((a, b) => a.weight - b.weight || Number(a.italic) - Number(b.italic));
}
export const styleKey = (weight: number, italic: boolean) => `${weight}${italic ? "i" : ""}`;

// ---------- components ----------

const isDef = (v: unknown): v is PropDef => !!v && typeof v === "object" && typeof (v as PropDef).type === "string" && ["boolean", "text", "instance", "variant"].includes((v as PropDef).type);

/** The variant properties of a set: each name with the values its members carry. */
export function variantOptions(doc: Doc, setId: string): Record<string, string[]> {
  const out: Record<string, string[]> = {};
  for (const m of doc.nodes[setId]?.children ?? []) {
    for (const [k, v] of Object.entries(doc.nodes[m]?.variant ?? {})) {
      const list = (out[k] ??= []);
      if (!list.includes(v)) list.push(v);
    }
  }
  return out;
}

export interface PropRow {
  name: string;
  type: PropDef["type"];
  options?: string[];
  value: unknown;
  /** The value comes from the component's default, not set on the instance. */
  isDefault: boolean;
}

/** An instance's properties as rows: the set's variant properties (menus), then the component's own definitions. */
export function instanceProps(doc: Doc, inst: DNode): PropRow[] {
  const comp = inst.component ? doc.nodes[inst.component] : undefined;
  if (!comp) return [];
  const parent = doc.nodes[comp.parent];
  const set = parent?.type === "variants" ? parent : undefined;
  const rows: PropRow[] = [];
  const setId = set ? comp.parent : undefined;
  if (set && setId) {
    for (const [name, options] of Object.entries(variantOptions(doc, setId))) {
      const own = inst.props?.[name];
      rows.push({ name, type: "variant", options, value: typeof own === "string" ? own : (comp.variant?.[name] ?? options[0]), isDefault: own === undefined });
    }
  }
  const defs: Record<string, PropDef> = {};
  for (const src of [set, comp]) for (const [k, v] of Object.entries(src?.props ?? {})) if (isDef(v) && v.type !== "variant") defs[k] = v;
  for (const [name, d] of Object.entries(defs)) {
    const own = inst.props?.[name];
    rows.push({ name, type: d.type, options: d.options, value: own !== undefined ? own : d.default, isDefault: own === undefined });
  }
  return rows;
}

/** The property definitions on a component or variant set. */
export function propDefs(n: DNode): [string, PropDef][] {
  return Object.entries(n.props ?? {}).filter((e): e is [string, PropDef] => isDef(e[1]));
}

/** For a node inside a component: the property names it could bind to, by what it binds (text → text props, visible → boolean, component → instance). */
export function bindableProps(doc: Doc, id: string, what: "text" | "visible" | "component"): string[] {
  let at: string | undefined = doc.nodes[id]?.parent;
  for (let i = 0; at && doc.nodes[at] && i < 1000; i++) {
    const n: DNode = doc.nodes[at];
    if (n.type === "component") {
      const want = what === "text" ? "text" : what === "visible" ? "boolean" : "instance";
      const names = [...propDefs(n), ...(doc.nodes[n.parent]?.type === "variants" ? propDefs(doc.nodes[n.parent]) : [])].filter(([, d]) => d.type === want).map(([k]) => k);
      return [...new Set(names)];
    }
    at = n.parent;
  }
  return [];
}

/** The component a node sits in (itself when it is one), or null. */
export function componentOf(doc: Doc, id: string): string | null {
  let at: string | undefined = id;
  for (let i = 0; at && doc.nodes[at] && i < 1000; i++) {
    if (doc.nodes[at].type === "component") return at;
    at = doc.nodes[at].parent;
  }
  return null;
}

// ---------- strokes, padding, misc ----------

export type DashKind = "solid" | "dashed" | "dotted" | "custom";
export function dashKind(dash: number[] | undefined, width: number): DashKind {
  if (!dash?.length) return "solid";
  if (dash.length === 2 && dash[0] === 4 && dash[1] === 4) return "dashed";
  if (dash.length === 2 && dash[0] === width && dash[1] === width * 2) return "dotted";
  return "custom";
}
export function dashPreset(kind: DashKind, width: number): number[] | undefined {
  if (kind === "solid") return undefined;
  if (kind === "dashed") return [4, 4];
  if (kind === "dotted") return [Math.max(width, 1), Math.max(width, 1) * 2];
  return [4, 4];
}

/** Padding as it shows collapsed: one value when all four agree. */
export const paddingUniform = (p: readonly number[]) => p[0] === p[1] && p[1] === p[2] && p[2] === p[3];

/** A 3×3 alignment cell ↔ layout align/justify, for a row or column stack. `col`/`row` are 0..2 on screen. */
export function matrixToLayout(dir: "row" | "column", col: number, row: number, justify: "start" | "center" | "end" | "between"): { align: "start" | "center" | "end"; justify: "start" | "center" | "end" | "between" } {
  const pick = (i: number) => (["start", "center", "end"] as const)[i];
  // Row: x runs along the stack (justify), y across it (align). Column: the other way round.
  if (dir === "row") return { justify: justify === "between" ? "between" : pick(col), align: pick(row) };
  return { justify: justify === "between" ? "between" : pick(row), align: pick(col) };
}
export function layoutToMatrix(dir: "row" | "column", align: string, justify: string): { col: number; row: number } {
  const idx = (v: string) => (v === "center" ? 1 : v === "end" ? 2 : 0);
  return dir === "row" ? { col: idx(justify), row: idx(align) } : { col: idx(align), row: idx(justify) };
}

export const CSS_SIZE_LABEL = { fixed: "Fixed", hug: "Hug", fill: "Fill" } as const;

// ---------- editing variant members ----------

export type VariantEdit = { ok: true; ops: Record<string, unknown>[] } | { ok: false; error: string };

/** The set a component belongs to (its parent when that is a `variants` node), else null. */
export const variantSetOf = (doc: Doc, id: string): string | null => {
  const n = doc.nodes[id];
  return n?.type === "component" && doc.nodes[n.parent]?.type === "variants" ? n.parent : null;
};

const combo = (v: Record<string, string> | undefined) =>
  JSON.stringify(Object.entries(v ?? {}).sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0)));

/** The member that already has exactly this combination of values (ignoring `exceptId`), or null. */
export function duplicateMember(doc: Doc, setId: string, next: Record<string, string>, exceptId: string): string | null {
  const want = combo(next);
  for (const m of doc.nodes[setId]?.children ?? []) if (m !== exceptId && doc.nodes[m] && combo(doc.nodes[m].variant) === want) return m;
  return null;
}

const named = (doc: Doc, id: string) => doc.nodes[id]?.name || id;

/** Changes one value of one member: refuses an empty value and a combination another member already has. */
export function setVariantValue(doc: Doc, memberId: string, prop: string, value: string): VariantEdit {
  const setId = variantSetOf(doc, memberId);
  if (!setId) return { ok: false, error: "This isn't a member of a variant set." };
  const v = value.trim();
  if (!v) return { ok: false, error: "A value can't be empty." };
  const cur = doc.nodes[memberId].variant ?? {};
  if (cur[prop] === v) return { ok: true, ops: [] };
  const next = { ...cur, [prop]: v };
  const dup = duplicateMember(doc, setId, next, memberId);
  if (dup) return { ok: false, error: `${named(doc, dup)} already has ${Object.entries(next).map(([k, x]) => `${k}=${x}`).join(", ")}.` };
  return { ok: true, ops: [{ op: "update", id: memberId, variant: { [prop]: v } }] };
}

/** Renames a property on every member of the set. */
export function renameVariantProp(doc: Doc, setId: string, from: string, to: string): VariantEdit {
  const t = to.trim();
  if (!t) return { ok: false, error: "A property needs a name." };
  if (t === from) return { ok: true, ops: [] };
  const members = (doc.nodes[setId]?.children ?? []).filter((m) => doc.nodes[m]);
  if (members.some((m) => t in (doc.nodes[m].variant ?? {}))) return { ok: false, error: `${t} is already a property of this set.` };
  const ops = members.filter((m) => from in (doc.nodes[m].variant ?? {})).map((m) => ({ op: "update", id: m, variant: { [from]: null, [t]: doc.nodes[m].variant![from] } }));
  return { ok: true, ops };
}

/** Adds a property to every member, all with `value` (so no two members start out equal). */
export function addVariantProp(doc: Doc, setId: string, name: string, value: string): VariantEdit {
  const k = name.trim();
  const v = value.trim();
  if (!k) return { ok: false, error: "A property needs a name." };
  if (!v) return { ok: false, error: "Give the first value, e.g. Default." };
  const members = (doc.nodes[setId]?.children ?? []).filter((m) => doc.nodes[m]);
  if (members.some((m) => k in (doc.nodes[m].variant ?? {}))) return { ok: false, error: `${k} is already a property of this set.` };
  return { ok: true, ops: members.map((m) => ({ op: "update", id: m, variant: { [k]: v } })) };
}

/** The first free name "Property", "Property 2", … for a new variant property. */
export function freeVariantName(doc: Doc, setId: string, base = "Property"): string {
  const taken = new Set(Object.keys(variantOptions(doc, setId)));
  if (!taken.has(base)) return base;
  let i = 2;
  while (taken.has(`${base} ${i}`)) i++;
  return `${base} ${i}`;
}

// ---------- page background ----------

/**
 * What the Page > Background picker sends as the page's `background` (the engine stores #RRGGBB only): a colour as itself, a
 * colour style or variable resolved to its colour now, none as null. `undefined` means leave the page alone (a reference that
 * resolves to nothing usable must not clear it).
 */
export function pageBackgroundValue(doc: Doc, v: string | null): string | null | undefined {
  if (v === null || v === "") return null;
  const c = v.startsWith("@") || v.startsWith("$") ? paint(doc, v) : v;
  return c && /^#[0-9a-f]{6}/i.test(c) ? c.slice(0, 7) : undefined;
}
