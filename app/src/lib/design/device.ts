// Present's device mockups: which generic device a frame is shown in, its geometry around the frame, and how it fits the
// window. Pure maths (tested in device.test.ts); the drawing is components/design/DeviceChrome.tsx. All lengths are in
// design units (the frame's own pixels): the screen is the frame at 1x, the body wraps it, and `fitDevice` scales both.

import { PRESETS } from "./types.ts";

export type DeviceKind = "phone" | "tablet" | "laptop" | "monitor" | "watch" | "window" | "none";
/** What the picker offers; "auto" follows the frame. */
export type DeviceChoice = "auto" | "phone" | "tablet" | "laptop" | "window" | "none";
export const DEVICE_CHOICES: { id: DeviceChoice; label: string }[] = [
  { id: "auto", label: "Auto" },
  { id: "phone", label: "Phone" },
  { id: "tablet", label: "Tablet" },
  { id: "laptop", label: "Laptop" },
  { id: "window", label: "Window" },
  { id: "none", label: "None" },
];
export type Finish = "light" | "dark";
export type Radii = [number, number, number, number];

const PRESET_KIND: Record<string, DeviceKind> = {
  iphone: "phone",
  "iphone-se": "phone",
  android: "phone",
  ipad: "tablet",
  desktop: "monitor",
  laptop: "laptop",
  watch: "watch",
};

const near = (a: number, b: number, tol: number) => Math.abs(a - b) <= tol * b;

/** A preset still describes a frame whose shape is close to the preset's (either orientation, except phones and watches). */
function presetFits(id: string, w: number, h: number): boolean {
  const p = PRESETS.find((q) => q.id === id);
  if (!p) return false;
  const upright = near(w / h, p.w / p.h, 0.12);
  const turned = near(w / h, p.h / p.w, 0.12);
  const kind = PRESET_KIND[id];
  return upright || (kind !== "watch" && turned);
}

/** The device a frame is shown in: its preset when the frame still has the preset's shape, else its size. */
export function deviceFor(node: { w: number; h: number; preset?: string } | undefined | null): DeviceKind {
  if (!node) return "none";
  const { w, h, preset } = node;
  if (!(w > 0) || !(h > 0)) return "none";
  if (preset && PRESET_KIND[preset] && presetFits(preset, w, h)) return PRESET_KIND[preset];
  const lo = Math.min(w, h);
  const hi = Math.max(w, h);
  const ratio = hi / lo;
  if (w <= 260 && h <= 300) return "watch";
  if (lo <= 520 && ratio >= 1.6) return "phone";
  if (lo >= 600 && lo <= 1100 && hi <= 1250 && ratio >= 1.2 && ratio <= 1.6) return "tablet";
  if (w > h && w >= 1000 && ratio >= 1.3 && ratio <= 1.9) return "laptop";
  return "window";
}

export function resolveDevice(choice: DeviceChoice, node: Parameters<typeof deviceFor>[0]): DeviceKind {
  return choice === "auto" ? deviceFor(node) : choice;
}

/** Two frames with the same key share one device, so a transition can run inside its screen. */
export const deviceKey = (kind: DeviceKind, w: number, h: number) => `${kind}:${Math.round(w)}x${Math.round(h)}`;

const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v));

export interface DeviceLayout {
  kind: DeviceKind;
  /** The whole mockup, shadow excluded. */
  W: number;
  H: number;
  /** Where the frame sits inside it, and the screen's corner radii (tl, tr, br, bl). */
  screen: { x: number; y: number; w: number; h: number; r: Radii };
  /** The body's corner radius and the screen bezel width (the black edge around the screen). */
  radius: number;
  bezel: number;
  landscape: boolean;
}

export type Orientation = "auto" | "portrait" | "landscape";
export type Scale = "fit" | "full";

/** The screen a kind has when the frame isn't shaped for it (portrait; turned for landscape). */
const NATIVE: Record<DeviceKind, { w: number; h: number } | null> = {
  phone: { w: 402, h: 874 },
  tablet: { w: 820, h: 1180 },
  laptop: { w: 1280, h: 832 },
  monitor: { w: 1440, h: 900 },
  watch: { w: 208, h: 248 },
  window: null,
  none: null,
};

