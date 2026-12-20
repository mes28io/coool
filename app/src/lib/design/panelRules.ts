// The Design panel's rules, pure (no DOM, no React) so node can test them: camera maths, which node a click means,
// what a paste sends, step labels, where a drag drops in an auto-layout. The panel (components/DesignPanel.tsx) only
// wires them to pointers and keys.

import { ancestors, childrenOf, isFramelike, subtree, within } from "./doc.ts";
import type { Box } from "./geometry.ts";
import type { Doc, DNode, Kind, Link, Op } from "./types.ts";

// ---------- camera ----------

/** `x`, `y`: the page point at the canvas's top-left; `zoom`: screen px per page px. */
export interface Camera {
  x: number;
  y: number;
  zoom: number;
}
export const MIN_ZOOM = 0.02;
export const MAX_ZOOM = 64;
export const clampZoom = (z: number) => Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, z));

export const toScreen = (c: Camera, px: number, py: number): [number, number] => [(px - c.x) * c.zoom, (py - c.y) * c.zoom];
export const toPage = (c: Camera, sx: number, sy: number): [number, number] => [sx / c.zoom + c.x, sy / c.zoom + c.y];

/** Zoom by `factor` keeping the page point under the screen point (`sx`, `sy`) where it is. */
export function zoomAt(c: Camera, sx: number, sy: number, factor: number): Camera {
  const zoom = clampZoom(c.zoom * factor);
  if (zoom === c.zoom) return c;
  const [px, py] = toPage(c, sx, sy);
  return { zoom, x: px - sx / zoom, y: py - sy / zoom };
}

/** Zoom to an absolute level around the screen point. */
export const zoomTo = (c: Camera, sx: number, sy: number, zoom: number): Camera => zoomAt(c, sx, sy, clampZoom(zoom) / c.zoom);

/** The camera that shows `box` (page coordinates) centred in `size`, with `pad` px around, never above `maxZoom`. */
export function fitCamera(box: Box | null, size: { w: number; h: number }, pad = 56, maxZoom = 2): Camera {
  if (!box || box.w <= 0 || box.h <= 0 || size.w <= 0 || size.h <= 0) return { x: -size.w / 2, y: -size.h / 2, zoom: 1 };
  const zoom = clampZoom(Math.min(maxZoom, Math.max(1, size.w - pad * 2) / box.w, Math.max(1, size.h - pad * 2) / box.h));
  return { zoom, x: box.x + box.w / 2 - size.w / 2 / zoom, y: box.y + box.h / 2 - size.h / 2 / zoom };
}

/** The camera at 100% with the middle of the view on the same page point. */
export function actualSize(c: Camera, size: { w: number; h: number }): Camera {
  return zoomTo(c, size.w / 2, size.h / 2, 1);
}

/** The visible part of the page. */
export const visibleRect = (c: Camera, size: { w: number; h: number }): Box => ({ x: c.x, y: c.y, w: size.w / c.zoom, h: size.h / c.zoom });

/** The next zoom stop above / below (a ladder people expect: 25, 50, 75, 100, 150, 200 ...). */
const STOPS = [0.02, 0.05, 0.1, 0.125, 0.25, 0.5, 0.75, 1, 1.5, 2, 3, 4, 6, 8, 16, 32, 64];
export function stepZoom(zoom: number, dir: 1 | -1): number {
  if (dir > 0) return STOPS.find((s) => s > zoom * 1.001) ?? MAX_ZOOM;
  for (let i = STOPS.length - 1; i >= 0; i--) if (STOPS[i] < zoom / 1.001) return STOPS[i];
  return MIN_ZOOM;
}

/** "100%", "12.5%", "6400%". */
export function zoomLabel(zoom: number): string {
  const p = zoom * 100;
  return `${p >= 100 ? Math.round(p) : +p.toFixed(1)}%`;
}

// ---------- selection: which node a click means ----------

const isPageId = (doc: Doc, id: string) => doc.pages.some((p) => p.id === id);

/** Hidden or locked on the way up (a locked frame keeps its children from being picked on the canvas, too). */
export function lockedOrHidden(doc: Doc, id: string): boolean {
  let at: string | undefined = id;
  for (let i = 0; at && doc.nodes[at] && i < 10_000; i++) {
    const n: DNode = doc.nodes[at];
    if (n.locked || n.visible === false) return true;
    at = n.parent;
  }
  return false;
}

