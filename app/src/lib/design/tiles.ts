// Tiled scene cache (APP_SPEC "Rendering and quality"). While the camera pans or zooms, the scene is drawn once into
// 512 × 512 device-pixel tiles at the nearest zoom bucket (powers of √2) and moving the camera only blits tiles. An
// edit drops just the tiles its old and new boxes touch. Between buckets the tiles are scaled a little; when the
// camera has rested (~120 ms) the tiles are redrawn at the exact zoom, which is as sharp as drawing directly.
// The maths is pure and tested in tiles.test.ts; `SceneTiles` is the canvas side.

import { sameMat } from "./xf.ts";
import type { Item } from "./doc.ts";
import type { Camera } from "./panelRules.ts";

export interface Rect {
  x: number;
  y: number;
  w: number;
  h: number;
}

export const TILE_PX = 512;
/** The camera counts as resting after this long without moving. */
export const SETTLE_MS = 120;

// ---------- pure maths ----------

/** The zoom bucket: zoom snapped to a power of √2 (bucket 0 is 100 %, 2 is 200 %, -1 is 70.7 %). */
export const bucketOf = (zoom: number) => Math.round(Math.log2(zoom) * 2);
export const bucketScale = (b: number) => Math.pow(2, b / 2);

export interface Level {
  id: string;
  /** Zoom the tiles are drawn at. */
  scale: number;
}

/** Which tiles to use: while moving, the zoom's bucket; at rest, the exact zoom (the bucket when it already is). */
export function levelFor(zoom: number, dpr: number, moving: boolean): Level {
  const b = bucketOf(zoom);
  const s = bucketScale(b);
  if (moving || Math.abs(zoom - s) / s < 1e-3) return { id: `${dpr}|b${b}`, scale: s };
  return { id: `${dpr}|e${zoom.toFixed(5)}`, scale: zoom };
}

/** A tile's side in page units. */
export const tileWorld = (scale: number, dpr: number) => TILE_PX / (scale * dpr);

/** The inclusive tile indices a page rectangle touches. */
export function tileRange(view: Rect, tw: number): { x0: number; y0: number; x1: number; y1: number } {
  return { x0: Math.floor(view.x / tw), y0: Math.floor(view.y / tw), x1: Math.ceil((view.x + view.w) / tw) - 1, y1: Math.ceil((view.y + view.h) / tw) - 1 };
}
export const rangeCount = (r: { x0: number; y0: number; x1: number; y1: number }) => Math.max(0, r.x1 - r.x0 + 1) * Math.max(0, r.y1 - r.y0 + 1);
export const tileRect = (tx: number, ty: number, tw: number): Rect => ({ x: tx * tw, y: ty * tw, w: tw, h: tw });
export const rectsHit = (a: Rect, b: Rect) => a.x < b.x + b.w && a.x + a.w > b.x && a.y < b.y + b.h && a.y + a.h > b.y;

/** The tiles (of any level) that an edit's rectangles touch: those must be redrawn. */
export function staleKeys<T extends { rect: Rect }>(tiles: Iterable<[string, T]>, rects: Rect[]): string[] {
  const out: string[] = [];
  for (const [k, t] of tiles) if (rects.some((r) => rectsHit(t.rect, r))) out.push(k);
  return out;
}

/** What changed between two draw lists: rectangles to invalidate (old and new places of what moved, changed or went). */
export function diffItems(prev: Map<string, Item>, next: Item[], bounds: (it: Item) => Rect): Rect[] {
  const rects: Rect[] = [];
  const seen = new Set<string>();
  for (let i = 0; i < next.length; i++) {
    const it = next[i];
    seen.add(it.id);
    const old = prev.get(it.id);
    if (old && old.n === it.n && old.x === it.x && old.y === it.y && old.w === it.w && old.h === it.h && old.hidden === it.hidden && sameMat(old.xf, it.xf)) continue;
    if (old) rects.push(bounds(old));
    rects.push(bounds(it));
    // A container that changed (opacity, modes, order of children) changes how everything under it looks.
    if (it.n.children?.length) for (let j = i + 1; j < next.length && next[j].depth > it.depth; j++) rects.push(bounds(next[j]));
  }
  for (const [id, old] of prev) if (!seen.has(id)) rects.push(bounds(old));
  return rects;
}