/**
 * The screen the device gets. When the frame is shaped for the device (and the orientation agrees) the screen is the frame's
 * own size, so nothing is letterboxed; otherwise it is the device's native screen and the frame is fitted inside it.
 */
export function screenSize(kind: DeviceKind, node: { w: number; h: number; preset?: string }, orientation: Orientation = "auto"): { w: number; h: number } {
  const native = NATIVE[kind];
  const frameLandscape = node.w > node.h;
  if (!native) return { w: Math.max(1, node.w), h: Math.max(1, node.h) };
  const turnable = kind === "phone" || kind === "tablet";
  const want = !turnable || orientation === "auto" ? (frameLandscape ? "landscape" : "portrait") : orientation;
  const matches = deviceFor(node) === kind && (!turnable || (want === "landscape") === frameLandscape);
  if (matches) return { w: node.w, h: node.h };
  if (turnable && want === "landscape") return { w: native.h, h: native.w };
  return native;
}

/** The frame inside the screen, both in design units: contained, centred; filled when the shapes are within 3%. */
export function contentRect(screen: { w: number; h: number }, frame: { w: number; h: number }): { x: number; y: number; w: number; h: number } {
  const fw = Math.max(1, frame.w);
  const fh = Math.max(1, frame.h);
  if (Math.abs(fw / fh / (screen.w / screen.h) - 1) <= 0.03) return { x: 0, y: 0, w: screen.w, h: screen.h };
  const k = Math.min(screen.w / fw, screen.h / fh);
  return { x: (screen.w - fw * k) / 2, y: (screen.h - fh * k) / 2, w: fw * k, h: fh * k };
}

const all = (r: number): Radii => [r, r, r, r];

/** The device around a screen of fw x fh. */
export function deviceLayout(kind: DeviceKind, fw: number, fh: number): DeviceLayout {
  const w = Math.max(1, fw);
  const h = Math.max(1, fh);
  const make = (W: number, H: number, x: number, y: number, r: Radii, radius: number, bezel: number): DeviceLayout => ({ kind, W, H, screen: { x, y, w, h, r }, radius, bezel, landscape: w > h });
  const short = Math.min(w, h);
  switch (kind) {
    case "phone": {
      const b = clamp(short * 0.027, 5, 12);
      const r = clamp(short * 0.13, 12, 58);
      return make(w + 2 * b, h + 2 * b, b, b, all(r), r + b, b);
    }
    case "tablet": {
      const b = clamp(short * 0.024, 10, 22);
      const r = clamp(short * 0.03, 12, 30);
      return make(w + 2 * b, h + 2 * b, b, b, all(r), r + b, b);
    }
    case "watch": {
      const b = clamp(w * 0.06, 8, 14);
      const r = w * 0.24;
      const crown = 7;
      const band = Math.round(h * 0.34);
      return make(w + 2 * b + crown, h + 2 * b + band * 2, b, b + band, all(r), r + b, b);
    }
    case "laptop": {
      const side = clamp(w * 0.012, 8, 18);
      const top = side + 2;
      const bottom = side + 6;
      const lidW = w + 2 * side;
      const lidH = h + top + bottom;
      const baseH = clamp(w * 0.016, 10, 22);
      const W = Math.round(lidW * 1.14);
      return make(W, lidH + baseH, (W - lidW) / 2 + side, top, all(clamp(w * 0.006, 4, 9)), clamp(w * 0.016, 10, 22), side);
    }
    case "monitor": {
      const side = clamp(w * 0.01, 8, 16);
      const chin = clamp(h * 0.05, 18, 44);
      const neck = clamp(h * 0.09, 40, 90);
      const foot = clamp(h * 0.014, 8, 16);
      return make(w + 2 * side, h + side + chin + neck + foot, side, side, all(clamp(w * 0.004, 3, 7)), clamp(w * 0.01, 8, 16), side);
    }
    case "window": {
      const bar = 38;
      return make(w, h + bar, 0, bar, [0, 0, 12, 12], 12, 0);
    }
    default:
      return make(w, h, 0, 0, all(0), 0, 0);
  }
}