/** The node itself, then its ancestors up to the top level (pages not included). */
const chain = (doc: Doc, id: string) => [id, ...ancestors(doc, id)];

/** Whether `parent` is a top-level frame (an artboard: its parent is a page). */
const isArtboard = (doc: Doc, id: string) => {
  const n = doc.nodes[id];
  return !!n && (n.type === "frame" || n.type === "component") && isPageId(doc, n.parent);
};

/** The default target for a hit: the node whose parent is a page or a top-level frame, found walking up from the hit. */
export function topTarget(doc: Doc, hit: string): string {
  for (const id of chain(doc, hit)) {
    const n = doc.nodes[id];
    if (!n) continue;
    if (isPageId(doc, n.parent) || isArtboard(doc, n.parent)) return id;
  }
  return hit;
}

/** The common parent of a selection, or null (mixed, empty). */
export function commonParent(doc: Doc, sel: string[]): string | null {
  const first = doc.nodes[sel[0]]?.parent;
  if (!first) return null;
  return sel.every((s) => doc.nodes[s]?.parent === first) ? first : null;
}

/**
 * What a click on `hits` (top-most first, locked and hidden already dropped) selects. `deep` (⌘): the top-most hit.
 * Otherwise: inside the scope of the current selection (its parent, when that is a node) the node directly under that
 * scope; else the node whose parent is a page or a top-level frame.
 */
export function resolveTarget(doc: Doc, hits: string[], selection: string[], deep = false): string | null {
  if (!hits.length) return null;
  if (deep) return hits[0];
  const scope = selection.length ? commonParent(doc, selection) : null;
  if (scope && doc.nodes[scope]) {
    for (const h of hits) {
      if (h === scope || !within(doc, h, scope)) continue;
      const c = chain(doc, h);
      const i = c.indexOf(scope);
      if (i > 0) return c[i - 1];
    }
  }
  return topTarget(doc, hits[0]);
}

/** A double-click: step into a container (select the child under the pointer), else the target itself. */
export function enterTarget(doc: Doc, hits: string[], selection: string[]): string | null {
  if (!hits.length) return null;
  const h = hits[0];
  const sel = selection.length === 1 ? selection[0] : null;
  const base = sel && h !== sel && within(doc, h, sel) ? sel : resolveTarget(doc, hits, selection);
  if (!base) return null;
  const n = doc.nodes[base];
  if (!n || h === base) return base;
  if (n.type === "frame" || n.type === "group" || n.type === "component" || n.type === "instance") {
    const c = chain(doc, h);
    const i = c.indexOf(base);
    if (i > 0) return c[i - 1];
  }
  return base;
}

/** The scope a marquee selects in: the selection's parent node, else the page. */
export function marqueeScope(doc: Doc, selection: string[], page: string): string {
  const p = selection.length ? commonParent(doc, selection) : null;
  return p && doc.nodes[p] ? p : page;
}

/** What a marquee selects: the scope's direct children among `touched` ids (visible, unlocked). */
export function marqueeTargets(doc: Doc, touched: string[], scope: string): string[] {
  const kids = new Set(childrenOf(doc, scope));
  return touched.filter((id) => kids.has(id) && !lockedOrHidden(doc, id));
}

/** The selection after a click: shift toggles, else replaces (null clears unless shift). */
export function clickSelection(selection: string[], target: string | null, shift: boolean): string[] {
  if (!target) return shift ? selection : [];
  if (!shift) return selection.length === 1 && selection[0] === target ? selection : [target];
  return selection.includes(target) ? selection.filter((s) => s !== target) : [...selection, target];
}

/** Escape: the parent of the selection (a node), else nothing. */
export function escapeSelection(doc: Doc, selection: string[]): string[] {
  const p = selection.length ? commonParent(doc, selection) : null;
  return p && doc.nodes[p] && !isPageId(doc, p) && !isArtboard(doc, p) ? [p] : [];
}

/** Drops ids that are gone. */
export const keepExisting = (doc: Doc, ids: string[]) => ids.filter((i) => doc.nodes[i]);

