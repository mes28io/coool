// The Design panel's renderer (APP_SPEC "Design panel", "Rendering"): Canvas 2D. `drawScene` paints the page's nodes
// (only what intersects the viewport, in paint order, clipped by their frames); `drawOverlay` paints the person's
// selection, handles, guides, agent outlines and pins on a second canvas above it, so moving a selection never has to
// repaint the whole scene. The same drawing makes PNG exports and the `design_render` pictures (`renderNodePng`), so
// what the agent sees is what the person sees. `measureTexts` measures auto-sized texts with the same font code.

import { api } from "../backend";
import type { Item } from "./doc.ts";
import { drawSceneBody, itemBounds, hasBackdrop, labelItems, recordPerf } from "./scene.ts";
import type { Img, Preview, SceneOptions, SceneSize } from "./scene.ts";
import { SceneTiles } from "./tiles.ts";
import { visibleRect } from "./panelRules.ts";
import type { Camera } from "./panelRules.ts";
import type { DNode, Doc } from "./types.ts";

// ---------- colours (coool's tokens, read once per theme) ----------

export interface Colors {
  dark: boolean;
  canvas: string;
  label: string;
  accent: string;
  guide: string;
  placeholder: string;
  placeholderLine: string;
  pill: string;
  pillText: string;
  handle: string;
  /** The agents' colours: by CLI, then the ones for a second agent of the same CLI (agents.ts `TINTS`). */
  presence: string[];
}

let cached: { key: string; colors: Colors } | null = null;

export function themeColors(): Colors {
  const root = document.documentElement;
  const dark = root.dataset.theme !== "light";
  const cs = getComputedStyle(root);
  const v = (name: string, fallback: string) => cs.getPropertyValue(name).trim() || fallback;
  const accent = v("--design-select", v("--status-running", "#0a84ff"));
  const key = `${dark}|${accent}|${v("--design-agent-claude", "")}|${v("--design-agent-codex", "")}|${v("--design-agent-opencode", "")}`;
  if (cached?.key === key) return cached.colors;
  const colors: Colors = {
    dark,
    // Dark: a step above the panels (#171717), so the canvas and the rails read as two surfaces.
    canvas: dark ? "#1F1F1F" : "#EFEFF0",
    label: dark ? "#B8B8B8" : "#595959",
    accent,
    guide: "#FF3B7F",
    placeholder: dark ? "#2c2c2e" : "#DADADD",
    placeholderLine: dark ? "#3a3a3d" : "#C8C8CC",
    pill: accent,
    pillText: "#FFFFFF",
    handle: "#FFFFFF",
    presence: [v("--design-agent-claude", "#F0884F"), v("--design-agent-codex", "#2BB5A0"), v("--design-agent-opencode", "#9B7BF5"), v("--design-agent-4", "#4C9BF5"), v("--design-agent-5", "#EC6A9C"), v("--design-agent-6", "#8DB84A")],
  };
  cached = { key, colors };
  return colors;
}

let pageCached: { base: Colors; bg: string; colors: Colors } | null = null;

/** The theme's colours with the page's own background (Page > Background in the inspector), when it has one. */
export function pageColors(doc: Doc, page: string): Colors {
  const base = themeColors();
  const bg = doc.pages.find((p) => p.id === page)?.background;
  if (!bg) return base;
  if (pageCached?.base === base && pageCached.bg === bg) return pageCached.colors;
  pageCached = { base, bg, colors: { ...base, canvas: bg } };
  return pageCached.colors;
}

/** The camera with its origin on a whole device pixel (zoom × dpr per page unit), so tiles blit 1:1 and match the overlay. */
export function snapCam(cam: Camera, dpr: number): Camera {
  const k = cam.zoom * dpr;
  if (!(k > 0)) return cam;
  const x = Math.round(cam.x * k) / k;
  const y = Math.round(cam.y * k) / k;
  return x === cam.x && y === cam.y ? cam : { x, y, zoom: cam.zoom };
}

// ---------- images ----------

type HImg = HTMLImageElement;