/** An LRU by count and bytes; `evict` drops the oldest that are not `keep`. */
export class Lru<V> {
  private m = new Map<string, V>();
  get size() {
    return this.m.size;
  }
  get(k: string): V | undefined {
    const v = this.m.get(k);
    if (v !== undefined) {
      this.m.delete(k);
      this.m.set(k, v);
    }
    return v;
  }
  set(k: string, v: V) {
    this.m.delete(k);
    this.m.set(k, v);
  }
  delete(k: string): V | undefined {
    const v = this.m.get(k);
    this.m.delete(k);
    return v;
  }
  entries(): IterableIterator<[string, V]> {
    return this.m.entries();
  }
  /** Drops the least recently used (not in `keep`) until at most `maxCount` and `maxBytes` remain; returns them. */
  evict(maxCount: number, maxBytes: number, bytesOf: (v: V) => number, keep: Set<string>): V[] {
    const out: V[] = [];
    let bytes = 0;
    for (const v of this.m.values()) bytes += bytesOf(v);
    for (const [k, v] of [...this.m]) {
      if (this.m.size <= maxCount && bytes <= maxBytes) break;
      if (keep.has(k)) continue;
      this.m.delete(k);
      bytes -= bytesOf(v);
      out.push(v);
    }
    return out;
  }
}

// ---------- the canvas side ----------

interface Tile {
  canvas: HTMLCanvasElement;
  level: Level;
  rect: Rect;
}

export interface TileDraw {
  /** The canvas background (tiles are opaque, so blend modes see the same backdrop as a direct draw). */
  bg: string;
  /** Paints the scene into a tile: `ctx` is 512 × 512 device px, `cam` and `size` as for the scene. */
  paintTile: (ctx: CanvasRenderingContext2D, cam: Camera, size: { w: number; h: number; dpr: number }) => void;
}

export interface TileOptions {
  maxTiles?: number;
  maxBytes?: number;
  /** Time left in a frame for drawing new tiles, ms. */
  budgetMs?: number;
}

export class SceneTiles {
  private tiles = new Lru<Tile>();
  private pool: HTMLCanvasElement[] = [];
  private lastCam: Camera | null = null;
  private lastMove = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;
  private more: ReturnType<typeof setTimeout> | undefined;
  private dpr = 0;
  private exactId = "";
  private prevItems = new Map<string, Item>();
  private prevList: Item[] | null = null;
  private prevGlobals: unknown[] = [];
  private prevExclude = new Set<string>();
  private readonly maxTiles: number;
  private readonly maxBytes: number;
  private readonly budgetMs: number;

  /** `again` is called when the camera has rested (to redraw sharp) or tiles are still missing (to finish). */
  private readonly again: () => void;
  constructor(again: () => void, o: TileOptions = {}) {
    this.again = again;
    this.maxBytes = o.maxBytes ?? 256 * 1024 * 1024;
    this.maxTiles = Math.min(o.maxTiles ?? 256, Math.floor(this.maxBytes / (TILE_PX * TILE_PX * 4)));
    this.budgetMs = o.budgetMs ?? 6;
  }

  /** Stops the timers (the canvas is gone). */
  dispose() {
    clearTimeout(this.timer);
    clearTimeout(this.more);
  }

  get count() {
    return this.tiles.size;
  }

  /** Drops the tiles the rectangles (page units) touch. */
  invalidate(rects: Rect[]) {
    if (!rects.length) return;
    for (const k of staleKeys(this.tiles.entries(), rects)) this.recycle(this.tiles.delete(k));
  }