/** Selected nodes that aren't inside another selected node (moving both would move the inner one twice). */
export function outermost(doc: Doc, ids: string[]): string[] {
  return ids.filter((id) => !ancestors(doc, id).some((a) => ids.includes(a)));
}

// ---------- drawing a new box ----------

/** A box from two page points: shift keeps it square, option grows it from the first point. */
export function boxFromDrag(a: { x: number; y: number }, b: { x: number; y: number }, opts: { shift?: boolean; alt?: boolean } = {}): Box {
  let dx = b.x - a.x;
  let dy = b.y - a.y;
  if (opts.shift) {
    const m = Math.max(Math.abs(dx), Math.abs(dy));
    dx = Math.sign(dx || 1) * m;
    dy = Math.sign(dy || 1) * m;
  }
  if (opts.alt) return { x: a.x - Math.abs(dx), y: a.y - Math.abs(dy), w: Math.abs(dx) * 2, h: Math.abs(dy) * 2 };
  return { x: Math.min(a.x, a.x + dx), y: Math.min(a.y, a.y + dy), w: Math.abs(dx), h: Math.abs(dy) };
}

export type DrawTool = "frame" | "rect" | "ellipse" | "line" | "text";

/** The size a click (no drag) makes. */
export function clickSize(tool: DrawTool, preset?: { w: number; h: number }): { w: number; h: number } {
  if (tool === "frame") return preset ?? { w: 402, h: 874 };
  if (tool === "line") return { w: 100, h: 0 };
  if (tool === "text") return { w: 0, h: 0 };
  return { w: 100, h: 100 };
}

/** The new node's op: `box` in page coordinates, `parent` its parent (page id or a frame), `origin` the parent's page position. */
export function createOp(tool: DrawTool, id: string, parent: string, origin: { x: number; y: number }, box: Box, extra: Record<string, unknown> = {}): Op {
  const base: Op = { op: "create", type: tool, id, parent, x: round(box.x - origin.x), y: round(box.y - origin.y) };
  if (tool === "text") {
    const o: Op = { ...base, text: "Text", ...extra };
    if (box.w > 8) o.w = round(box.w);
    return o;
  }
  base.w = round(Math.max(1, box.w));
  base.h = tool === "line" ? round(box.h) : round(Math.max(1, box.h));
  return { ...base, ...extra };
}

export const TOOL_NOUN: Record<Kind | "image", string> = {
  frame: "Frame",
  group: "Group",
  rect: "Rectangle",
  ellipse: "Ellipse",
  line: "Line",
  text: "Text",
  image: "Image",
  component: "Component",
  instance: "Instance",
  vector: "Vector",
  boolean: "Boolean",
  slice: "Slice",
  variants: "Variants",
};

const round = (n: number) => Math.round(n * 100) / 100;

/** The top-most frame (not an instance or part of one) under a page point that isn't `exclude` or inside it. */
export function dropParent(doc: Doc, hits: string[], exclude: string[]): string | null {
  for (const h of hits) {
    const n = doc.nodes[h];
    if (!n || n.master || (n.type !== "frame" && n.type !== "component")) continue;
    if (exclude.some((e) => within(doc, h, e))) continue;
    return h;
  }
  return null;
}

// ---------- ids ----------

/** A fresh id for a node the panel creates (letters, digits, `-`, `_`), so the panel can select it at once. */
export function newId(doc: { nodes: Record<string, unknown> }, type: string, taken: Set<string> = new Set(), rand: () => number = Math.random): string {
  for (let i = 0; i < 50; i++) {
    const id = `${type}-${Math.floor(rand() * 36 ** 5).toString(36).padStart(5, "0")}`;
    if (!(id in doc.nodes) && !taken.has(id)) {
      taken.add(id);
      return id;
    }
  }
  const id = `${type}-${Date.now().toString(36)}`;
  taken.add(id);
  return id;
}

// ---------- copy and paste ----------

/** What ⌘C keeps: the subtrees as they were. */
export interface Clip {
  nodes: Record<string, DNode>;
  roots: string[];
  /** The roots' parents when copied. */
  parents: Record<string, string>;
}

