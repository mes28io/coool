// Paints on the canvas: a paint (colour, gradient, picture) becomes a fill or stroke style. The geometry (where a
// gradient's handles land, which part of a picture shows) is pure and tested in paint.test.ts.

import { colorAt, paintObj, rgba } from "./doc.ts";
import type { Doc, BlendMode, Paint, PaintObj, Stop, Stroke } from "./types.ts";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}
type Img = CanvasImageSource & { naturalWidth: number; naturalHeight: number };
export type Style = string | CanvasGradient | CanvasPattern;

// ---------- colours and blends ----------

/** A colour the canvas takes, resolved for node `at` (styles and variables by its modes); null when it isn't one. */
export function cssAt(doc: Doc, at: string | null, c: string | undefined | null): string | null {
  if (!c) return null;
  const hex = c.startsWith("#") && c.length === 7 ? c : colorAt(doc, at, c);
  if (!hex) return null;
  if (hex.length === 7 && hex[0] === "#") return hex;
  const v = rgba(hex);
  if (!v) return null;
  return v[3] >= 1 ? `rgb(${v[0]}, ${v[1]}, ${v[2]})` : `rgba(${v[0]}, ${v[1]}, ${v[2]}, ${+v[3].toFixed(3)})`;
}

/** The composite operation for a blend mode (the CSS names map 1:1; normal and pass-through are source-over). */
export function blendOp(b: BlendMode | undefined | null): GlobalCompositeOperation {
  return !b || b === "normal" || b === "pass-through" ? "source-over" : (b as GlobalCompositeOperation);
}

/** A paint list as objects, the visible ones only. */
export const visiblePaints = (list: Paint[] | undefined): PaintObj[] => (list ?? []).map(paintObj).filter((p) => p.visible !== false);
/** A stroke's paint part. */
export const strokePaint = (s: Stroke): PaintObj => ({ ...s, type: s.type ?? "solid" });

// ---------- gradient geometry ----------

export interface GradGeom {
  kind: "linear" | "radial" | "angular";
  /** Linear: start and end; radial and angular: the centre in (x0, y0). */
  x0: number;
  y0: number;
  x1: number;
  y1: number;
  /** Radial: the radius (the distance from the centre to the edge handle). */
  r: number;
  /** Angular: the angle of the first stop, radians. */
  angle: number;
}

/** Where a gradient's handles (fractions of the box) land on the canvas. */
export function gradientGeom(p: Pick<PaintObj, "type" | "from" | "to">, b: Rect): GradGeom {
  const kind = p.type === "radial" ? "radial" : p.type === "angular" ? "angular" : "linear";
  const from = p.from ?? (kind === "linear" ? [0.5, 0] : [0.5, 0.5]);
  const to = p.to ?? (kind === "linear" ? [0.5, 1] : [1, 0.5]);
  const x0 = b.x + from[0] * b.w;
  const y0 = b.y + from[1] * b.h;
  const x1 = b.x + to[0] * b.w;
  const y1 = b.y + to[1] * b.h;
  return { kind, x0, y0, x1, y1, r: Math.max(0.001, Math.hypot(x1 - x0, y1 - y0)), angle: Math.atan2(y1 - y0, x1 - x0) };
}

/** The stops sorted and clamped to 0..1. */
export function sortedStops(stops: Stop[] | undefined): Stop[] {
  return [...(stops ?? [])].map((s) => ({ at: Math.max(0, Math.min(1, s.at)), color: s.color })).sort((a, b) => a.at - b.at);
}

// ---------- picture geometry ----------

export interface ImgRect {
  sx: number;
  sy: number;
  sw: number;
  sh: number;
  dx: number;
  dy: number;
  dw: number;
  dh: number;
}
export type Fit = "fill" | "fit" | "crop" | "tile" | "stretch";

/**
 * Which part of a picture (iw × ih) shows where in the box. `fill` covers the box (the overflow is cut from the
 * source), `fit` shows all of it inside the box, `crop` stretches the cropped fractions over the box, `stretch`
 * the whole picture. `tile` is drawn through a pattern (see `tileMatrix`); it answers like `fill`.
 */
export function imageRect(fit: Fit, b: Rect, iw: number, ih: number, crop?: [number, number, number, number]): ImgRect {
  if (fit === "crop" && crop) {
    const [cx, cy, cw, ch] = crop;
    return { sx: cx * iw, sy: cy * ih, sw: Math.max(1e-6, cw * iw), sh: Math.max(1e-6, ch * ih), dx: b.x, dy: b.y, dw: b.w, dh: b.h };
  }
  if (fit === "stretch") return { sx: 0, sy: 0, sw: iw, sh: ih, dx: b.x, dy: b.y, dw: b.w, dh: b.h };
  if (fit === "fit") {
    const s = Math.min(b.w / iw, b.h / ih);
    const dw = iw * s;
    const dh = ih * s;
    return { sx: 0, sy: 0, sw: iw, sh: ih, dx: b.x + (b.w - dw) / 2, dy: b.y + (b.h - dh) / 2, dw, dh };
  }
  const s = Math.max(b.w / iw, b.h / ih);
  const sw = b.w / s;
  const sh = b.h / s;
  return { sx: (iw - sw) / 2, sy: (ih - sh) / 2, sw, sh, dx: b.x, dy: b.y, dw: b.w, dh: b.h };
}