/** A project's pictures, loaded through `designAsset` (a data URL) and kept: `get` answers at once (null while loading). */
export class Assets {
  private m = new Map<string, { img: HImg | null; p: Promise<HImg | null> }>();
  private listeners = new Set<() => void>();
  constructor(readonly cwd: string) {}

  onLoad(f: () => void) {
    this.listeners.add(f);
    return () => void this.listeners.delete(f);
  }

  get(src: string): HImg | null {
    const e = this.m.get(src) ?? this.start(src);
    return e.img;
  }

  load(src: string): Promise<HImg | null> {
    return (this.m.get(src) ?? this.start(src)).p;
  }

  private start(src: string) {
    const entry: { img: HImg | null; p: Promise<HImg | null> } = { img: null, p: Promise.resolve(null) };
    entry.p = api()
      .designAsset(this.cwd, src)
      .then(
        (url) =>
          new Promise<HImg | null>((res) => {
            const img = new Image();
            img.onload = () => {
              entry.img = img;
              this.listeners.forEach((f) => f());
              res(img);
            };
            img.onerror = () => res(null);
            img.src = url;
          }),
        () => null,
      );
    this.m.set(src, entry);
    return entry;
  }
}

const assetStores = new Map<string, Assets>();
export function assetsFor(cwd: string): Assets {
  let a = assetStores.get(cwd);
  if (!a) assetStores.set(cwd, (a = new Assets(cwd)));
  return a;
}

// ---------- measuring ----------

let measureCtx: CanvasRenderingContext2D | null = null;
function mctx(): CanvasRenderingContext2D {
  if (!measureCtx) measureCtx = document.createElement("canvas").getContext("2d")!;
  return measureCtx;
}

export { measureTexts } from "./textDraw.ts";

// ---------- the scene ----------

export { renderNodePng, boundsOf, recordPerf, hasBackdrop } from "./scene.ts";
export type { Preview, SceneOptions, SceneSize } from "./scene.ts";

/** Paints the page's nodes on `ctx` directly (no tiles), then the artboard names. */
export function drawScene(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: Colors = themeColors()) {
  drawSceneBody(ctx, doc, items, cam, size, assets, opts, colors);
  if ((opts.chrome ?? true) && !opts.only) drawFrameLabels(ctx, labelItems(items, visibleRect(cam, size)), cam, size.dpr, colors, opts.preview ?? null);
}

/**
 * The canvas's scene painter: tiles while the camera moves (and for the unmoving parts under a drag), direct drawing
 * when `window.__designTiles === false`, when a background blur needs the pixels behind it, or when the view is
 * bigger than the cache.
 */
export class SceneRenderer {
  readonly tiles: SceneTiles;
  private theme = "";
  constructor(again: () => void) {
    this.tiles = new SceneTiles(again);
  }

  dispose() {
    this.tiles.dispose();
  }

  /** The pictures arrived or the theme changed: everything drawn may differ. */
  invalidateAll() {
    this.tiles.invalidateAll();
  }