/** The nodes ⌘C can keep: not the parts of an instance (they live in their component). */
export function copyable(doc: Doc, ids: string[]): string[] {
  return outermost(doc, ids).filter((i) => doc.nodes[i] && !doc.nodes[i].master);
}

export function copyNodes(doc: Doc, ids: string[]): Clip {
  const roots = copyable(doc, ids);
  const nodes: Record<string, DNode> = {};
  const parents: Record<string, string> = {};
  for (const r of roots) {
    parents[r] = doc.nodes[r].parent;
    for (const s of subtree(doc, r)) nodes[s] = doc.nodes[s];
  }
  return { nodes, roots, parents };
}

const SPEC_KEYS = [
  "name", "x", "y", "w", "h", "visible", "locked", "opacity", "fill", "stroke", "radius", "shadow", "clip", "constraints", "sizing", "absolute",
  "layout", "text", "font", "textStyle", "textSize", "src", "fit", "flip", "preset",
  // v2 fields (a duplicated vector keeps its paths, a copied shape its paints and effects)
  "fills", "strokes", "effects", "effectStyle", "blend", "smoothing", "paths", "winding", "grids", "gridStyle", "exports", "runs", "list", "minW", "maxW", "minH", "maxH",
  // v3 fields: a turned node stays turned, a boolean keeps its operation, variants/props/bindings/modes/links/exports ride along
  "rotation", "boolOp", "variant", "props", "bind", "modes", "links", "exports",
] as const;

/** An instance's own fields (never overrides, never taken from its component): they copy with it. */
const INSTANCE_OWN = ["rotation", "constraints", "absolute", "sizing", "minW", "maxW", "minH", "maxH", "props", "modes", "links", "exports"] as const;

const clone = <T,>(v: T): T => (v === undefined ? v : (JSON.parse(JSON.stringify(v)) as T));

/** Prototype links, with a target that is one of the copied frames pointed at its copy; other targets stay. */
function remapLinks(links: unknown, idMap?: Map<string, string>): unknown {
  if (!Array.isArray(links) || !idMap) return clone(links);
  return links.map((l) => (l && typeof l === "object" && typeof (l as Link).to === "string" && idMap.has((l as Link).to) ? { ...clone(l), to: idMap.get((l as Link).to) } : clone(l)));
}

/** One node (and its subtree) as a `create` spec (no ids: Rust generates them), or an `instance` op for an instance. */
export function specOf(nodes: Record<string, DNode>, id: string, parent: string, over?: { id?: string; x?: number; y?: number }, idMap?: Map<string, string>): Op | null {
  const n = nodes[id];
  if (!n || n.master) return null;
  if (n.type === "instance" && n.component) {
    const op: Op = { op: "instance", component: n.component, parent, x: over?.x ?? n.x, y: over?.y ?? n.y, name: n.name };
    if (over?.id) op.id = over.id;
    // Overrides ride along, by the component node they change.
    const ov: Record<string, Record<string, unknown>> = {};
    const walk = (cid: string) => {
      for (const k of nodes[cid]?.children ?? []) {
        const c = nodes[k];
        if (!c) continue;
        if (c.master && c.overrides?.length) {
          const props: Record<string, unknown> = {};
          for (const key of c.overrides) props[key] = (c as unknown as Record<string, unknown>)[key] ?? null;
          ov[c.master] = props;
        }
        walk(k);
      }
    };
    walk(id);
    if (Object.keys(ov).length) op.overrides = ov;
    for (const k of ["w", "h", "opacity", "visible", "locked"] as const) if (n.overrides?.includes(k)) op[k] = n[k];
    for (const k of INSTANCE_OWN) {
      const v = n[k];
      if (v !== undefined) op[k] = k === "links" ? remapLinks(v, idMap) : clone(v);
    }
    if (op.overrides) op.overrides = clone(op.overrides);
    return op;
  }
  if (n.type === "component") {
    // A copied component pastes as an instance of it.
    const op: Op = { op: "instance", component: id, parent, x: over?.x ?? n.x, y: over?.y ?? n.y };
    if (over?.id) op.id = over.id;
    return op;
  }
  const op: Op = { op: "create", type: n.type, parent };
  if (over?.id) op.id = over.id;
  for (const k of SPEC_KEYS) {
    const v = n[k as keyof DNode];
    if (v !== undefined) op[k] = k === "links" ? remapLinks(v, idMap) : clone(v);
  }
  if (over?.x !== undefined) op.x = over.x;
  if (over?.y !== undefined) op.y = over.y;
  const kids = (n.children ?? []).map((c) => specOf(nodes, c, id, undefined, idMap)).filter((s): s is Op => !!s);
  if (kids.length) {
    // Children are nested specs (no `parent`: the parent just made).
    op.children = kids.map((k) => {
      const { parent: _p, ...rest } = k;
      return rest.op === "instance" ? { ...rest, op: "create", type: "instance" } : rest;
    });
  }
  return op;
}

