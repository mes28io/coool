// Reading a design document in the panel: absolute boxes, the draw list, paints and fonts. Pure (no DOM), tested in
// doc.test.ts. Mirrors the read side of crates/core/src/design/model.rs.

import { rotAbout, mul } from "./xf.ts";
import type { Mat } from "./xf.ts";
import type { Change, Doc, DNode, Effect, Font, FontR, Grid, Paint, PaintObj, Stroke } from "./types.ts";

export const DEFAULT_FAMILY = "system-ui";

export const isContainer = (n: DNode) => n.type === "frame" || n.type === "group" || n.type === "component" || n.type === "instance" || n.type === "boolean" || n.type === "variants";
export const isFramelike = (n: DNode) => n.type === "frame" || n.type === "component" || n.type === "instance" || n.type === "variants";
export const clips = (n: DNode) => n.clip ?? (isFramelike(n) && n.type !== "variants");
export const visible = (n: DNode) => n.visible !== false;

/** The node's top-left on its page. */
export function absOf(doc: Doc, id: string): { x: number; y: number } {
  let x = 0;
  let y = 0;
  let at: string | undefined = id;
  let steps = 0;
  while (at && doc.nodes[at] && steps++ < 10_000) {
    const n: DNode = doc.nodes[at];
    x += n.x;
    y += n.y;
    at = n.parent;
  }
  return { x, y };
}

/** The page a node is on. */
export function pageOf(doc: Doc, id: string): string | null {
  let at = id;
  for (let i = 0; i < 10_000; i++) {
    if (doc.pages.some((p) => p.id === at)) return at;
    const n = doc.nodes[at];
    if (!n) return null;
    at = n.parent;
  }
  return null;
}

/** Whether `a` is `b` or inside it. */
export function within(doc: Doc, a: string, b: string): boolean {
  let at: string | undefined = a;
  for (let i = 0; at && i < 10_000; i++) {
    if (at === b) return true;
    at = doc.nodes[at]?.parent;
  }
  return false;
}

/** `id` and everything under it, parents first. */
export function subtree(doc: Doc, id: string): string[] {
  const out: string[] = [];
  const stack = [id];
  while (stack.length) {
    const i = stack.pop()!;
    const n = doc.nodes[i];
    if (!n) continue;
    out.push(i);
    const kids = n.children ?? [];
    for (let k = kids.length - 1; k >= 0; k--) stack.push(kids[k]);
  }
  return out;
}

export function childrenOf(doc: Doc, id: string): string[] {
  return doc.nodes[id]?.children ?? doc.pages.find((p) => p.id === id)?.children ?? [];
}

/** The ancestors of `id`, nearest first (pages not included). */
export function ancestors(doc: Doc, id: string): string[] {
  const out: string[] = [];
  let at = doc.nodes[id]?.parent;
  for (let i = 0; at && doc.nodes[at] && i < 10_000; i++) {
    out.push(at);
    at = doc.nodes[at].parent;
  }
  return out;
}

/** A colour string as `#…` (`@style` resolved, `$variable` in its collection's first mode), or null. */
export function paint(doc: Doc, p: string | undefined | null): string | null {
  return colorAt(doc, null, p);
}

/** A colour string resolved for node `at`: its nearest ancestor's `modes` pick a variable's value. */
export function colorAt(doc: Doc, at: string | null, p: string | undefined | null, depth = 0): string | null {
  if (!p || depth > 8) return null;
  if (p.startsWith("@")) return doc.styles.colors?.find((c) => c.id === p.slice(1))?.value ?? null;
  if (p.startsWith("$")) {
    const id = p.slice(1);
    for (const col of doc.variables ?? []) {
      const v = col.vars.find((x) => x.id === id);
      if (!v) continue;
      const mode = (at && modeAt(doc, at, col.id)) || col.modes[0]?.id;
      const val = (mode !== undefined ? v.values[mode] : undefined) ?? Object.values(v.values)[0];
      return typeof val === "string" ? (val.startsWith("$") || val.startsWith("@") ? colorAt(doc, at, val, depth + 1) : val) : null;
    }
    return null;
  }
  return p;
}

/** The mode the node or its nearest ancestor picks for a variable collection. */
export function modeAt(doc: Doc, id: string, collection: string): string | null {
  let at: string | undefined = id;
  for (let i = 0; at && i < 4096; i++) {
    const n: DNode | undefined = doc.nodes[at];
    if (!n) return null;
    const m = n.modes?.[collection];
    if (m) return m;
    at = n.parent;
  }
  return null;
}