export interface Fit {
  x: number;
  y: number;
  w: number;
  h: number;
  s: number;
  maxX: number;
  maxY: number;
}

/**
 * The mockup (W x H) fitted into `win` keeping `pad` at the sides and top and `bar` at the bottom. Fit mode scales it down
 * to fit and up to `cap` (small devices like the watch grow, nothing is blown up past that); 1:1 mode is 1x, centred
 * when it fits an axis, else from the top-left of the area moved by `scroll` (clamped).
 */
export function fitDevice(W: number, H: number, win: { w: number; h: number }, pad: number, bar: number, oneToOne = false, scroll = { x: 0, y: 0 }, cap = 2): Fit {
  const aw = Math.max(1, win.w - pad * 2);
  const ah = Math.max(1, win.h - pad - bar);
  const s = oneToOne ? 1 : Math.min(cap, aw / Math.max(1, W), ah / Math.max(1, H));
  const w = W * s;
  const h = H * s;
  const maxX = Math.max(0, w - aw);
  const maxY = Math.max(0, h - ah);
  const sx = clamp(scroll.x, 0, maxX);
  const sy = clamp(scroll.y, 0, maxY);
  return { x: maxX > 0 ? pad - sx : (win.w - w) / 2, y: maxY > 0 ? pad - sy : pad + (ah - h) / 2, w, h, s, maxX, maxY };
}

export interface Placed {
  layout: DeviceLayout;
  dev: Fit;
  /** The screen in window px (clipping area), with its radii in px. */
  screen: { x: number; y: number; w: number; h: number; s: number; r: Radii; maxX: number; maxY: number };
  /** The frame in window px: `s` is window px per frame px (what the picture is rendered at). */
  content: { x: number; y: number; w: number; h: number; s: number; maxX: number; maxY: number };
}

export function place(kind: DeviceKind, node: { w: number; h: number; preset?: string }, win: { w: number; h: number }, oneToOne = false, scroll = { x: 0, y: 0 }, orientation: Orientation = "auto"): Placed {
  const scr = screenSize(kind, node, orientation);
  const layout = deviceLayout(kind, scr.w, scr.h);
  const pad = kind === "none" ? 28 : 66;
  const bar = kind === "none" ? 72 : 96;
  const dev = fitDevice(layout.W, layout.H, win, pad, bar, oneToOne, scroll, kind === "none" || kind === "window" ? 1 : 2);
  const sc = layout.screen;
  const c = contentRect(scr, node);
  const fw = Math.max(1, node.w);
  return {
    layout,
    dev,
    screen: { x: dev.x + sc.x * dev.s, y: dev.y + sc.y * dev.s, w: sc.w * dev.s, h: sc.h * dev.s, s: dev.s, r: sc.r.map((v) => v * dev.s) as Radii, maxX: dev.maxX, maxY: dev.maxY },
    content: { x: dev.x + (sc.x + c.x) * dev.s, y: dev.y + (sc.y + c.y) * dev.s, w: c.w * dev.s, h: c.h * dev.s, s: (c.w * dev.s) / fw, maxX: dev.maxX, maxY: dev.maxY },
  };
}

/** A rounded-rectangle path with per-corner radii on anything that has moveTo/lineTo/arcTo/closePath (a canvas context, a Path2D). */
export function roundedPath(p: { moveTo(x: number, y: number): void; lineTo(x: number, y: number): void; arcTo(x1: number, y1: number, x2: number, y2: number, r: number): void; closePath(): void }, x: number, y: number, w: number, h: number, r: Radii): void {
  const lim = Math.min(w, h) / 2;
  const [tl, tr, br, bl] = r.map((v) => clamp(v, 0, lim));
  p.moveTo(x + tl, y);
  p.lineTo(x + w - tr, y);
  p.arcTo(x + w, y, x + w, y + tr, tr);
  p.lineTo(x + w, y + h - br);
  p.arcTo(x + w, y + h, x + w - br, y + h, br);
  p.lineTo(x + bl, y + h);
  p.arcTo(x, y + h, x, y + h - bl, bl);
  p.lineTo(x, y + tl);
  p.arcTo(x, y, x + tl, y, tl);
  p.closePath();
}