/** Where a paste goes: the one selected frame, else where the first copy came from (when it is still there), else the page. */
export function pasteParent(doc: Doc, clip: Clip, selection: string[], page: string): { parent: string; over: boolean } {
  if (selection.length === 1) {
    const n = doc.nodes[selection[0]];
    // Into a selected frame, unless that frame is what was copied (⌘D, or ⌘C ⌘V on it): then beside it, as in Figma.
    if (n && !n.master && n.type !== "instance" && isFramelike(n) && !clip.roots.includes(selection[0])) return { parent: selection[0], over: clip.roots.some((r) => clip.parents[r] === selection[0]) };
  }
  const from = clip.parents[clip.roots[0]];
  if (from && (doc.nodes[from] ? !doc.nodes[from].master && doc.nodes[from].type !== "instance" : isPageId(doc, from))) return { parent: from, over: true };
  return { parent: page, over: false };
}

/** The create ops of a paste (one batch), and the new roots' ids. `rand` makes ids testable. */
export function pasteOps(doc: Doc, clip: Clip, parent: string, over: boolean, offset = 16, rand: () => number = Math.random): { ops: Op[]; ids: string[] } {
  const ops: Op[] = [];
  const ids: string[] = [];
  const taken = new Set<string>();
  // Every copy's id first, so links between copied frames can point at the copies.
  const idMap = new Map<string, string>();
  for (const r of clip.roots) {
    const n = clip.nodes[r];
    if (n) idMap.set(r, newId(doc, n.type === "component" ? "instance" : n.type, taken, rand));
  }
  for (const r of clip.roots) {
    const n = clip.nodes[r];
    const id = idMap.get(r);
    if (!n || !id) continue;
    const op = specOf(clip.nodes, r, parent, { id, x: n.x + (over ? offset : 0), y: n.y + (over ? offset : 0) }, idMap);
    if (!op) continue;
    ops.push(op);
    ids.push(id);
  }
  return { ops, ids };
}

// ---------- labels ----------

const layers = (n: number) => `${n} layer${n === 1 ? "" : "s"}`;

/** "Move Card", "Move 2 layers". */
export function stepLabel(verb: string, names: string[]): string {
  if (names.length === 1) return `${verb} ${names[0] || "layer"}`;
  return `${verb} ${layers(names.length)}`;
}
export const addLabel = (kind: Kind | "image") => `Add ${TOOL_NOUN[kind]}`;
export const nameOfNode = (doc: Doc, id: string) => doc.nodes[id]?.name?.trim() || TOOL_NOUN[doc.nodes[id]?.type ?? "rect"] || id;
export const namesOf = (doc: Doc, ids: string[]) => ids.map((i) => nameOfNode(doc, i));

/** The label an agent's outline carries: "Claude · Added 4 layers". */
export function touchLabel(author: string, label: string | undefined, count: number): string {
  const l = label?.trim() || `Changed ${layers(count)}`;
  return `${author} · ${l}`;
}

// ---------- auto-layout drops ----------

/** Where a dragged node lands among an auto-layout parent's other children: how many centres lie before the pointer. */
export function layoutDropIndex(rects: Box[], dir: "row" | "column", pos: number): number {
  let i = 0;
  for (const r of rects) {
    const c = dir === "row" ? r.x + r.w / 2 : r.y + r.h / 2;
    if (c < pos) i++;
  }
  return i;
}

