// Colour maths for the inspector's picker, pure (no DOM at import) so node tests it: hex <-> rgb <-> hsv, alpha,
// `#RRGGBBAA` formatting, a readable text colour for a swatch, every colour a document uses, and the eyedropper hook.

import type { Doc, Effect, Paint, PaintObj, Stroke } from "./types.ts";

export interface Rgba {
  r: number;
  g: number;
  b: number;
  /** 0..1 */
  a: number;
}
export interface Hsva {
  /** 0..360 */
  h: number;
  /** 0..1 */
  s: number;
  /** 0..1 */
  v: number;
  a: number;
}

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));
const byte = (n: number) => clamp(Math.round(n), 0, 255);
const hex2 = (n: number) => byte(n).toString(16).padStart(2, "0").toUpperCase();

/** `#RGB`, `#RRGGBB`, `#RRGGBBAA` (the `#` optional) → channels, or null. */
export function parseColor(s: string | null | undefined): Rgba | null {
  if (!s) return null;
  const h = s.trim().replace(/^#/, "");
  if (!/^([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(h)) return null;
  const full = h.length === 3 ? h.split("").map((c) => c + c).join("") : h;
  const v = (i: number) => parseInt(full.slice(i, i + 2), 16);
  return { r: v(0), g: v(2), b: v(4), a: full.length === 8 ? v(6) / 255 : 1 };
}

/** Channels → `#RRGGBB`, or `#RRGGBBAA` when not fully opaque. */
export function formatColor(c: Rgba): string {
  const a = clamp(c.a, 0, 1);
  return `#${hex2(c.r)}${hex2(c.g)}${hex2(c.b)}${a >= 0.9995 ? "" : hex2(a * 255)}`;
}

export function rgbToHsv(c: Rgba): Hsva {
  const r = c.r / 255, g = c.g / 255, b = c.b / 255;
  const max = Math.max(r, g, b), min = Math.min(r, g, b);
  const d = max - min;
  let h = 0;
  if (d > 0) {
    if (max === r) h = ((g - b) / d) % 6;
    else if (max === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
  }
  return { h, s: max === 0 ? 0 : d / max, v: max, a: c.a };
}

export function hsvToRgb(c: Hsva): Rgba {
  const h = ((c.h % 360) + 360) % 360;
  const s = clamp(c.s, 0, 1), v = clamp(c.v, 0, 1);
  const k = (n: number) => (n + h / 60) % 6;
  const f = (n: number) => v - v * s * Math.max(0, Math.min(k(n), 4 - k(n), 1));
  return { r: Math.round(f(5) * 255), g: Math.round(f(3) * 255), b: Math.round(f(1) * 255), a: c.a };
}

export const hexToHsv = (hex: string): Hsva | null => {
  const c = parseColor(hex);
  return c ? rgbToHsv(c) : null;
};
export const hsvToHex = (c: Hsva): string => formatColor(hsvToRgb(c));

/** The colour with a new alpha (0..1). */
export function withAlpha(hex: string, a: number): string {
  const c = parseColor(hex);
  return c ? formatColor({ ...c, a }) : hex;
}

/** A colour's `#RRGGBB` part (alpha dropped). */
export function opaque(hex: string): string {
  const c = parseColor(hex);
  return c ? formatColor({ ...c, a: 1 }) : hex;
}

/** WCAG relative luminance 0..1 (alpha ignored). */
export function luminance(c: Rgba): number {
  const f = (v: number) => {
    const x = v / 255;
    return x <= 0.03928 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4;
  };
  return 0.2126 * f(c.r) + 0.7152 * f(c.g) + 0.0722 * f(c.b);
}

/** Black or white, whichever reads better on `hex` (over `behind` when the colour is translucent). */
export function contrastText(hex: string, behind = "#FFFFFF"): "#000000" | "#FFFFFF" {
  const c = parseColor(hex);
  if (!c) return "#000000";
  const b = parseColor(behind) ?? { r: 255, g: 255, b: 255, a: 1 };
  const m = (x: number, y: number) => x * c.a + y * (1 - c.a);
  return luminance({ r: m(c.r, b.r), g: m(c.g, b.g), b: m(c.b, b.b), a: 1 }) > 0.4 ? "#000000" : "#FFFFFF";
}

/** Linear mix of two colours, t 0..1 (alpha mixed too). */
export function mixColors(a: string, b: string, t: number): string {
  const x = parseColor(a), y = parseColor(b);
  if (!x || !y) return a;
  const m = (p: number, q: number) => p + (q - p) * t;
  return formatColor({ r: m(x.r, y.r), g: m(x.g, y.g), b: m(x.b, y.b), a: m(x.a, y.a) });
}

/** A hex typed by the person → `#RRGGBB[AA]` upper-case, or null. */
export function normalizeHex(s: string): string | null {
  const c = parseColor(s);
  return c ? formatColor(c) : null;
}

// ---------- the colours a document uses ----------

function paintColors(p: Paint | Stroke, out: string[]) {
  if (typeof p === "string") return void out.push(p);
  const o = p as Partial<PaintObj>;
  if (o.visible === false) return;
  if (o.color) out.push(o.color);
  for (const s of o.stops ?? []) out.push(s.color);
}

/** Every literal colour in the document (fills, strokes, effects, text runs, gradient stops), most used first (ties: by hex). `@style` and `$variable` references are skipped: they have their own lists. */
export function docColors(doc: Doc): { color: string; count: number }[] {
  const all: string[] = [];
  for (const n of Object.values(doc.nodes)) {
    for (const f of n.fills ?? []) paintColors(f, all);
    for (const s of n.strokes ?? []) paintColors(s, all);
    for (const e of (n.effects ?? []) as Effect[]) if (e.color && e.visible !== false) all.push(e.color);
    for (const r of n.runs ?? []) for (const f of r.fills ?? []) paintColors(f, all);
    for (const g of n.grids ?? []) if (g.color) all.push(g.color);
  }
  const count = new Map<string, number>();
  for (const c of all) {
    const p = parseColor(c);
    if (!p) continue;
    const k = formatColor(p);
    count.set(k, (count.get(k) ?? 0) + 1);
  }
  return [...count.entries()].map(([color, n]) => ({ color, count: n })).sort((a, b) => b.count - a.count || (a.color < b.color ? -1 : 1));
}

// ---------- the eyedropper ----------
// `startEyedropper(cb)` uses the platform's `window.EyeDropper` when it exists (it samples anywhere on screen). Where it
// doesn't (the app's webview), it raises a request the canvas can serve: the canvas calls `onEyedropperRequest(fn)` once,
// and when `fn(cb)` runs it should let the next canvas click sample the colour under the pointer and call `cb(hex)`
// (or `cb(null)` on Escape). `eyedropperActive()` is true while a request is waiting; `cancelEyedropper()` ends it.

type Pick = (hex: string | null) => void;
let pending: Pick | null = null;
let server: ((cb: Pick) => void) | null = null;
const watchers = new Set<() => void>();

/** The canvas registers how it answers (returns an unregister). */
export function onEyedropperRequest(fn: (cb: Pick) => void): () => void {
  server = fn;
  return () => {
    if (server === fn) server = null;
  };
}
export const eyedropperActive = () => pending !== null;
export function watchEyedropper(fn: () => void): () => void {
  watchers.add(fn);
  return () => void watchers.delete(fn);
}
const tell = () => watchers.forEach((f) => f());

export function cancelEyedropper() {
  const p = pending;
  pending = null;
  tell();
  p?.(null);
}

/** Starts sampling; `cb` gets `#RRGGBB` or null (cancelled). Returns false when nothing can serve it. */
export function startEyedropper(cb: Pick): boolean {
  const w = (typeof window === "undefined" ? undefined : window) as (Window & { EyeDropper?: new () => { open(): Promise<{ sRGBHex: string }> } }) | undefined;
  if (w?.EyeDropper) {
    void new w.EyeDropper()
      .open()
      .then((r) => cb(normalizeHex(r.sRGBHex)))
      .catch(() => cb(null));
    return true;
  }
  if (!server) return false;
  pending = (hex) => cb(hex);
  tell();
  server((hex) => {
    const p = pending;
    pending = null;
    tell();
    p?.(hex ? normalizeHex(hex) : null);
  });
  return true;
}