/** The same path as an SVG `d` string (corners drawn as arcs). */
export function roundedD(x: number, y: number, w: number, h: number, r: Radii): string {
  const lim = Math.min(w, h) / 2;
  const [tl, tr, br, bl] = r.map((v) => clamp(v, 0, lim));
  const f = (n: number) => +n.toFixed(2);
  return `M${f(x + tl)} ${f(y)}H${f(x + w - tr)}A${f(tr)} ${f(tr)} 0 0 1 ${f(x + w)} ${f(y + tr)}V${f(y + h - br)}A${f(br)} ${f(br)} 0 0 1 ${f(x + w - br)} ${f(y + h)}H${f(x + bl)}A${f(bl)} ${f(bl)} 0 0 1 ${f(x)} ${f(y + h - bl)}V${f(y + tl)}A${f(tl)} ${f(tl)} 0 0 1 ${f(x + tl)} ${f(y)}Z`;
}

/** Relative luminance (0..1) of an rgb sample, for choosing a status bar's ink. */
export const luminance = (r: number, g: number, b: number) => (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255;
export const inkFor = (lum: number): "light" | "dark" => (lum < 0.5 ? "light" : "dark");

// ---------- the per-file choice ----------

export interface FilePrefs {
  device: DeviceChoice;
  finish: Finish | "auto";
  orientation: Orientation;
  scale: Scale;
  /** A custom backdrop colour (#rrggbb), or null for the theme's gradient. */
  bg: string | null;
}

const DEFAULTS: FilePrefs = { device: "auto", finish: "auto", orientation: "auto", scale: "fit", bg: null };
const IDS = new Set<string>(DEVICE_CHOICES.map((c) => c.id));

export function parsePrefs(raw: unknown, path: string): FilePrefs {
  const all = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const mine = all[path] && typeof all[path] === "object" ? (all[path] as Record<string, unknown>) : {};
  return {
    device: typeof mine.device === "string" && IDS.has(mine.device) ? (mine.device as DeviceChoice) : "auto",
    finish: mine.finish === "light" || mine.finish === "dark" ? mine.finish : "auto",
    orientation: mine.orientation === "portrait" || mine.orientation === "landscape" ? mine.orientation : "auto",
    scale: mine.scale === "full" ? "full" : "fit",
    bg: typeof mine.bg === "string" && /^#[0-9a-f]{6}$/i.test(mine.bg) ? mine.bg.toLowerCase() : null,
  };
}

/** The backdrop behind the device: the custom colour with a soft light falloff, else the theme's calm gradient. */
export function backdrop(bg: string | null, dark: boolean): { css: string; dark: boolean } {
  if (!bg) return dark ? { css: "radial-gradient(120% 90% at 50% 20%, #26282d 0%, #16171a 55%, #0d0d0f 100%)", dark } : { css: "radial-gradient(120% 90% at 50% 20%, #f4f5f8 0%, #e3e6ec 55%, #cfd3db 100%)", dark };
  const n = parseInt(bg.slice(1), 16);
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  const mix = (t: number, to: number) => `rgb(${[r, g, b].map((v) => Math.round(v + (to - v) * t)).join(" ")})`;
  const isDark = luminance(r, g, b) < 0.5;
  return { css: `radial-gradient(120% 90% at 50% 20%, ${mix(0.08, isDark ? 255 : 255)} 0%, ${bg} 55%, ${mix(0.14, 0)} 100%)`, dark: isDark };
}

const KEY = "coool.design.present";

export function loadPrefs(path: string): FilePrefs {
  try {
    return parsePrefs(JSON.parse(localStorage.getItem(KEY) ?? "{}"), path);
  } catch {
    return DEFAULTS;
  }
}

export function savePrefs(path: string, prefs: FilePrefs): void {
  try {
    const all = JSON.parse(localStorage.getItem(KEY) ?? "{}") as Record<string, FilePrefs>;
    all[path] = prefs;
    localStorage.setItem(KEY, JSON.stringify(all));
  } catch {
    // private mode or a full disk: the choice holds for this session
  }
}