/** The insertion line in page coordinates: across the parent, between the neighbours at `index`. */
export function insertionLine(rects: Box[], index: number, dir: "row" | "column", parent: Box): { x1: number; y1: number; x2: number; y2: number } {
  const prev = rects[index - 1];
  const next = rects[index];
  if (dir === "row") {
    const x = prev && next ? (prev.x + prev.w + next.x) / 2 : prev ? prev.x + prev.w + 2 : next ? next.x - 2 : parent.x + 8;
    return { x1: x, y1: parent.y + 4, x2: x, y2: parent.y + parent.h - 4 };
  }
  const y = prev && next ? (prev.y + prev.h + next.y) / 2 : prev ? prev.y + prev.h + 2 : next ? next.y - 2 : parent.y + 8;
  return { x1: parent.x + 4, y1: y, x2: parent.x + parent.w - 4, y2: y };
}

/** The index a layer moves to for forward / backward (one step among its siblings), or null at the end. */
export function stackIndex(doc: Doc, id: string, dir: 1 | -1): number | null {
  const n = doc.nodes[id];
  if (!n) return null;
  const sibs = childrenOf(doc, n.parent);
  const i = sibs.indexOf(id);
  const to = i + dir;
  return i < 0 || to < 0 || to >= sibs.length ? null : to;
}

// ---------- the inspector's values ----------

/** The value the selection shares, or `mixed`. */
export function shared<T>(values: T[]): { mixed: boolean; value: T | undefined } {
  if (!values.length) return { mixed: false, value: undefined };
  const first = JSON.stringify(values[0]);
  return values.every((v) => JSON.stringify(v) === first) ? { mixed: false, value: values[0] } : { mixed: true, value: undefined };
}