  draw(ctx: CanvasRenderingContext2D, doc: Doc, items: Item[], cam: Camera, size: SceneSize, assets: (src: string) => Img | null | undefined, opts: SceneOptions = {}, colors: Colors = themeColors()) {
    const pv = opts.preview ?? null;
    if (window.__designTiles === false || hasBackdrop(doc, items)) return drawScene(ctx, doc, items, cam, size, assets, opts, colors);
    const t0 = performance.now();
    // What a drag moves or resizes (with everything under it) is left out of the tiles and drawn live on top.
    const live = new Set<string>();
    if (pv) {
      for (let i = 0; i < items.length; i++) {
        const it = items[i];
        if (pv.moved.has(it.id)) live.add(it.id);
        else if (pv.override?.has(it.id)) {
          live.add(it.id);
          for (let j = i + 1; j < items.length && items[j].depth > it.depth; j++) live.add(items[j].id);
        }
      }
    }
    // Layers animating in are drawn live too (on top), so the tiles hold nothing that moves.
    if (opts.fade) for (const id of opts.fade.keys()) live.add(id);
    const exclude = new Set(live);
    if (opts.skip) exclude.add(opts.skip);
    const theme = `${colors.dark}|${colors.canvas}|${colors.placeholder}`;
    if (theme !== this.theme) {
      this.tiles.invalidateAll();
      this.theme = theme;
    }
    const bounds = (it: Item) => itemBounds(doc, it);
    this.tiles.sync(items, (it) => {
      const b = bounds(it);
      return it.depth === 0 ? { x: b.x - 24, y: b.y - 24, w: b.w + 48, h: b.h + 48 } : b;
    }, [doc.styles, doc.variables], exclude);
    const tileOpts: SceneOptions = { chrome: opts.chrome ?? true, exclude, perf: false };
    const ms = this.tiles.draw(ctx, cam, size, {
      bg: opts.background === undefined ? colors.canvas : (opts.background ?? "#00000000"),
      paintTile: (t, tcam, tsize) => drawSceneBody(t, doc, items, tcam, tsize, assets, tileOpts, colors),
    });
    if (ms === false) return drawScene(ctx, doc, items, cam, size, assets, opts, colors);
    if (live.size) {
      ctx.save();
      drawSceneBody(ctx, doc, items, cam, size, assets, { ...opts, only: live, keep: true, perf: false, skip: null }, colors);
      ctx.restore();
    }
    if (opts.chrome ?? true) drawFrameLabels(ctx, labelItems(items, visibleRect(cam, size), opts.skip ? new Set([opts.skip]) : null), cam, size.dpr, colors, pv);
    recordPerf(performance.now() - t0);
  }
}

// ---------- artboard names ----------

/** One spec for artboard names, shared with the overlay (which redraws selected and hovered ones in the accent): 12 px / 500, a 16 px line box, 4 px clear of the frame. */
export const LABEL_FONT = `500 12px Geist, system-ui, -apple-system, "Helvetica Neue", sans-serif`;
export const LABEL_H = 16;
export const LABEL_GAP = 4;
const UI_FONT = LABEL_FONT;
const snapPx = (v: number, dpr = (globalThis as { devicePixelRatio?: number }).devicePixelRatio || 1) => Math.round(v * dpr) / dpr;

/** An artboard's name label in screen px (above its top-left, constant size), or null when it is too small to show. */
export function labelRect(it: Item, cam: Camera, ctx?: CanvasRenderingContext2D, dpr?: number): { x: number; y: number; w: number; h: number; text: string } | null {
  const sw = it.w * cam.zoom;
  if (sw < 28) return null;
  const c = ctx ?? mctx();
  c.font = UI_FONT;
  let text = it.n.name?.trim() || "Frame";
  const max = Math.max(24, sw);
  if (c.measureText(text).width > max) {
    while (text.length > 1 && c.measureText(`${text}…`).width > max) text = text.slice(0, -1);
    text += "…";
  }
  return { x: snapPx((it.x - cam.x) * cam.zoom, dpr), y: snapPx((it.y - cam.y) * cam.zoom - LABEL_H - LABEL_GAP, dpr), w: Math.min(max, c.measureText(text).width), h: LABEL_H, text };
}

function drawFrameLabels(ctx: CanvasRenderingContext2D, labels: Item[], cam: Camera, dpr: number, colors: Colors, pv: Preview | null) {
  ctx.save();
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
  ctx.font = UI_FONT;
  ctx.textBaseline = "middle";
  for (const it of labels) {
    const moved = pv?.moved.has(it.id);
    const r = labelRect(moved ? { ...it, x: it.x + pv!.dx, y: it.y + pv!.dy } : it, cam, ctx, dpr);
    if (!r) continue;
    ctx.fillStyle = it.n.type === "component" ? colors.presence[1] : colors.label;
    ctx.fillText(r.text, r.x, r.y + r.h / 2);
  }
  ctx.restore();
}

// ---------- the overlay ----------

/** The overlay's handle size in screen px (lib/design/overlay.ts draws the overlay). */
export const HANDLE_SIZE = 8;


/** Whether a node draws something with its own box (used by the outline pass). */
export const drawsBox = (n: DNode) => n.type !== "group" || !!n.children?.length;