/** The pattern transform of a tiled picture: it starts at the box's top-left, one image px is `scale` canvas units. */
export function tileMatrix(b: Rect, scale: number | undefined): [number, number, number, number, number, number] {
  const s = scale && scale > 0 ? scale : 1;
  return [s, 0, 0, s, b.x, b.y];
}

// ---------- canvas styles ----------

export interface PaintEnv {
  doc: Doc;
  id: string;
  assets: (src: string) => Img | null | undefined;
}

/** The fill or stroke style of a paint over box `b`; null for a picture (drawn with `drawPicture`) or nothing to paint. */
export function styleOf(c: CanvasRenderingContext2D, pe: PaintEnv, p: PaintObj, b: Rect): Style | null {
  if (p.type === "solid") return cssAt(pe.doc, pe.id, p.color);
  if (p.type === "image") {
    if (p.fit !== "tile" || !p.src) return null;
    const img = pe.assets(p.src);
    const pat = img ? c.createPattern(img as CanvasImageSource, "repeat") : null;
    pat?.setTransform(new DOMMatrix(tileMatrix(b, p.scale)));
    return pat;
  }
  const stops = sortedStops(p.stops)
    .map((s) => ({ at: s.at, color: cssAt(pe.doc, pe.id, s.color) }))
    .filter((s): s is { at: number; color: string } => !!s.color);
  if (!stops.length) return null;
  if (stops.length === 1) return stops[0].color;
  const g = gradientGeom(p, b);
  const grad = g.kind === "linear" ? c.createLinearGradient(g.x0, g.y0, g.x1, g.y1) : g.kind === "radial" ? c.createRadialGradient(g.x0, g.y0, 0, g.x0, g.y0, g.r) : c.createConicGradient(g.angle, g.x0, g.y0);
  for (const s of stops) grad.addColorStop(s.at, s.color);
  return grad;
}

/** Draws a (non-tiled) picture paint into box `b`; the caller clips to the shape. False while the picture loads. */
export function drawPicture(c: CanvasRenderingContext2D, pe: PaintEnv, p: PaintObj, b: Rect): boolean {
  const img = p.src ? pe.assets(p.src) : null;
  if (!img) return false;
  const r = imageRect(p.fit ?? "fill", b, img.naturalWidth || 1, img.naturalHeight || 1, p.crop);
  c.imageSmoothingQuality = "high";
  c.drawImage(img as CanvasImageSource, r.sx, r.sy, r.sw, r.sh, r.dx, r.dy, r.dw, r.dh);
  return true;
}

// ---------- pictures as strokes ----------

export interface PatternSpec {
  /** The offscreen canvas size in device px. */
  pw: number;
  ph: number;
  /** Pattern transform: offscreen px → canvas units (the box's corner and size). */
  matrix: [number, number, number, number, number, number];
}

/** The offscreen raster a picture stroke is painted from: the box at `k` px per unit (capped), mapped back onto the box. */
export function patternSpec(b: Rect, k: number, cap = 4096): PatternSpec {
  const f = Math.min(Math.max(k, 0.01), cap / Math.max(b.w, b.h, 1));
  const pw = Math.max(1, Math.ceil(b.w * f));
  const ph = Math.max(1, Math.ceil(b.h * f));
  return { pw, ph, matrix: [b.w / pw, 0, 0, b.h / ph, b.x, b.y] };
}

/**
 * A stroke style from a picture paint: tiled pictures are patterns already; the rest is drawn once into an offscreen
 * the size of the box (same fit and crop as a fill) and used as a pattern over it. Null while the picture loads.
 */
export function imageStyle(c: CanvasRenderingContext2D, pe: PaintEnv, p: PaintObj, b: Rect, k: number): Style | null {
  if (p.type !== "image") return null;
  if (p.fit === "tile") return styleOf(c, pe, p, b);
  if (!p.src || !(b.w > 0) || !(b.h > 0)) return null;
  const spec = patternSpec(b, k);
  const off = document.createElement("canvas");
  off.width = spec.pw;
  off.height = spec.ph;
  const oc = off.getContext("2d");
  if (!oc) return null;
  oc.scale(spec.pw / b.w, spec.ph / b.h);
  oc.translate(-b.x, -b.y);
  if (!drawPicture(oc, pe, p, b)) return null;
  const pat = c.createPattern(off, "no-repeat");
  pat?.setTransform(new DOMMatrix(spec.matrix));
  return pat;
}