/** A hex colour typed by the person → `#RRGGBB[AA]` upper-case, or null when it isn't one. */
export function parseHex(s: string): string | null {
  const t = s.trim().replace(/^#?/, "#");
  if (!/^#([0-9a-f]{3}|[0-9a-f]{6}|[0-9a-f]{8})$/i.test(t)) return null;
  const h = t.slice(1);
  const full = h.length === 3 ? h.split("").map((c) => c + c).join("") : h;
  return `#${full.toUpperCase()}`;
}

/** A number field's text → a number, or null. Accepts "12", "12.5", "-3", and "12px". */
export function parseNum(s: string): number | null {
  const t = s.trim().replace(/px$/i, "");
  if (!t || !/^-?\d*\.?\d+$/.test(t)) return null;
  const n = Number(t);
  return Number.isFinite(n) ? n : null;
}

/** A number as a field shows it (up to 2 decimals, no trailing zeros). */
export const fmtNum = (n: number) => String(Math.round(n * 100) / 100);

/** A layer's row list: the page's tree flattened with depth, skipping what is under a collapsed node. */
export interface Row {
  id: string;
  depth: number;
  /** An instance's children (or deeper): shown dimmed. */
  dim: boolean;
  hasKids: boolean;
}
export function layerRows(doc: Doc, page: string, collapsed: Set<string>): Row[] {
  const out: Row[] = [];
  const walk = (ids: string[], depth: number, dim: boolean) => {
    // The layers list shows the top-most layer first: the reverse of paint order.
    for (let i = ids.length - 1; i >= 0; i--) {
      const id = ids[i];
      const n = doc.nodes[id];
      if (!n) continue;
      const kids = n.children ?? [];
      out.push({ id, depth, dim, hasKids: kids.length > 0 });
      if (kids.length && !collapsed.has(id)) walk(kids, depth + 1, dim || n.type === "instance");
    }
  };
  walk(childrenOf(doc, page), 0, false);
  return out;
}

/** Where a layer row drop lands: the new parent and `index` among its children in paint order (rows are shown reversed). */
export function rowDrop(doc: Doc, moving: string, overId: string, where: "above" | "inside" | "below"): { parent: string; index: number } | null {
  const over = doc.nodes[overId];
  if (!over || moving === overId || within(doc, overId, moving)) return null;
  if (where === "inside" && (over.type === "frame" || over.type === "group" || over.type === "component") && !over.master) {
    const n = over.children?.length ?? 0;
    return { parent: overId, index: doc.nodes[moving]?.parent === overId ? n - 1 : n };
  }
  const sibs = childrenOf(doc, over.parent);
  let index = sibs.indexOf(overId);
  if (index < 0) return null;
  // Shown reversed: above a row is later in paint order.
  if (where === "above") index += 1;
  // The node leaves its old place first.
  if (doc.nodes[moving]?.parent === over.parent && sibs.indexOf(moving) < index) index -= 1;
  return { parent: over.parent, index };
}

// ---------- keyboard selection (Enter, ⇧Enter, Tab, ⇧Tab), as in Figma ----------

/** Enter: the selected containers' children (one level down); nothing to enter keeps the selection. */
export function childSelection(doc: Doc, selection: string[]): string[] {
  const kids = selection.flatMap((id) => (doc.nodes[id]?.master ? [] : (doc.nodes[id]?.children ?? []))).filter((k) => doc.nodes[k] && doc.nodes[k].visible !== false);
  return kids.length ? kids : selection;
}

/** ⇧Enter: the parents of the selection (pages are not layers: a top-level layer stays selected). */
export function parentSelection(doc: Doc, selection: string[]): string[] {
  const out: string[] = [];
  for (const id of selection) {
    const p = doc.nodes[id]?.parent;
    const to = p && doc.nodes[p] ? p : id;
    if (!out.includes(to)) out.push(to);
  }
  return out;
}

/** Tab / ⇧Tab: the next or previous sibling of the (first) selected layer, wrapping around; `page` for top-level ones. */
export function siblingSelection(doc: Doc, page: string, selection: string[], back: boolean): string[] {
  const id = selection[0];
  if (!id || !doc.nodes[id]) return selection;
  const p = doc.nodes[id].parent;
  const sibs = childrenOf(doc, p && doc.nodes[p] ? p : page).filter((s) => doc.nodes[s]);
  const i = sibs.indexOf(id);
  if (i < 0 || sibs.length < 2) return selection;
  return [sibs[(i + (back ? -1 : 1) + sibs.length) % sibs.length]];
}

/** Selector for focus that uses Enter and Tab itself (buttons, links, menus, tabs, switches, fields): layer navigation leaves those keys alone. */
export const OWN_ENTER_TAB = "button, a, summary, select, input, textarea, [role='button'], [role='menuitem'], [role='tab'], [role='option'], [role='checkbox'], [role='switch'], [role='radio'], [role='slider'], [role='link'], [role='combobox'], [role='listbox'], [role='menu']";

/**
 * Enter / ⇧Enter / Tab / ⇧Tab on the canvas: Enter goes down into the selection, ⇧Enter up to its parent, Tab and ⇧Tab to the next
 * or previous sibling. A lone text layer's plain Enter edits it instead. Null (not ours) when focus is on an element that uses the key.
 */
export function layerNavKey(doc: Doc, page: string, selection: string[], key: string, shift: boolean, onOwnKeys: boolean): { select: string[] } | { edit: string } | null {
  if (onOwnKeys || !selection.length) return null;
  if (key === "Enter") {
    if (selection.length === 1 && !shift && doc.nodes[selection[0]]?.type === "text") return { edit: selection[0] };
    return { select: shift ? parentSelection(doc, selection) : childSelection(doc, selection) };
  }
  if (key === "Tab") return { select: siblingSelection(doc, page, selection, shift) };
  return null;
}

/** The innermost frame (or component) under a page point that can take a new child, with its top-left on the page. */
export function frameAt(doc: Doc, parent: string, x: number, y: number, ox = 0, oy = 0, avoid?: string): { id: string; x: number; y: number } | null {
  const kids = childrenOf(doc, parent);
  for (let i = kids.length - 1; i >= 0; i--) {
    const id = kids[i];
    const n = doc.nodes[id];
    if (!n || n.visible === false || n.master || id === avoid || (n.type !== "frame" && n.type !== "component") || n.rotation) continue;
    const fx = ox + n.x;
    const fy = oy + n.y;
    if (x < fx || y < fy || x > fx + n.w || y > fy + n.h) continue;
    return frameAt(doc, id, x, y, fx, fy, avoid) ?? { id, x: fx, y: fy };
  }
  return null;
}