  invalidateAll() {
    for (const [, t] of [...this.tiles.entries()]) this.recycle(t);
    this.tiles = new Lru<Tile>();
  }

  /** Forgets everything (a new page, a new theme). */
  reset() {
    this.invalidateAll();
    this.prevItems = new Map();
    this.prevList = null;
    this.prevExclude = new Set();
    this.lastCam = null;
  }

  /**
   * Tells the cache what the scene looks like now: invalidates what differs from the last call. `globals` are things
   * that change the look of everything (styles, variables, theme): any change drops all tiles. `exclude` are the
   * nodes left out of tiles (a drag draws them live on top).
   */
  sync(items: Item[], bounds: (it: Item) => Rect, globals: unknown[], exclude: Set<string>) {
    if (globals.length !== this.prevGlobals.length || globals.some((g, i) => g !== this.prevGlobals[i])) {
      this.invalidateAll();
      this.prevGlobals = globals;
    }
    const same = (a: Set<string>, b: Set<string>) => a.size === b.size && [...a].every((x) => b.has(x));
    // Panning repaints with the same list: nothing to compare.
    if (items === this.prevList && same(exclude, this.prevExclude)) return;
    this.prevList = items;
    const rects = diffItems(this.prevItems, items, bounds);
    const byId = new Map(items.map((i) => [i.id, i]));
    for (const id of exclude) if (!this.prevExclude.has(id)) this.addBox(rects, byId.get(id), bounds);
    for (const id of this.prevExclude) if (!exclude.has(id)) this.addBox(rects, byId.get(id), bounds);
    this.invalidate(rects);
    this.prevItems = byId;
    this.prevExclude = new Set(exclude);
  }

  private addBox(rects: Rect[], it: Item | undefined, bounds: (it: Item) => Rect) {
    if (it) rects.push(bounds(it));
  }

  private recycle(t: Tile | undefined) {
    if (t && this.pool.length < 16) this.pool.push(t.canvas);
  }