/** A paint as an object. */
export function paintObj(p: Paint): PaintObj {
  return typeof p === "string" ? { type: "solid", color: p } : p;
}

/** The first visible solid fill's colour string (the v1 "fill"). */
export function fillColor(n: DNode): string | undefined {
  for (const f of n.fills ?? []) {
    const o = paintObj(f);
    if (o.visible !== false && o.type === "solid" && o.color) return o.color;
  }
  return undefined;
}

/** The first visible stroke, or null. */
export function firstStroke(n: DNode): Stroke | null {
  return (n.strokes ?? []).find((s) => s.visible !== false) ?? null;
}

/** The node's effects: its own, else its effect style's. */
export function effectsOf(doc: Doc, n: DNode): Effect[] {
  if (n.effects?.length) return n.effects;
  return (n.effectStyle && doc.styles.effects?.find((s) => s.id === n.effectStyle)?.effects) || [];
}

/** The node's layout grids: its own, else its grid style's. */
export function gridsOf(doc: Doc, n: DNode): Grid[] {
  if (n.grids?.length) return n.grids;
  return (n.gridStyle && doc.styles.grids?.find((s) => s.id === n.gridStyle)?.grids) || [];
}

/** `#RGB`, `#RRGGBB`, `#RRGGBBAA` → [r, g, b, a 0..1]. */
export function rgba(hex: string): [number, number, number, number] | null {
  const h = hex.replace(/^#/, "");
  if (!/^([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(h)) return null;
  const full = h.length === 3 ? h.split("").map((c) => c + c).join("") : h;
  const v = (i: number) => parseInt(full.slice(i, i + 2), 16);
  return [v(0), v(2), v(4), full.length === 8 ? v(6) / 255 : 1];
}

/** A colour the canvas takes (`rgba(…)` for colours with alpha). */
export function css(doc: Doc, p: string | undefined | null): string | null {
  const c = paint(doc, p);
  if (!c) return null;
  const v = rgba(c);
  if (!v) return null;
  return v[3] >= 1 ? c.slice(0, 7) : `rgba(${v[0]}, ${v[1]}, ${v[2]}, ${+v[3].toFixed(3)})`;
}

/** The node's font: its own fields over its text style's over the defaults. */
export function fontOf(doc: Doc, n: DNode): FontR {
  const st: Font = (n.textStyle && doc.styles.text?.find((t) => t.id === n.textStyle)?.font) || {};
  const f: Font = { ...st, ...stripUndef(n.font ?? {}) };
  const size = Math.min(2000, Math.max(1, f.size ?? 16));
  return {
    family: f.family ?? DEFAULT_FAMILY,
    size,
    weight: f.weight ?? 400,
    italic: f.italic ?? false,
    lineHeight: f.lineHeight ?? Math.round(size * 1.25),
    letterSpacing: f.letterSpacing ?? 0,
    align: f.align ?? "left",
    decoration: f.decoration ?? "none",
    case: f.case ?? "none",
    paragraphSpacing: f.paragraphSpacing ?? 0,
  };
}

function stripUndef<T extends object>(o: T): Partial<T> {
  const out: Partial<T> = {};
  for (const [k, v] of Object.entries(o)) if (v !== undefined && v !== null) (out as Record<string, unknown>)[k] = v;
  return out;
}

/** The CSS font string for the canvas. */
export function cssFont(f: FontR, scale = 1): string {
  const fam = f.family === DEFAULT_FAMILY ? `system-ui, -apple-system, "Helvetica Neue", sans-serif` : `"${f.family.replace(/"/g, "")}", system-ui, sans-serif`;
  return `${f.italic ? "italic " : ""}${Math.round(f.weight)} ${f.size * scale}px ${fam}`;
}

/** The radius as four corners. */
export function corners(n: DNode): [number, number, number, number] {
  const r = n.radius;
  if (r === undefined) return [0, 0, 0, 0];
  return typeof r === "number" ? [r, r, r, r] : r;
}

/** One entry of the flat draw list: a node's absolute box, in paint order (parents before children). */
export interface Item {
  id: string;
  n: DNode;
  x: number;
  y: number;
  w: number;
  h: number;
  /** Nesting depth on the page (top-level = 0). */
  depth: number;
  /** The clip box in force (an ancestor frame's), or null. */
  clip: { x: number; y: number; w: number; h: number } | null;
  /** Hidden itself or under a hidden ancestor. */
  hidden: boolean;
  /**
   * Rotation: x, y, w, h are the node's box in "virtual" coordinates (its ancestors' offsets summed, rotations
   * ignored); `xf` maps those to the page (null when neither the node nor an ancestor is rotated), `pxf` is the same
   * for its parent. A child that isn't itself rotated shares its parent's `xf` object.
   */
  xf?: Mat | null;
  pxf?: Mat | null;
  /** The matrix of the frame `clip` belongs to (the clip box is in that frame's virtual coordinates). */
  clipXf?: Mat | null;
}

/** The page's nodes as a flat list in paint order, with absolute boxes. */
export function drawList(doc: Doc, page: string): Item[] {
  const out: Item[] = [];
  const p = doc.pages.find((x) => x.id === page);
  if (!p) return out;
  const walk = (id: string, ox: number, oy: number, depth: number, clip: Item["clip"], clipXf: Mat | null, hidden: boolean, pxf: Mat | null) => {
    const n = doc.nodes[id];
    if (!n) return;
    const x = ox + n.x;
    const y = oy + n.y;
    const h = hidden || !visible(n);
    const xf: Mat | null = n.rotation ? mul(pxf ?? [1, 0, 0, 1, 0, 0], rotAbout(x + n.w / 2, y + n.h / 2, n.rotation)) : pxf;
    out.push({ id, n, x, y, w: n.w, h: n.h, depth, clip, hidden: h, xf, pxf, clipXf });
    const kids = n.children;
    if (!kids?.length) return;
    let c = clip;
    let cx = clipXf;
    if (clips(n) && isFramelike(n)) {
      const box = { x, y, w: n.w, h: n.h };
      // Clips in different turned frames can't be intersected as boxes: the inner one stands.
      c = clip && clipXf === xf ? intersect(clip, box) : box;
      cx = xf;
    }
    for (const k of kids) walk(k, x, y, depth + 1, c, cx, h, xf);
  };
  for (const c of p.children) walk(c, 0, 0, 0, null, null, false, null);
  return out;
}

export function intersect(a: Item["clip"], b: NonNullable<Item["clip"]>): NonNullable<Item["clip"]> {
  if (!a) return b;
  const x = Math.max(a.x, b.x);
  const y = Math.max(a.y, b.y);
  return { x, y, w: Math.max(0, Math.min(a.x + a.w, b.x + b.w) - x), h: Math.max(0, Math.min(a.y + a.h, b.y + b.h) - y) };
}

/** A step's change applied to the panel's copy (returns a new document; untouched nodes keep their objects). */
export function applyChange(doc: Doc, c: Change): Doc {
  const nodes = { ...doc.nodes };
  for (const [id, n] of Object.entries(c.nodes)) {
    if (n) nodes[id] = n;
    else delete nodes[id];
  }
  return { ...doc, nodes, pages: c.pages ?? doc.pages, styles: c.styles ?? doc.styles, variables: c.variables ?? doc.variables, comments: c.comments ?? doc.comments };
}

/** Lines of a text wrapped at `width` with `measure` (the canvas's measureText in the panel). */
export function wrapText(text: string, width: number | null, measure: (s: string) => number): string[] {
  const out: string[] = [];
  for (const para of text.split("\n")) {
    if (width === null) {
      out.push(para);
      continue;
    }
    let line = "";
    for (const word of para.split(" ")) {
      const next = line ? `${line} ${word}` : word;
      if (!line || measure(next) <= width + 0.5) {
        line = next;
        continue;
      }
      out.push(line);
      line = word;
    }
    out.push(line);
  }
  return out;
}

/** The project-relative path of a design file from a name ("home" → design/home.coool-design.json). */
export function relOf(name: string): string {
  const clean = name.trim().replace(/\.coool-design\.json$/, "").replace(/[^A-Za-z0-9 _-]+/g, "-").replace(/\s+/g, "-").replace(/^-+|-+$/g, "").toLowerCase();
  return `design/${clean || "main"}.coool-design.json`;
}

/** "design/home.coool-design.json" → "home". */
export function nameOf(rel: string): string {
  return rel.replace(/^.*\//, "").replace(/\.coool-design\.json$/, "");
}

/** The first visible drop shadow as v1 read it ({x, y, blur, color}), or undefined. */
export function dropShadow(n: DNode): { x: number; y: number; blur: number; color: string } | undefined {
  const e = (n.effects ?? []).find((e) => e.type === "drop-shadow" && e.visible !== false);
  return e ? { x: e.x ?? 0, y: e.y ?? 0, blur: e.blur ?? 0, color: e.color ?? "#00000033" } : undefined;
}