  /**
   * Draws the camera's view from tiles. Returns false when the view needs more tiles than the cache holds (draw
   * directly then), else the milliseconds spent.
   */
  draw(ctx: CanvasRenderingContext2D, cam: Camera, size: { w: number; h: number; dpr: number }, d: TileDraw): number | false {
    const t0 = performance.now();
    const { w, h, dpr } = size;
    if (dpr !== this.dpr) {
      this.invalidateAll();
      this.dpr = dpr;
    }
    const last = this.lastCam;
    if (!last || last.x !== cam.x || last.y !== cam.y || last.zoom !== cam.zoom) {
      this.lastMove = last ? t0 : 0;
      this.lastCam = { ...cam };
      if (last) {
        clearTimeout(this.timer);
        this.timer = setTimeout(this.again, SETTLE_MS + 10);
      }
    }
    const moving = t0 - this.lastMove < SETTLE_MS;
    const level = levelFor(cam.zoom, dpr, moving);
    const tw = tileWorld(level.scale, dpr);
    const view = { x: cam.x, y: cam.y, w: w / cam.zoom, h: h / cam.zoom };
    const r = tileRange(view, tw);
    if (rangeCount(r) > this.maxTiles * 0.8) return false;
    if (level.id.includes("|e") && level.id !== this.exactId) {
      // A new exact zoom: the old exact tiles will not be wanted again.
      for (const [k, t] of [...this.tiles.entries()]) if (t.level.id.includes("|e") && t.level.id !== level.id) this.recycle(this.tiles.delete(k));
      this.exactId = level.id;
    }
    const K = cam.zoom * dpr;
    ctx.setTransform(1, 0, 0, 1, 0, 0);
    ctx.globalAlpha = 1;
    ctx.globalCompositeOperation = "source-over";
    ctx.fillStyle = d.bg;
    ctx.fillRect(0, 0, w * dpr, h * dpr);
    ctx.imageSmoothingEnabled = true;
    ctx.imageSmoothingQuality = "medium";
    const used = new Set<string>();
    const missing: { tx: number; ty: number; key: string }[] = [];
    for (let ty = r.y0; ty <= r.y1; ty++) {
      for (let tx = r.x0; tx <= r.x1; tx++) {
        const key = `${level.id}:${tx}:${ty}`;
        used.add(key);
        const t = this.tiles.get(key);
        if (t) this.blit(ctx, t, t.rect, cam, K);
        else missing.push({ tx, ty, key });
      }
    }
    // The tile nearest the middle first, so a slow frame fills what people look at.
    const mx = (view.x + view.w / 2) / tw;
    const my = (view.y + view.h / 2) / tw;
    missing.sort((a, b) => Math.hypot(a.tx + 0.5 - mx, a.ty + 0.5 - my) - Math.hypot(b.tx + 0.5 - mx, b.ty + 0.5 - my));
    let drawn = 0;
    let left = 0;
    for (const m of missing) {
      const rect = tileRect(m.tx, m.ty, tw);
      if (drawn > 0 && performance.now() - t0 > this.budgetMs) {
        left++;
        this.ghost(ctx, rect, level, cam, K);
        continue;
      }
      const canvas = this.pool.pop() ?? document.createElement("canvas");
      if (canvas.width !== TILE_PX) canvas.width = TILE_PX;
      if (canvas.height !== TILE_PX) canvas.height = TILE_PX;
      const tctx = canvas.getContext("2d")!;
      d.paintTile(tctx, { x: rect.x, y: rect.y, zoom: level.scale }, { w: TILE_PX / dpr, h: TILE_PX / dpr, dpr });
      const t: Tile = { canvas, level, rect };
      this.tiles.set(m.key, t);
      this.blit(ctx, t, rect, cam, K);
      drawn++;
    }
    for (const t of this.tiles.evict(this.maxTiles, this.maxBytes, () => TILE_PX * TILE_PX * 4, used)) this.recycle(t);
    if (left) {
      clearTimeout(this.more);
      this.more = setTimeout(this.again, 0);
    }
    return performance.now() - t0;
  }

  /** The part `part` (page units) of a tile onto the canvas, edges on whole device pixels so tiles meet without seams. */
  private blit(ctx: CanvasRenderingContext2D, t: Tile, part: Rect, cam: Camera, K: number) {
    const px = TILE_PX / t.rect.w;
    const x0 = Math.round((part.x - cam.x) * K);
    const y0 = Math.round((part.y - cam.y) * K);
    const x1 = Math.round((part.x + part.w - cam.x) * K);
    const y1 = Math.round((part.y + part.h - cam.y) * K);
    if (x1 <= x0 || y1 <= y0) return;
    ctx.drawImage(t.canvas, (part.x - t.rect.x) * px, (part.y - t.rect.y) * px, part.w * px, part.h * px, x0, y0, x1 - x0, y1 - y0);
  }

  /** Stand-in for a tile not drawn yet: pieces of the nearest other levels' tiles, scaled, farthest first. */
  private ghost(ctx: CanvasRenderingContext2D, rect: Rect, level: Level, cam: Camera, K: number) {
    const found: { t: Tile; d: number }[] = [];
    for (const [, t] of this.tiles.entries()) {
      if (t.level.id === level.id || !rectsHit(t.rect, rect)) continue;
      found.push({ t, d: Math.abs(Math.log(t.level.scale / level.scale)) });
    }
    found.sort((a, b) => b.d - a.d);
    for (const { t } of found) {
      const x = Math.max(t.rect.x, rect.x);
      const y = Math.max(t.rect.y, rect.y);
      const x2 = Math.min(t.rect.x + t.rect.w, rect.x + rect.w);
      const y2 = Math.min(t.rect.y + t.rect.h, rect.y + rect.h);
      this.blit(ctx, t, { x, y, w: x2 - x, h: y2 - y }, cam, K);
    }
  }
}
