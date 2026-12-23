// The canvas (centre of the Design panel): two stacked <canvas>es, the scene and the overlay (selection, handles,
// guides, agent outlines, pins), and all the pointer work: pan and zoom, picking, moving with snapping, resizing,
// drawing, marquee, pins, text editing in place. Pointer state lives in refs and the overlay is drawn imperatively on
// the next animation frame: React renders only when the document, the selection or a toggle changes, never per move.

import { useEffect, useMemo, useRef, useState } from "react";
import { absOf, childrenOf, clips, drawList, isFramelike, subtree, within } from "../../lib/design/doc";
import type { Item } from "../../lib/design/doc";
import { handleAt, hitsAt, marquee, nudge as _nudge, resizeBox, snapMove, snapResize, snapResizePixels, union } from "../../lib/design/geometry";
import {
  constrain45, continueFrom, dominantAxis, endpointHit, factorLabel, gridEdges, guideXs, guideYs, handlesOfSelected, pointsIn, proportionalBoxes, resizeOps,
  rulerBand, scaleFactor, scaleOrigin, setGuide, shiftPaths, sliceOp, snapToLines, thinPoints, vectorCreateOp, vectorUpdateOp,
} from "../../lib/design/canvasTools";
import { expandToSubtrees, frameOverrides, liveAnims, onAnims, waitingIds } from "../../lib/design/animIn";
import { measure } from "../../lib/design/measure";
import type { MeasureLine } from "../../lib/design/measure";
import { deletePoints, fitCurve, hitHandle, hitPoint, insertPoint, moveHandle, movePoints, nearestOnPath, penDown, penDrag, penFinish, penUp, toggleSmooth } from "../../lib/design/pathEdit";
import type { PenState, PointRef } from "../../lib/design/pathEdit";
import { useRowHover } from "../../lib/design/rowHover";
import { pixelGridAlpha, pixelGridOn, usePixelGridOff, useView } from "../../lib/design/viewPrefs";
import { eyedropperActive, onEyedropperRequest } from "../../lib/design/color";
import type { Box, Guide, Handle } from "../../lib/design/geometry";
import {
  addLabel, boxFromDrag, clampZoom, clickSelection, clickSize, copyNodes, createOp, dropParent, enterTarget, fitCamera, insertionLine, layoutDropIndex, lockedOrHidden,
  marqueeScope, marqueeTargets, namesOf, newId, outermost, pasteOps, resolveTarget, stepLabel, toPage, toScreen, touchLabel, zoomTo, visibleRect,
} from "../../lib/design/panelRules";
import type { Camera, DrawTool } from "../../lib/design/panelRules";
import { drawOverlay, emptyOverlay, HANDLE_SIZE, type OverlayModel } from "../../lib/design/overlay";
import { Assets, assetsFor, SceneRenderer, labelRect, pageColors, snapCam, type Preview } from "../../lib/design/render";
import { camStoreKey, useCams, useDesign, setUi } from "../../lib/design/store";
import type { DocEntry, PanelUi } from "../../lib/design/store";
import { colourOf } from "../../lib/design/presence";
import { whoOf } from "../../lib/design/liveAgents";
import { PRESETS } from "../../lib/design/types";
import type { DNode, Doc, Op, Pin, SubPath } from "../../lib/design/types";
import { isRotated, localDelta, normaliseAngle, placeWorld, resizeCursor, resizeRotated, rotateDrag, rotatePoint, rotateZone, snapAngle, worldAngle, worldBox, worldCentre, worldQuad } from "../../lib/design/rotate";
import { useStore } from "../../store";
import { IClose, IPin } from "../icons";
import { cx } from "../primitives";
import { canvasSizes, pageOf, sketchedAt, userMoved, type Actions } from "./actions";
import { showMenu } from "../../lib/contextMenu";
import { autoTextName } from "../../lib/design/textName";
import { designMenu, openShortcuts, startRename } from "./menus";
import { PinNote, TextEditor } from "./Editors";
import { Minimap } from "./Minimap";
import { RULER, Rulers, type GuidePhase } from "./Rulers";
import type { KeyLike } from "./keys";

/** What the root's key handler tells the canvas (space held for panning) and the canvas tells the root (start editing). */
export interface CanvasInput {
  space: boolean;
  edit: ((id: string) => void) | null;
  /** Set by the canvas: takes Enter, Escape, Backspace and the arrows while the pen draws or a vector's points are edited. */
  key?: ((e: KeyLike) => boolean) | null;
}

const DEF_CAM: Camera = { x: -200, y: -150, zoom: 1 };
const CURSOR: Record<Handle, string> = { nw: "nwse-resize", se: "nwse-resize", ne: "nesw-resize", sw: "nesw-resize", n: "ns-resize", s: "ns-resize", e: "ew-resize", w: "ew-resize" };
const DRAW_TOOLS: DrawTool[] = ["frame", "rect", "ellipse", "line", "text"];
/** The tools that select, move and resize (Scale resizes by scaling everything inside). */
const SELECTING = new Set(["move", "scale"]);
const cursorCache = new Map<number, string>();
/** The rotate cursor (a turning arrow), turned by `deg` so it follows the corner it is at. */
function rotateCursor(deg: number): string {
  const k = ((Math.round(deg / 15) * 15) % 360 + 360) % 360;
  let c = cursorCache.get(k);
  if (!c) {
    const arc = "M7 14.5a6 6 0 0 1 10-4.5M17.2 5.6v4.8h-4.8";
    const svg = `<svg xmlns='http://www.w3.org/2000/svg' width='24' height='24' viewBox='0 0 24 24'><g transform='rotate(${k} 12 12)' fill='none' stroke-linecap='round' stroke-linejoin='round'><path d='${arc}' stroke='white' stroke-width='4'/><path d='${arc}' stroke='black' stroke-width='1.75'/></g></svg>`;
    c = `url("data:image/svg+xml;utf8,${encodeURIComponent(svg)}") 12 12, crosshair`;
    cursorCache.set(k, c);
  }
  return c;
}
/** Radius (screen px) of a path point or handle's grab area. */
const GRAB = 6;

/** The pen's session: the path so far in page coordinates, where its node will go, and the open path it continues (if any). */
interface PenSession {
  state: PenState;
  parent: string;
  origin: { x: number; y: number };
  pointer: [number, number] | null;
  cont: { id: string; sub: number; paths: SubPath[] } | null;
}
/** Point editing of a vector: its paths in the node's own coordinates, and the selected points. */
interface VecEdit {
  id: string;
  paths: SubPath[];
  sel: PointRef[];
}
type Which = "in" | "out";

type Drag =
  | { kind: "pan"; sx: number; sy: number; cam: Camera }
  | {
      kind: "move";
      ids: string[];
      target: string;
      sx: number;
      sy: number;
      p: [number, number];
      started: boolean;
      boxes: { id: string; box: Box }[];
      union: Box;
      others: Box[];
      moved: Set<string>;
      dx: number;
      dy: number;
      drop: string;
      layout: { parent: string; index: number } | null;
      /** An artboard's blank area: a drag there is a marquee inside it, a click selects it. */
      blank: boolean;
      shift: boolean;
      /** Alt: the original stays and a copy moves. */
      dup: boolean;
    }
  | { kind: "rotate"; ids: string[]; pivot: { x: number; y: number }; from: { x: number; y: number }; sx: number; sy: number; started: boolean; base: { id: string; centre: { x: number; y: number }; angle: number }[]; delta: number }
  | { kind: "resizeRot"; id: string; handle: Handle; centre: { x: number; y: number }; angle: number; w: number; h: number; from: { x: number; y: number }; sx: number; sy: number; started: boolean; fields: { x: number; y: number; w: number; h: number } | null }
  | { kind: "resize"; handle: Handle; ids: string[]; start: Box; boxes: { id: string; box: Box }[]; others: Box[]; sx: number; sy: number; override: Map<string, Box>; box: Box; scale: boolean; center: boolean }
  | { kind: "pen" }
  | { kind: "pencil"; points: [number, number][]; parent: string; origin: { x: number; y: number } }
  | { kind: "slice"; from: [number, number]; parent: string; origin: { x: number; y: number }; sx: number; sy: number; started: boolean; box: Box | null }
  | { kind: "guide" }
  | { kind: "vecMove"; base: SubPath[]; refs: PointRef[]; from: [number, number]; sx: number; sy: number; started: boolean; inserted: boolean }
  | { kind: "vecHandle"; base: SubPath[]; sub: number; i: number; which: Which }
  | { kind: "vecMarquee"; from: [number, number]; base: PointRef[]; sx: number; sy: number; started: boolean }
  | { kind: "marquee"; from: [number, number]; scope: string; base: string[]; sx: number; sy: number; started: boolean }
  | { kind: "draw"; tool: DrawTool; from: [number, number]; parent: string; origin: { x: number; y: number }; sx: number; sy: number; started: boolean; box: Box | null };

export function DesignCanvas({ panelKey, cwd, actions, entry, ui, input }: { panelKey: string; cwd: string; actions: Actions; entry: DocEntry; ui: PanelUi; input: React.RefObject<CanvasInput>; onAddFrame?: () => void }) {
  const doc = entry.doc;
  const page = pageOf(doc, ui.page);
  const items = useMemo(() => drawList(doc, page), [doc, page]);
  const itemById = useMemo(() => new Map(items.map((i) => [i.id, i])), [items]);
  const tops = useMemo(() => items.filter((i) => i.depth === 0 && (i.n.type === "frame" || i.n.type === "component") && !i.hidden), [items]);
  const camKey = camStoreKey(panelKey, entry.rel, page);
  const theme = useStore((s) => s.theme);
  const cam = useCams((s) => s.cams[camKey]);
  const [editing, setEditing] = useState<string | null>(null);
  const [pinEdit, setPinEdit] = useState<number | null>(null);
  // The pin list folds to a small pill so it doesn't sit over the work; the floating chat already shows the count.
  const [pinsOpen, setPinsOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);
  const sceneRef = useRef<HTMLCanvasElement>(null);
  const overRef = useRef<HTMLCanvasElement>(null);
  const pending = useRef<string | null>(null);

  // Everything the pointer code reads, refreshed every render (the handlers are made once).
  const P = useRef({ doc, items, itemById, tops, page, ui, entry, camKey, actions, editing, cwd, panelKey });
  P.current = { doc, items, itemById, tops, page, ui, entry, camKey, actions, editing, cwd, panelKey };
  const S = useRef({
    size: { w: 0, h: 0, dpr: 1 },
    hover: null as string | null,
    drag: null as Drag | null,
    marquee: null as Box | null,
    guides: [] as Guide[],
    line: null as { x1: number; y1: number; x2: number; y2: number } | null,
    drawing: null as Box | null,
    preview: null as Preview | null,
    /** A drag that turns or resizes a rotated node shows a whole changed copy of the document (children follow). */
    pdoc: null as { doc: Doc; items: Item[] } | null,
    dropHi: null as string | null,
    raf: 0,
    scene: true,
    cursor: "",
    lastKey: "",
    /** Modifier keys and the pointer as last seen, so Alt's measurement follows the key without a mouse move. */
    alt: false,
    pointer: null as { sx: number; sy: number; px: number; py: number } | null,
    measure: { lines: [] as MeasureLine[], boxes: [] as Box[] },
    /** A guide being dragged: from the ruler (index null) or an existing one; `over` is on its way back to the ruler (delete). */
    guideDrag: null as { index: number | null; axis: "x" | "y"; at: number; over: boolean } | null,
    pen: null as PenSession | null,
    pencil: null as [number, number][] | null,
    vec: null as VecEdit | null,
    ghosts: [] as Box[],
    /** An eyedropper request from the colour picker: the next click samples the scene. */
    eyedrop: null as ((hex: string | null) => void) | null,
    eyedropAt: null as { x: number; y: number; color: string } | null,
  });
  const request = useRef<(scene?: boolean) => void>(() => {});
  /** What the canvas's own functions offer the rest of the component (tool changes, rulers, the vector editor). */
  const ctl = useRef({ finishPen: () => {}, exitEdit: () => {}, enterEdit: (_id: string) => {}, guide: (_p: GuidePhase, _a: "x" | "y", _x: number, _y: number) => {} });
  const view = useView();
  const gridOff = usePixelGridOff((s) => !!s[entry.path]);
  const rowHover = useRowHover((s) => s.id);
  useEffect(() => request.current(), [gridOff, rowHover]);
  const [box, setBox] = useState({ w: 0, h: 0 });

  // ---- engine: sizes, drawing, pointer ----
  useEffect(() => {
    const wrapEl = wrap.current!;
    const sceneC = sceneRef.current!;
    const overC = overRef.current!;
    const sctx = sceneC.getContext("2d")!;
    const octx = overC.getContext("2d")!;
    const camOf = () => useCams.getState().cams[P.current.camKey] ?? DEF_CAM;
    const rootEl = () => overC.closest<HTMLElement>("[data-design-panel]");
    const assets: Assets = assetsFor(P.current.cwd);
    // Tiles keep the scene while the camera moves; a finished load or a settled camera asks for another paint.
    const scene = new SceneRenderer(() => request.current(true));
    const offAssets = assets.onLoad(() => {
      scene.invalidateAll();
      request.current(true);
    });

    const paint = () => {
      S.current.raf = 0;
      const { w, h, dpr } = S.current.size;
      if (!w || !h) return;
      const p = P.current;
      // The camera on whole device pixels, so the scene, its tiles and the overlay share one pixel grid (crisp edges).
      const cam = snapCam(camOf(), dpr);
      const size = { w, h, dpr };
      if (S.current.scene) {
        S.current.scene = false;
        const pd = S.current.pdoc;
        const items = pd?.items ?? p.items;
        // Layers an agent step just made or moved fade in or glide: drawn live over the tiles for those 180-240 ms.
        const running = liveAnims(p.entry.path, performance.now());
        const ov = running.length ? frameOverrides(running, performance.now(), cam.zoom) : null;
        const fade = ov?.live ? expandToSubtrees(items, ov.map) : null;
        scene.draw(sctx, pd?.doc ?? p.doc, items, cam, size, (src) => assets.get(src), { preview: S.current.preview, skip: p.editing, fade }, pageColors(p.doc, p.page));
        if (fade || running.length) request.current(true);
      }
      const touchAnim = drawOverlayFrame(octx, cam, size);
      overC.dataset.designCam = `${cam.x.toFixed(2)},${cam.y.toFixed(2)},${cam.zoom.toFixed(4)}`;
      const root = rootEl();
      if (root) root.dataset.designZoom = String(+cam.zoom.toFixed(4));
      if (root) root.dataset.designAnim = String(window.__designAnim?.started ?? 0);
      if (touchAnim) request.current();
    };
    request.current = (scene = false) => {
      if (scene) S.current.scene = true;
      if (!S.current.raf) S.current.raf = requestAnimationFrame(paint);
    };

    /** The document as shown now: a turning or resizing drag's changed copy, else the real one. */
    const curDoc = (): Doc => S.current.pdoc?.doc ?? P.current.doc;
    /** A node's box on the page: its own, or for a rotated node (or one inside a rotated parent) the box around it as it appears. */
    const absBox = (id: string): Box | null => {
      const d = curDoc();
      const n = d.nodes[id];
      if (!n) return null;
      if (isRotated(d, id)) return worldBox(d, id);
      return { ...absOf(d, id), w: n.w, h: n.h };
    };

    /** Boxes of the selection as shown now (a drag's preview applied, until the document answers). */
    const shownBoxes = (): { id: string; box: Box }[] => {
      const pv = S.current.preview;
      return P.current.ui.selection
        .map((id) => ({ id, box: absBox(id) }))
        .filter((b): b is { id: string; box: Box } => !!b.box)
        .map((b) => {
          const o = pv?.override?.get(b.id);
          if (o) return { id: b.id, box: o };
          return pv?.moved.has(b.id) ? { id: b.id, box: { ...b.box, x: b.box.x + pv.dx, y: b.box.y + pv.dy } } : b;
        });
    };

    const drawOverlayFrame = (ctx: CanvasRenderingContext2D, cam: Camera, size: { w: number; h: number; dpr: number }): boolean => {
      const p = P.current;
      const st = S.current;
      const m: OverlayModel = emptyOverlay();
      // The text being edited draws its own outline (the editor's), so the canvas leaves it out.
      const boxes = p.editing ? shownBoxes().filter((b) => b.id !== p.editing) : shownBoxes();
      m.selection = boxes.map((b) => b.box);
      m.union = union(m.selection);
      const sel = p.ui.selection;
      const dd = curDoc();
      m.selQuads = boxes.map((b) => (isRotated(dd, b.id) ? worldQuad(dd, b.id) : null));
      const geo = selGeom();
      m.orient = geo?.oriented ? geo.quad : null;
      const anyTurned = m.selQuads.some((q) => !!q);
      // Groups and several nodes resize together now; only the parts of an instance have no handles.
      const resizable = !sel.some((i) => p.doc.nodes[i]?.master);
      const tool = p.ui.tool;
      m.handles = !!m.union && resizable && !st.vec && !st.pen && !["hand", "pen", "pencil", "slice"].includes(tool) && !(st.drag?.kind === "move" && st.drag.started) && st.drag?.kind !== "draw" && !p.editing && (!anyTurned || !!m.orient);
      // W × H under the selection whenever it shows (as in Figma), and the live size, scale or angle while dragging.
      m.sizeLabel = !!m.union && !st.vec && !st.pen && !p.editing && !(st.drag?.kind === "move" && st.drag.started && st.drag.dup);
      if (m.orient && geo) {
        const nn = dd.nodes[geo.ids[0]];
        if (nn) m.sizeText = `${Math.round(nn.w * 10) / 10} × ${Math.round(nn.h * 10) / 10}`;
      }
      if (st.drag?.kind === "rotate" && st.drag.started) {
        const base = st.drag.base[0];
        const a = st.drag.base.length === 1 ? normaliseAngle(base.angle + st.drag.delta) : st.drag.delta;
        m.sizeText = `${Math.round(a * 10) / 10}°`;
      }
      if (st.drag?.kind === "resize" && st.drag.scale) m.sizeText = factorLabel(scaleFactor(st.drag.start, st.drag.box));
      const hover = st.hover ?? st.dropHi ?? useRowHover.getState().id;
      if (hover && !sel.includes(hover)) {
        const b = absBox(hover);
        if (b) m.hover = b;
        if (b && isRotated(dd, hover)) m.hoverQuad = worldQuad(dd, hover);
      }
      for (const id of [...sel, ...(hover ? [hover] : [])]) {
        const it = p.itemById.get(id);
        if (it && it.depth === 0 && (it.n.type === "frame" || it.n.type === "component")) {
          const pv = st.preview;
          const shown = pv?.moved.has(id) ? { ...it, x: it.x + pv.dx, y: it.y + pv.dy } : it;
          m.highlightLabels.push({ it: shown, accent: true });
        }
      }
      m.marquee = st.marquee;
      m.guides = st.guides;
      m.line = st.line;
      m.drawing = st.drawing;
      m.pins = p.ui.pins;
      m.pixelGrid = pixelGridOn(p.entry.path) ? pixelGridAlpha(cam.zoom) : 0;
      m.pinActive = pinEditRef.current;
      m.measure = st.measure.lines;
      m.measureBoxes = st.measure.boxes;
      m.ghosts = st.ghosts;
      // The page's guides, the one being dragged shown where it is (gone while it is over the ruler).
      const guides0 = p.doc.pages.find((pg) => pg.id === p.page)?.guides ?? [];
      const gd = st.guideDrag;
      guides0.forEach((g, i) => {
        if (gd && gd.index === i) {
          if (!gd.over) m.pageGuides.push({ axis: g.axis, at: gd.at, active: true });
        } else m.pageGuides.push({ axis: g.axis, at: g.at, active: false });
      });
      if (gd && gd.index === null && !gd.over) m.pageGuides.push({ axis: gd.axis, at: gd.at, active: true });
      // Slices live only here.
      for (const it of p.items) {
        if (it.n.type !== "slice" || it.hidden) continue;
        const b = absBox(it.id);
        if (b) m.slices.push({ box: b, name: it.n.name || "Slice", selected: sel.includes(it.id) });
      }
      // Vector point editing, the pen's path and the pencil's stroke.
      if (st.vec && p.doc.nodes[st.vec.id]) {
        const o = absOf(p.doc, st.vec.id);
        m.edit = { paths: shiftPaths(st.vec.paths, o.x, o.y), selected: new Set(st.vec.sel.map((r) => `${r.sub}:${r.i}`)) };
      }
      if (st.pen) {
        const first = st.pen.state.points[0];
        const near = !!first && !!st.pen.pointer && st.pen.state.points.length >= 3 && Math.hypot(st.pen.pointer[0] - first.x, st.pen.pointer[1] - first.y) <= GRAB / cam.zoom;
        m.pen = { paths: [{ points: st.pen.state.points, closed: !!st.pen.state.closed }], pointer: st.pen.state.dragging ? null : st.pen.pointer, closeHint: near };
      }
      m.pencil = st.pencil;
      m.eyedrop = st.eyedrop && eyedropperActive() ? st.eyedropAt : null;
      // Agent outlines: the outermost touched nodes, for 1.2 s, fading at the end.
      const now = Date.now();
      const touches = useDesign.getState().touches[p.entry.path] ?? [];
      let anim = false;
      for (const t of touches) {
        const age = now - t.at;
        if (age > 1200) continue;
        anim = true;
        const ids = t.ids.filter((i) => p.doc.nodes[i]);
        const set = new Set(ids);
        const top = ids.filter((i) => {
          let at = p.doc.nodes[i]?.parent;
          for (let k = 0; at && k < 64; k++) {
            if (set.has(at)) return false;
            at = p.doc.nodes[at]?.parent;
          }
          return true;
        });
        const bs = top.slice(0, 40).map(absBox).filter((b): b is Box => !!b);
        if (!bs.length) continue;
        const who = whoOf(t.author, t.provider, t.chat, t.call);
        m.touches.push({ boxes: bs, label: touchLabel(who.name, t.label, ids.length), tint: colourOf(who), alpha: age < 900 ? 1 : Math.max(0, 1 - (age - 900) / 300) });
      }
      drawOverlay(ctx, m, cam, size, pageColors(p.doc, p.page));
      return anim;
    };

    // ---- sizing ----
    const resize = () => {
      const r = wrapEl.getBoundingClientRect();
      const dpr = window.devicePixelRatio || 1;
      const w = Math.max(0, Math.round(r.width));
      const h = Math.max(0, Math.round(r.height));
      S.current.size = { w, h, dpr };
      for (const c of [sceneC, overC]) {
        c.width = Math.round(w * dpr);
        c.height = Math.round(h * dpr);
      }
      canvasSizes.set(P.current.panelKey, { w, h });
      setBox((b) => (b.w === w && b.h === h ? b : { w, h }));
      request.current(true);
      if (w > 0 && h > 0) maybeFit();
    };
    const ro = new ResizeObserver(resize);
    ro.observe(wrapEl);

    /** A camera nobody moved follows the page's content and what is being sketched on it: the first frame appears centred. */
    const maybeFit = () => {
      const p = P.current;
      if (userMoved.has(p.camKey) && useCams.getState().cams[p.camKey]) return;
      const box = union([...(sketchedAt.get(p.camKey) ?? []), ...childrenOf(p.doc, p.page).filter((i) => p.doc.nodes[i]?.visible !== false).map((i) => absBox(i)).filter((b): b is Box => !!b)]);
      const { w, h } = S.current.size;
      if (!w || !h) return;
      // Following the content never zooms in past 100 %: a small first frame shows at its real size.
      const next = box ? fitCamera(box, { w, h }, 56, 1) : { x: -w / 2, y: -h / 2, zoom: 1 };
      const cur = useCams.getState().cams[p.camKey];
      if (cur && cur.x === next.x && cur.y === next.y && cur.zoom === next.zoom) return;
      useCams.setState((s) => ({ cams: { ...s.cams, [p.camKey]: next } }));
    };
    refit.current = maybeFit;

    const unsubCam = useCams.subscribe((s, prev) => {
      if (s.cams[P.current.camKey] !== prev.cams[P.current.camKey]) request.current(true);
    });
    const unsubAnim = onAnims((path) => {
      if (path === P.current.entry.path) request.current(true);
    });
    const unsubTouch = useDesign.subscribe((s, prev) => {
      const k = P.current.entry.path;
      if (s.touches[k] !== prev.touches[k]) request.current();
    });

    // ---- picking ----
    const pageAt = (e: { clientX: number; clientY: number }): { sx: number; sy: number; px: number; py: number } => {
      const r = overC.getBoundingClientRect();
      const sx = e.clientX - r.left;
      const sy = e.clientY - r.top;
      const [px, py] = toPage(camOf(), sx, sy);
      return { sx, sy, px, py };
    };
    const hitsFor = (px: number, py: number): string[] => {
      const p = P.current;
      const waiting = waitingIds(p.entry.path, performance.now());
      const unseen = (id: string) => {
        for (let at: string | undefined = id, k = 0; at && k < 64; at = p.doc.nodes[at]?.parent, k++) if (waiting.has(at)) return true;
        return false;
      };
      return hitsAt(p.items, px, py, 3 / camOf().zoom).filter((id) => !lockedOrHidden(p.doc, id) && !(waiting.size && unseen(id)));
    };
    const labelAt = (sx: number, sy: number): string | null => {
      const cam = camOf();
      for (let i = P.current.tops.length - 1; i >= 0; i--) {
        const it = P.current.tops[i];
        const r = labelRect(it, cam, sctx);
        if (r && sx >= r.x - 2 && sx <= r.x + r.w + 4 && sy >= r.y && sy <= r.y + r.h + 4) return it.id;
      }
      return null;
    };
    const pinAt = (sx: number, sy: number): Pin | null => {
      const cam = camOf();
      for (const pin of [...P.current.ui.pins].reverse()) {
        const [x, y] = toScreen(cam, pin.x, pin.y);
        if (Math.hypot(x - sx, y - sy) <= 12) return pin;
      }
      return null;
    };
    const selUnionScreen = (): Box | null => {
      const u = union(shownBoxes().map((b) => b.box));
      if (!u) return null;
      const cam = camOf();
      const [x, y] = toScreen(cam, u.x, u.y);
      return { x, y, w: u.w * cam.zoom, h: u.h * cam.zoom };
    };
    /** The selection's outline: one turned node keeps its own corners (resizing in its axes); else the union box. */
    const selGeom = (): { quad: [number, number][]; oriented: boolean; ids: string[]; resize: boolean } | null => {
      const dd = curDoc();
      const boxes = shownBoxes();
      if (!boxes.length) return null;
      const ids = outermost(dd, boxes.map((b) => b.id));
      const turned = boxes.some((b) => isRotated(dd, b.id));
      if (ids.length === 1 && turned) return { quad: worldQuad(dd, ids[0]), oriented: true, ids, resize: true };
      const u = union(boxes.map((b) => b.box))!;
      return { quad: [[u.x, u.y], [u.x + u.w, u.y], [u.x + u.w, u.y + u.h], [u.x, u.y + u.h]], oriented: false, ids, resize: !turned };
    };
    const HANDLE_NAMES: Handle[] = ["nw", "n", "ne", "e", "se", "s", "sw", "w"];
    /** The resize handle of a turned selection under a screen point. */
    const orientHandleAt = (quad: [number, number][], sx: number, sy: number): Handle | null => {
      const cam = camOf();
      const [a, b, c, d] = quad.map(([x, y]) => toScreen(cam, x, y));
      const mid = (p: [number, number], q: [number, number]): [number, number] => [(p[0] + q[0]) / 2, (p[1] + q[1]) / 2];
      const pts = [a, mid(a, b), b, mid(b, c), c, mid(c, d), d, mid(d, a)];
      const lenW = Math.hypot(b[0] - a[0], b[1] - a[1]);
      const lenH = Math.hypot(d[0] - a[0], d[1] - a[1]);
      const half = (HANDLE_SIZE + 6) / 2;
      for (let i = 0; i < 8; i++) {
        if (i % 2 === 1 && (i === 1 || i === 5 ? lenW : lenH) < HANDLE_SIZE * 3) continue;
        if (Math.abs(sx - pts[i][0]) <= half && Math.abs(sy - pts[i][1]) <= half) return HANDLE_NAMES[i];
      }
      return null;
    };
    /** Which corner's rotate zone (6-16 px outside it) the screen point is in. */
    const rotZoneAt = (quad: [number, number][], sx: number, sy: number): number | null => {
      const cam = camOf();
      return rotateZone(quad.map(([x, y]) => toScreen(cam, x, y)), sx, sy);
    };
    /** The same placing with a changed node set (a drag's preview), as a document and its draw list. */
    const withNodes = (changes: Map<string, Partial<DNode>>): { doc: Doc; items: Item[] } => {
      const p = P.current;
      const nodes = { ...p.doc.nodes };
      for (const [id, c] of changes) if (nodes[id]) nodes[id] = { ...nodes[id], ...c };
      const doc = { ...p.doc, nodes };
      return { doc, items: drawList(doc, p.page) };
    };
    const othersFor = (ids: string[]): Box[] => {
      const p = P.current;
      const first = p.doc.nodes[ids[0]];
      if (!first) return [];
      const parent = first.parent;
      const out: Box[] = [];
      const view = visibleRect(camOf(), S.current.size);
      const grow = { x: view.x - view.w, y: view.y - view.h, w: view.w * 3, h: view.h * 3 };
      for (const sid of childrenOf(p.doc, parent)) {
        if (ids.includes(sid)) continue;
        const n = p.doc.nodes[sid];
        if (!n || n.visible === false) continue;
        const b = absBox(sid)!;
        if (b.x > grow.x + grow.w || b.y > grow.y + grow.h || b.x + b.w < grow.x || b.y + b.h < grow.y) continue;
        out.push(b);
        if (out.length > 400) break;
      }
      const pn = p.doc.nodes[parent];
      if (pn) out.push({ ...absOf(p.doc, parent), w: pn.w, h: pn.h });
      return out;
    };
    const frameParent = (id: string): string => {
      const d = P.current.doc;
      let at = d.nodes[id]?.parent;
      for (let i = 0; at && d.nodes[at] && i < 64; i++) {
        const n = d.nodes[at];
        if (n.type === "frame" || n.type === "component") return at;
        at = n.parent;
      }
      return P.current.page;
    };

    const setSel = (ids: string[]) => {
      const cur = P.current.ui.selection;
      if (cur.length === ids.length && cur.every((v, i) => v === ids[i])) return;
      setUi(P.current.panelKey, { selection: ids });
    };

    const setCursor = (c: string) => {
      if (S.current.cursor !== c) {
        S.current.cursor = c;
        overC.style.cursor = c;
      }
    };

    // ---- vector point editing ----
    const pageGuides = () => P.current.doc.pages.find((pg) => pg.id === P.current.page)?.guides ?? [];
    const enterEdit = (id: string) => {
      const n = P.current.doc.nodes[id];
      if (!n || n.type !== "vector" || n.master || !n.paths?.length) return;
      S.current.vec = { id, paths: n.paths.map((q) => ({ ...q, points: q.points.map((pt) => ({ ...pt })) })), sel: [] };
      S.current.hover = null;
      setSel([id]);
      request.current();
    };
    const exitEdit = () => {
      const st = S.current;
      if (!st.vec) return;
      st.vec = null;
      if (st.drag && (st.drag.kind === "vecMove" || st.drag.kind === "vecHandle" || st.drag.kind === "vecMarquee")) st.drag = null;
      st.marquee = null;
      request.current();
    };
    /** Every edit of a vector is one `update {paths}` (with x, y, w, h following the new bounds). */
    const commitEdit = (label = "Edit path") => {
      const v = S.current.vec;
      const n = v && P.current.doc.nodes[v.id];
      if (!v || !n) return;
      if (!v.paths.length) {
        exitEdit();
        P.current.actions.del([v.id]);
        return;
      }
      void P.current.actions.send([vectorUpdateOp(v.id, { x: n.x, y: n.y }, v.paths)], label);
    };
    ctl.current.enterEdit = enterEdit;
    ctl.current.exitEdit = exitEdit;

    // ---- the pen ----
    const finishPen = () => {
      const st = S.current;
      const sess = st.pen;
      st.pen = null;
      if (st.drag?.kind === "pen") st.drag = null;
      request.current();
      if (!sess) return;
      const sub = penFinish({ ...sess.state, dragging: false });
      const p = P.current;
      if (!sub) return;
      if (sess.cont) {
        const n = p.doc.nodes[sess.cont.id];
        if (!n) return;
        const o = absOf(p.doc, sess.cont.id);
        const paths = shiftPaths(sess.cont.paths.map((q, i) => (i === sess.cont!.sub ? sub : q)), -o.x, -o.y);
        void p.actions.send([vectorUpdateOp(sess.cont.id, { x: n.x, y: n.y }, paths)], "Continue path", [sess.cont.id]);
        return;
      }
      const id = newId(p.doc, "vector");
      void p.actions.send([vectorCreateOp(id, sess.parent, sess.origin, [sub])], addLabel("vector"), [id]).then((ok) => ok && p.actions.setTool("move"));
    };
    ctl.current.finishPen = finishPen;

    // ---- guides ----
    /** The ruler a guide drag is over (where letting go deletes the guide). */
    const overRuler = (axis: "x" | "y", sx: number, sy: number) => {
      const edge = useView.getState().rulers ? RULER : 0;
      return axis === "x" ? sx < edge : sy < edge;
    };
    const guideAt = (sx: number, sy: number): number | null => {
      const cam = camOf();
      const gs = pageGuides();
      let best: number | null = null;
      let bd = 4;
      gs.forEach((g, i) => {
        const d = Math.abs((g.axis === "x" ? sx : sy) - (g.axis === "x" ? (g.at - cam.x) * cam.zoom : (g.at - cam.y) * cam.zoom));
        if (d <= bd) {
          bd = d;
          best = i;
        }
      });
      return best;
    };
    const commitGuide = () => {
      const st = S.current;
      const gd = st.guideDrag;
      st.guideDrag = null;
      request.current();
      if (!gd) return;
      const gs = pageGuides();
      if (gd.index === null && gd.over) return;
      const next = setGuide(gs, gd.index, gd.axis, gd.over ? null : gd.at);
      if (gd.index !== null && !gd.over && gs[gd.index]?.at === next[gd.index]?.at) return;
      const label = gd.index === null ? "Add guide" : gd.over ? "Remove guide" : "Move guide";
      void P.current.actions.send([{ op: "page", id: P.current.page, guides: next }], label);
    };
    ctl.current.guide = (phase, axis, clientX, clientY) => {
      const r = overC.getBoundingClientRect();
      const sx = clientX - r.left;
      const sy = clientY - r.top;
      const [px, py] = toPage(camOf(), sx, sy);
      const st = S.current;
      if (phase === "start") st.guideDrag = { index: null, axis, at: Math.round(axis === "x" ? px : py), over: true };
      else if (st.guideDrag) {
        st.guideDrag.at = Math.round(axis === "x" ? px : py);
        st.guideDrag.over = clientX < -1e5 || overRuler(axis, sx, sy);
      }
      if (phase === "end") commitGuide();
      else request.current();
    };

    // ---- Alt measurement ----
    const updateMeasure = () => {
      const st = S.current;
      const p = P.current;
      const next = { lines: [] as MeasureLine[], boxes: [] as Box[] };
      const ptr = st.pointer;
      if (st.alt && ptr && !st.drag && SELECTING.has(p.ui.tool) && p.ui.selection.length) {
        const sel = p.ui.selection.filter((i) => p.doc.nodes[i]);
        const from = union(sel.map((i) => absBox(i)).filter((b): b is Box => !!b));
        const hits = hitsFor(ptr.px, ptr.py).filter((id) => !sel.some((s0) => id === s0 || within(p.doc, id, s0)));
        const target = resolveTarget(p.doc, hits, sel, false) ?? hits[0] ?? null;
        const tb = target && !sel.includes(target) ? absBox(target) : null;
        if (from && tb) {
          next.lines = measure(from, tb);
          next.boxes = [tb];
        }
      }
      const cur = st.measure;
      if (cur.lines.length || next.lines.length || cur.boxes.length !== next.boxes.length || cur.boxes[0] !== next.boxes[0]) {
        st.measure = next;
        request.current();
      }
    };

    // ---- the eyedropper (asked by the colour picker): a click reads the scene's pixel under the pointer ----
    const sampleAt = (sx: number, sy: number): string | null => {
      const dpr = S.current.size.dpr;
      try {
        const d = sctx.getImageData(Math.round(sx * dpr), Math.round(sy * dpr), 1, 1).data;
        const h = (n: number) => n.toString(16).padStart(2, "0");
        return `#${h(d[0])}${h(d[1])}${h(d[2])}`.toUpperCase();
      } catch {
        return null;
      }
    };
    const offEye = onEyedropperRequest((cb) => {
      S.current.eyedrop = cb;
      S.current.eyedropAt = null;
      setCursor("crosshair");
      request.current();
    });
    const endEye = (hex: string | null) => {
      const cb = S.current.eyedrop;
      S.current.eyedrop = null;
      S.current.eyedropAt = null;
      request.current();
      cb?.(hex);
    };

    // ---- pointer down ----
    const down = (e: PointerEvent) => {
      if (e.button === 2) return;
      if (S.current.eyedrop && eyedropperActive()) {
        const at = pageAt(e);
        endEye(sampleAt(at.sx, at.sy));
        return;
      }
      const p = P.current;
      // The person is working on this page now: the camera stays where they put it (no following the content, so a
      // frame they draw doesn't make the view jump).
      if (useCams.getState().cams[p.camKey]) userMoved.add(p.camKey);
      const root = rootEl();
      if (root && document.activeElement !== root && !(document.activeElement instanceof HTMLTextAreaElement && document.activeElement.closest("[data-design-text-editor]"))) root.focus({ preventScroll: true });
      const { sx, sy, px, py } = pageAt(e);
      const cam = camOf();
      overC.setPointerCapture(e.pointerId);
      const tool = p.ui.tool;
      if (e.button === 1 || input.current?.space || tool === "hand") {
        S.current.drag = { kind: "pan", sx, sy, cam };
        setCursor("grabbing");
        return;
      }
      S.current.pointer = { sx, sy, px, py };
      S.current.measure = { lines: [], boxes: [] };
      const pin = tool === "move" || tool === "pin" ? pinAt(sx, sy) : null;
      if (pin) {
        pinEditRef.current = pin.n;
        setPinEdit(pin.n);
        return;
      }
      if (tool === "pin") {
        const hit = hitsFor(px, py)[0] ?? null;
        const n = p.ui.pins.reduce((m, q) => Math.max(m, q.n), 0) + 1;
        const np: Pin = { n, node: hit, x: Math.round(px * 10) / 10, y: Math.round(py * 10) / 10, note: "" };
        setUi(p.panelKey, { pins: [...p.ui.pins, np] });
        pinEditRef.current = n;
        setPinEdit(n);
        return;
      }
      if (tool === "image") {
        void p.actions.addImage({ x: px, y: py });
        return;
      }
      if (DRAW_TOOLS.includes(tool as DrawTool)) {
        const parent = dropParent(p.doc, hitsFor(px, py), []) ?? p.page;
        const origin = parent === p.page ? { x: 0, y: 0 } : absOf(p.doc, parent);
        S.current.drag = { kind: "draw", tool: tool as DrawTool, from: [px, py], parent, origin, sx, sy, started: false, box: null };
        return;
      }
      if (tool === "slice" || tool === "pencil" || tool === "pen") {
        const st = S.current;
        const frameUnder = () => {
          const parent = dropParent(p.doc, hitsFor(px, py), []) ?? p.page;
          return { parent, origin: parent === p.page ? { x: 0, y: 0 } : absOf(p.doc, parent) };
        };
        if (tool === "slice") {
          st.drag = { kind: "slice", from: [px, py], ...frameUnder(), sx, sy, started: false, box: null };
          return;
        }
        if (tool === "pencil") {
          st.pencil = [[px, py]];
          st.drag = { kind: "pencil", points: st.pencil, ...frameUnder() };
          request.current();
          return;
        }
        // The pen: a click adds a corner point, a drag pulls handles out; the first point closes; an open path's end continues.
        const tol = GRAB / cam.zoom;
        if (!st.pen) {
          const sid = p.ui.selection.length === 1 ? p.ui.selection[0] : null;
          const vn = sid ? p.doc.nodes[sid] : null;
          if (sid && vn && vn.type === "vector" && !vn.master && vn.paths?.length) {
            const o = absOf(p.doc, sid);
            const pagePaths = shiftPaths(vn.paths, o.x, o.y);
            const hit = endpointHit(pagePaths, px, py, tol);
            if (hit) {
              const c = continueFrom(pagePaths, hit);
              const po = vn.parent && p.doc.nodes[vn.parent] ? absOf(p.doc, vn.parent) : { x: 0, y: 0 };
              st.pen = { state: { points: c.paths[hit.sub].points, closed: false, dragging: false }, parent: vn.parent, origin: po, pointer: [px, py], cont: { id: sid, sub: hit.sub, paths: c.paths } };
              request.current();
              return;
            }
          }
          st.pen = { state: { points: [], closed: false }, ...frameUnder(), pointer: [px, py], cont: null };
        }
        const sess = st.pen;
        sess.state = penDown(sess.state, px, py, tol);
        sess.pointer = [px, py];
        if (sess.state.closed) return finishPen();
        st.drag = { kind: "pen" };
        request.current();
        return;
      }
      // Move and Scale tools.
      const sel = p.ui.selection.filter((i) => p.doc.nodes[i]);
      // A guide is picked up where it is.
      if (SELECTING.has(tool) && !S.current.vec) {
        const gi = guideAt(sx, sy);
        if (gi !== null) {
          const g = pageGuides()[gi];
          S.current.guideDrag = { index: gi, axis: g.axis, at: g.at, over: false };
          S.current.drag = { kind: "guide" };
          return;
        }
      }
      // Point editing of a vector: points, handles, segments, marquee.
      const vec = S.current.vec;
      if (vec && tool === "move" && p.doc.nodes[vec.id]) {
        const o = absOf(p.doc, vec.id);
        const lx = px - o.x;
        const ly = py - o.y;
        const r = GRAB / cam.zoom;
        const keyOf = (q: PointRef) => `${q.sub}:${q.i}`;
        const hh = hitHandle(handlesOfSelected(vec.paths, new Set(vec.sel.map(keyOf))), lx, ly, r);
        if (hh) {
          S.current.drag = { kind: "vecHandle", base: vec.paths, sub: hh.sub, i: hh.i, which: (hh as PointRef & { which: Which }).which };
          return;
        }
        const hp = hitPoint(vec.paths, lx, ly, r);
        if (hp) {
          if (e.altKey) {
            vec.paths = toggleSmooth(vec.paths, hp.sub, hp.i);
            vec.sel = [hp];
            commitEdit("Toggle smooth point");
            request.current();
            return;
          }
          const on = vec.sel.some((q) => keyOf(q) === keyOf(hp));
          if (e.shiftKey) {
            vec.sel = on ? vec.sel.filter((q) => keyOf(q) !== keyOf(hp)) : [...vec.sel, hp];
            request.current();
            if (on) return;
          } else if (!on) vec.sel = [hp];
          S.current.drag = { kind: "vecMove", base: vec.paths, refs: [...vec.sel], from: [px, py], sx, sy, started: false, inserted: false };
          request.current();
          return;
        }
        const seg = nearestOnPath(vec.paths, lx, ly);
        if (seg && seg.dist <= r && seg.t > 0.001 && seg.t < 0.999) {
          const inserted = insertPoint(vec.paths, seg.sub, seg.seg, seg.t);
          vec.paths = inserted;
          vec.sel = [{ sub: seg.sub, i: seg.seg + 1 }];
          S.current.drag = { kind: "vecMove", base: inserted, refs: [...vec.sel], from: [px, py], sx, sy, started: false, inserted: true };
          request.current();
          return;
        }
        const other = resolveTarget(p.doc, hitsFor(px, py), sel, e.metaKey || e.ctrlKey);
        if (!other || other === vec.id) {
          if (!e.shiftKey) vec.sel = [];
          S.current.drag = { kind: "vecMarquee", from: [px, py], base: e.shiftKey ? [...vec.sel] : [], sx, sy, started: false };
          request.current();
          return;
        }
        exitEdit();
      }
      const un = selUnionScreen();
      const resizable = !sel.some((i) => p.doc.nodes[i]?.master);
      const geo = un && resizable ? selGeom() : null;
      if (geo?.oriented && !p.ui.selection.some((i) => p.doc.nodes[i]?.locked)) {
        const h = orientHandleAt(geo.quad, sx, sy);
        const n = p.doc.nodes[geo.ids[0]];
        if (h && n) {
          S.current.drag = { kind: "resizeRot", id: geo.ids[0], handle: h, centre: worldCentre(p.doc, geo.ids[0]), angle: worldAngle(p.doc, geo.ids[0]), w: n.w, h: n.h, from: { x: px, y: py }, sx, sy, started: false, fields: null };
          return;
        }
      }
      if (geo && !p.ui.selection.some((i) => p.doc.nodes[i]?.locked)) {
        const z = !labelAt(sx, sy) ? rotZoneAt(geo.quad, sx, sy) : null;
        const hitsHandle = !geo.oriented && geo.resize && !!un && !!handleAt(un, sx, sy, HANDLE_SIZE + 6);
        if (z !== null && !hitsHandle) {
          const ids = geo.ids.filter((i) => p.doc.nodes[i]);
          const pivot = { x: (geo.quad[0][0] + geo.quad[2][0]) / 2, y: (geo.quad[0][1] + geo.quad[2][1]) / 2 };
          S.current.drag = { kind: "rotate", ids, pivot, from: { x: px, y: py }, sx, sy, started: false, delta: 0, base: ids.map((id) => ({ id, centre: worldCentre(p.doc, id), angle: worldAngle(p.doc, id) })) };
          return;
        }
      }
      if (un && resizable && (!geo || geo.resize)) {
        const h = handleAt(un, sx, sy, HANDLE_SIZE + 6);
        if (h) {
          const ids = outermost(p.doc, sel);
          const boxes = ids.map((id) => ({ id, box: absBox(id)! })).filter((b) => b.box);
          const start = union(boxes.map((b) => b.box))!;
          S.current.drag = { kind: "resize", handle: h, ids, start, boxes, others: othersFor(ids), sx, sy, override: new Map(), box: start, scale: tool === "scale", center: false };
          return;
        }
      }
      const lbl = labelAt(sx, sy);
      const hits = lbl ? [lbl] : hitsFor(px, py);
      const target = resolveTarget(p.doc, hits, sel, e.metaKey || e.ctrlKey);
      if (!target) {
        const scope = marqueeScope(p.doc, sel, p.page);
        S.current.drag = { kind: "marquee", from: [px, py], scope, base: e.shiftKey ? sel : [], sx, sy, started: false };
        if (!e.shiftKey) setSel([]);
        return;
      }
      const tn = p.doc.nodes[target];
      const blank = !lbl && !e.shiftKey && (tn.type === "frame" || tn.type === "component") && p.doc.nodes[tn.parent] === undefined && (tn.children?.length ?? 0) > 0 && !sel.includes(target) && hits[0] === target;
      let nextSel = sel;
      if (e.shiftKey) nextSel = clickSelection(sel, target, true);
      else if (!sel.includes(target)) nextSel = [target];
      if (!blank) setSel(nextSel);
      const ids = outermost(p.doc, blank ? [target] : nextSel).filter((i) => p.doc.nodes[i]);
      if (!ids.length || (e.shiftKey && !nextSel.includes(target))) return;
      const boxes = ids.map((id) => ({ id, box: absBox(id)! }));
      if (ids.some((i) => p.doc.nodes[i].locked)) return;
      const moved = new Set<string>();
      for (const id of ids) for (const s of subtree(p.doc, id)) moved.add(s);
      S.current.drag = { kind: "move", ids, target, sx, sy, p: [px, py], started: false, boxes, union: union(boxes.map((b) => b.box))!, others: othersFor(ids), moved, dx: 0, dy: 0, drop: frameParent(ids[0]), layout: null, blank, shift: e.shiftKey, dup: false };
    };

    /** The fields each node of a turning drag has at its current angle. */
    const rotatedFields = (d: Extract<Drag, { kind: "rotate" }>): Map<string, Partial<DNode>> => {
      const doc = P.current.doc;
      const out = new Map<string, Partial<DNode>>();
      for (const b of d.base) {
        const n = doc.nodes[b.id];
        if (!n) continue;
        const c = rotatePoint(b.centre.x, b.centre.y, d.pivot.x, d.pivot.y, d.delta);
        const f = placeWorld(doc, b.id, { x: c[0], y: c[1] }, b.angle + d.delta, n.w, n.h);
        out.set(b.id, { x: f.x, y: f.y, rotation: f.rotation || undefined });
      }
      return out;
    };

    // ---- pointer move ----
    const move = (e: PointerEvent) => {
      const p = P.current;
      const st = S.current;
      const cam = camOf();
      const { sx, sy, px, py } = pageAt(e);
      const d = st.drag;
      st.pointer = { sx, sy, px, py };
      st.alt = e.altKey;
      if (st.eyedrop && eyedropperActive()) {
        const c = sampleAt(sx, sy);
        st.eyedropAt = c ? { x: sx, y: sy, color: c } : null;
        setCursor("crosshair");
        request.current();
        return;
      }
      if (!d) {
        // Hover and cursor.
        const tool = p.ui.tool;
        let cursor = input.current?.space || tool === "hand" ? "grab" : SELECTING.has(tool) ? "default" : "crosshair";
        let hover: string | null = null;
        if (st.pen) {
          st.pen.pointer = [px, py];
          request.current();
        }
        if (SELECTING.has(tool) && !input.current?.space) {
          const un = selUnionScreen();
          const sel = p.ui.selection;
          const resizable = !sel.some((i) => p.doc.nodes[i]?.master);
          const vec = st.vec;
          const geo = un && resizable && !vec ? selGeom() : null;
          const locked = sel.some((i) => p.doc.nodes[i]?.locked);
          const oh = geo?.oriented ? orientHandleAt(geo.quad, sx, sy) : null;
          const h = oh ?? (un && resizable && !vec && (!geo || (geo.resize && !geo.oriented)) ? handleAt(un, sx, sy, HANDLE_SIZE + 6) : null);
          const zone = !h && geo && !locked && !labelAt(sx, sy) ? rotZoneAt(geo.quad, sx, sy) : null;
          const gi = vec ? null : guideAt(sx, sy);
          if (h) cursor = geo?.oriented ? resizeCursor(h, worldAngle(curDoc(), geo.ids[0])) : CURSOR[h];
          else if (zone !== null && geo) cursor = rotateCursor((geo.oriented ? worldAngle(curDoc(), geo.ids[0]) : 0) + zone * 90);
          else if (gi !== null) cursor = pageGuides()[gi].axis === "x" ? "col-resize" : "row-resize";
          else if (pinAt(sx, sy)) cursor = "pointer";
          else if (vec && p.doc.nodes[vec.id]) {
            const o = absOf(p.doc, vec.id);
            const near = hitPoint(vec.paths, px - o.x, py - o.y, GRAB / cam.zoom) || hitHandle(handlesOfSelected(vec.paths, new Set(vec.sel.map((q) => `${q.sub}:${q.i}`))), px - o.x, py - o.y, GRAB / cam.zoom);
            if (near) cursor = "pointer";
          } else {
            const lbl = labelAt(sx, sy);
            const hits = lbl ? [lbl] : hitsFor(px, py);
            hover = resolveTarget(p.doc, hits, sel, e.metaKey || e.ctrlKey);
          }
        }
        if (hover !== st.hover) {
          st.hover = hover;
          request.current();
        }
        updateMeasure();
        setCursor(cursor);
        return;
      }
      // Drags with their own bookkeeping (no screen-space start).
      if (d.kind === "pen") {
        const sess = st.pen;
        if (sess) {
          sess.pointer = [px, py];
          if (sess.state.dragging) sess.state = penDrag(sess.state, px, py);
          request.current();
        }
        return;
      }
      if (d.kind === "pencil") {
        const last = d.points[d.points.length - 1];
        if (Math.hypot(px - last[0], py - last[1]) * cam.zoom >= 1.5) {
          d.points.push([px, py]);
          st.pencil = d.points;
          request.current();
        }
        return;
      }
      if (d.kind === "guide") {
        const gd = st.guideDrag;
        if (gd) {
          gd.at = Math.round(gd.axis === "x" ? px : py);
          gd.over = overRuler(gd.axis, sx, sy);
          request.current();
        }
        return;
      }
      if (d.kind === "vecHandle") {
        const vec = st.vec;
        const n = vec && p.doc.nodes[vec.id];
        if (!vec || !n) return;
        const o = absOf(p.doc, vec.id);
        let lx = px - o.x;
        let ly = py - o.y;
        if (e.shiftKey) {
          const pt = d.base[d.sub]?.points[d.i];
          if (pt) {
            const [cx, cy] = constrain45(lx - pt.x, ly - pt.y);
            lx = pt.x + cx;
            ly = pt.y + cy;
          }
        }
        vec.paths = moveHandle(d.base, d.sub, d.i, d.which, lx, ly, e.altKey ? "free" : "mirror");
        request.current();
        return;
      }
      const dxs = sx - d.sx;
      const dys = sy - d.sy;
      const thr = Math.hypot(dxs, dys) > 3;
      if (d.kind === "pan") {
        const next = { ...d.cam, x: d.cam.x - dxs / d.cam.zoom, y: d.cam.y - dys / d.cam.zoom };
        p.actions.setCamera(next);
      } else if (d.kind === "vecMove") {
        const vec = st.vec;
        if (!vec) return;
        if (!d.started) {
          if (!thr && !d.inserted) return;
          d.started = true;
        }
        let dx = px - d.from[0];
        let dy = py - d.from[1];
        if (e.shiftKey) [dx, dy] = constrain45(dx, dy);
        vec.paths = movePoints(d.base, d.refs, dx, dy);
        request.current();
      } else if (d.kind === "vecMarquee") {
        const vec = st.vec;
        if (!vec || !p.doc.nodes[vec.id]) return;
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        const o = absOf(p.doc, vec.id);
        const b = boxFromDrag({ x: d.from[0], y: d.from[1] }, { x: px, y: py });
        st.marquee = b;
        const inside = pointsIn(vec.paths, { x: b.x - o.x, y: b.y - o.y, w: b.w, h: b.h });
        const seen = new Set(d.base.map((q) => `${q.sub}:${q.i}`));
        vec.sel = [...d.base, ...inside.filter((q) => !seen.has(`${q.sub}:${q.i}`))];
        request.current();
      } else if (d.kind === "slice") {
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        d.box = boxFromDrag({ x: d.from[0], y: d.from[1] }, { x: px, y: py }, { shift: e.shiftKey, alt: e.altKey });
        st.drawing = d.box;
        request.current();
      } else if (d.kind === "move") {
        if (!d.started) {
          if (!thr) return;
          if (d.blank) {
            // A drag from an artboard's blank area marquees inside it.
            st.drag = { kind: "marquee", from: d.p, scope: d.target, base: [], sx: d.sx, sy: d.sy, started: true };
            setSel([]);
            return move(e);
          }
          d.started = true;
        }
        let dx = px - d.p[0];
        let dy = py - d.p[1];
        if (e.shiftKey) [dx, dy] = dominantAxis(dx, dy);
        d.dup = e.altKey;
        // Where would it land? The top-most frame under the pointer that isn't itself or inside it.
        const hits = hitsFor(px, py);
        const drop = dropParent(p.doc, hits, d.ids) ?? p.page;
        d.drop = drop;
        const first = p.doc.nodes[d.ids[0]];
        const dropNode = p.doc.nodes[drop];
        const inLayout = !!dropNode?.layout && !!first && !first.absolute && !dropNode.master && dropNode.type !== "instance";
        st.guides = [];
        st.line = null;
        d.layout = null;
        if (inLayout) {
          const sibs = childrenOf(p.doc, drop)
            .filter((i) => !d.ids.includes(i) && p.doc.nodes[i] && p.doc.nodes[i].visible !== false && !p.doc.nodes[i].absolute)
            .map((i) => absBox(i)!);
          const dir = dropNode.layout!.dir;
          const index = layoutDropIndex(sibs, dir, dir === "row" ? px : py);
          const pb = { ...absOf(p.doc, drop), w: dropNode.w, h: dropNode.h };
          st.line = insertionLine(sibs, index, dir, pb);
          d.layout = { parent: drop, index };
        } else if (!e.ctrlKey) {
          const mv = { x: d.union.x + dx, y: d.union.y + dy, w: d.union.w, h: d.union.h };
          const snap = snapMove(mv, d.others, 5 / cam.zoom);
          let sdx = snap.dx;
          let sdy = snap.dy;
          let shown = snap.guides;
          // The page's guides and the layout-grid edges of the frame it is moving in snap too, and win over the neighbours.
          const gridE = dropNode && isFramelike(dropNode) ? gridEdges(p.doc, drop) : { xs: [], ys: [] };
          const gs = pageGuides();
          const ls = snapToLines(mv, [...guideXs(gs), ...gridE.xs], [...guideYs(gs), ...gridE.ys], 5 / cam.zoom);
          if (ls.x !== null) {
            sdx = e.shiftKey && dx === 0 ? 0 : ls.dx;
            shown = shown.filter((g) => g.axis !== "x");
            shown.push({ kind: "line", axis: "x", at: ls.x, from: mv.y - 24, to: mv.y + mv.h + 24 });
          }
          if (ls.y !== null) {
            sdy = e.shiftKey && dy === 0 ? 0 : ls.dy;
            shown = shown.filter((g) => g.axis !== "y");
            shown.push({ kind: "line", axis: "y", at: ls.y, from: mv.x - 24, to: mv.x + mv.w + 24 });
          }
          dx += sdx;
          dy += sdy;
          st.guides = shown;
        }
        // Snap to the pixel grid: the moved box lands on whole page units (unless the box itself started between them).
        if (!d.layout) {
          if (Number.isInteger(d.union.x)) dx = Math.round(d.union.x + dx) - d.union.x;
          if (Number.isInteger(d.union.y)) dy = Math.round(d.union.y + dy) - d.union.y;
        }
        d.dx = dx;
        d.dy = dy;
        st.dropHi = drop !== frameParent(d.ids[0]) && drop !== p.page ? drop : null;
        // Alt: the original stays and a dashed copy shows where the duplicate lands.
        st.preview = d.dup ? null : { moved: d.moved, dx, dy };
        st.ghosts = d.dup ? d.boxes.map((b) => ({ ...b.box, x: b.box.x + dx, y: b.box.y + dy })) : [];
        request.current(true);
      } else if (d.kind === "rotate") {
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        let delta = rotateDrag(d.pivot, d.from, { x: px, y: py }, 0, false);
        if (e.shiftKey) delta = d.base.length === 1 ? snapAngle(d.base[0].angle + delta) - d.base[0].angle : snapAngle(delta);
        d.delta = normaliseAngle(delta);
        st.pdoc = withNodes(rotatedFields(d));
        request.current(true);
      } else if (d.kind === "resizeRot") {
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        const box = resizeRotated({ x: d.centre.x - d.w / 2, y: d.centre.y - d.h / 2, w: d.w, h: d.h }, d.angle, d.handle, px - d.from.x, py - d.from.y, { ratio: e.shiftKey, center: e.altKey, min: 1 });
        const f = placeWorld(p.doc, d.id, { x: box.x + box.w / 2, y: box.y + box.h / 2 }, d.angle, box.w, box.h);
        d.fields = f;
        st.pdoc = withNodes(new Map([[d.id, { x: f.x, y: f.y, w: f.w, h: f.h }]]));
        request.current(true);
      } else if (d.kind === "resize") {
        const z = cam.zoom;
        let dx = dxs / z;
        let dy = dys / z;
        d.center = e.altKey;
        let box = resizeBox(d.start, d.handle, dx, dy, { ratio: e.shiftKey || d.scale, center: e.altKey, min: 1 });
        st.guides = [];
        if (!e.ctrlKey && !e.shiftKey && !e.altKey && !d.scale) {
          const r = snapResize(box, { l: d.handle.includes("w"), r: d.handle.includes("e"), t: d.handle.includes("n"), b: d.handle.includes("s") }, d.others, 5 / z);
          box = r.box;
          st.guides = r.guides;
        }
        void dx;
        void dy;
        // Snap to the pixel grid: only the dragged edges land on whole page units.
        if (!d.scale) box = snapResizePixels(d.start, box);
        d.box = box;
        d.override = new Map();
        // Every box proportionally (groups bring their children; a scale brings everything inside).
        d.override = proportionalBoxes(p.doc, d.ids, d.start, box, d.scale);
        st.preview = { moved: new Set(), dx: 0, dy: 0, override: d.override };
        request.current(true);
      } else if (d.kind === "marquee") {
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        const box = boxFromDrag({ x: d.from[0], y: d.from[1] }, { x: px, y: py });
        st.marquee = box;
        const touched = marquee(p.items, box);
        const hit = marqueeTargets(p.doc, touched, d.scope);
        setSel([...new Set([...d.base, ...hit])]);
        request.current();
      } else if (d.kind === "draw") {
        if (!d.started) {
          if (!thr) return;
          d.started = true;
        }
        d.box = boxFromDrag({ x: d.from[0], y: d.from[1] }, { x: px, y: py }, { shift: e.shiftKey && d.tool !== "line", alt: e.altKey });
        st.drawing = d.box;
        request.current();
      }
    };

    // ---- pointer up ----
    const up = (e: PointerEvent) => {
      const p = P.current;
      const st = S.current;
      const d = st.drag;
      st.drag = null;
      overC.releasePointerCapture?.(e.pointerId);
      const clear = (keepPreview = false) => {
        st.guides = [];
        st.line = null;
        st.drawing = null;
        st.marquee = null;
        st.dropHi = null;
        st.ghosts = [];
        st.pencil = null;
        if (!keepPreview) {
          st.preview = null;
          st.pdoc = null;
        }
        request.current(true);
      };
      // A step was sent: the preview stays until the document answers (a failed step puts the layers back).
      const sent = (ops: Op[], label: string, select?: string[]) => {
        clear(true);
        const pv = st.preview;
        const pd = st.pdoc;
        void p.actions.send(ops, label, select).then((ok) => {
          const drop = () => {
            if (st.preview === pv && st.pdoc === pd) {
              st.preview = null;
              st.pdoc = null;
              request.current(true);
            }
          };
          if (!ok) drop();
          else setTimeout(drop, 400);
        });
      };
      if (!d) return;
      if (d.kind === "pan") {
        setCursor(input.current?.space ? "grab" : p.ui.tool === "hand" ? "grab" : "default");
        return;
      }
      if (d.kind === "pen") {
        if (st.pen) st.pen.state = penUp(st.pen.state);
        request.current();
        return;
      }
      if (d.kind === "guide") return commitGuide();
      if (d.kind === "vecMove") {
        if (d.started || d.inserted) commitEdit(d.inserted && !d.started ? "Add point" : "Move points");
        return clear();
      }
      if (d.kind === "vecHandle") {
        commitEdit("Edit handle");
        return clear();
      }
      if (d.kind === "vecMarquee") return clear();
      if (d.kind === "pencil") {
        const pts = d.points;
        clear();
        // Simplify to béziers within ~1.5 screen px, then an open vector with a 2px centre stroke.
        const z = camOf().zoom;
        const fitted = pts.length > 1 ? fitCurve(thinPoints(pts, 1 / z), 1.5 / z) : [];
        if (fitted.length < 2) return;
        const id = newId(p.doc, "vector");
        void p.actions.send([vectorCreateOp(id, d.parent, d.origin, [{ points: fitted, closed: false }], "Pencil")], "Add pencil stroke", [id]);
        return;
      }
      if (d.kind === "slice") {
        const { from, parent, origin } = d;
        const box = d.started && d.box && d.box.w > 1 && d.box.h > 1 ? d.box : { x: from[0], y: from[1], w: 100, h: 100 };
        const id = newId(p.doc, "slice");
        const count = Object.values(p.doc.nodes).filter((n) => n.type === "slice").length + 1;
        clear();
        void p.actions.send([sliceOp(id, parent, origin, { x: Math.round(box.x), y: Math.round(box.y), w: Math.round(box.w), h: Math.round(box.h) }, `Slice ${count}`)], "Add slice", [id]).then((ok) => ok && p.actions.setTool("move"));
        return;
      }
      if (d.kind === "move") {
        if (!d.started) {
          // A click: with several selected, a click on one of them selects just it; an artboard's blank click selects it.
          if (d.blank) setSel([d.target]);
          else if (!d.shift && p.ui.selection.length > 1 && p.ui.selection.includes(d.target)) setSel([d.target]);
          return clear();
        }
        // An agent may have deleted some of them (or the drop target) during the drag: move what is still there.
        const ids = d.ids.filter((id) => !!p.doc.nodes[id]);
        if (!ids.length) return clear();
        const there = (id: string | null) => id === null || !!p.doc.nodes[id] || p.doc.pages.some((pg) => pg.id === id);
        const ops: Op[] = [];
        const names = namesOf(p.doc, ids);
        let label = stepLabel("Move", names);
        // Alt-drag: the copies are made first (the paste machinery, in the originals' parents), then moved like the originals would be: one step.
        let mover = ids;
        const copyOf = new Map<string, string>();
        if (d.dup) {
          const byParent = new Map<string, string[]>();
          for (const id of ids) byParent.set(p.doc.nodes[id].parent, [...(byParent.get(p.doc.nodes[id].parent) ?? []), id]);
          const made: string[] = [];
          for (const [parent, list] of byParent) {
            const clip = copyNodes(p.doc, list);
            const r = pasteOps(p.doc, clip, parent, false, 0);
            ops.push(...r.ops);
            made.push(...r.ids);
            if (r.ids.length === clip.roots.length) clip.roots.forEach((root, i) => copyOf.set(root, r.ids[i]));
          }
          if (!made.length) return clear();
          mover = made;
          label = stepLabel("Duplicate", names);
        }
        const target = (id: string) => copyOf.get(id) ?? id;
        if (d.layout) {
          if (!there(d.layout.parent)) return clear();
          ops.push({ op: "reparent", ids: mover, parent: d.layout.parent, index: d.layout.index });
          if (!d.dup) label = stepLabel(frameParent(ids[0]) === d.layout.parent ? "Reorder" : "Move", names);
        } else {
          const dx = Math.round(d.dx * 100) / 100;
          const dy = Math.round(d.dy * 100) / 100;
          if (there(d.drop)) {
            for (const id of ids) {
              if (frameParent(id) !== d.drop && !p.doc.nodes[id]?.master && (!d.dup || copyOf.has(id))) ops.push({ op: "reparent", id: target(id), parent: d.drop });
            }
          }
          if (dx || dy) {
            // Inside a rotated parent a page delta is a turned delta of the parent's own axes: one move per distinct one.
            const groups = new Map<string, { ids: string[]; dx: number; dy: number }>();
            for (const id of ids) {
              const parent = there(d.drop) && frameParent(id) !== d.drop && !p.doc.nodes[id]?.master ? d.drop : p.doc.nodes[id].parent;
              const [ldx, ldy] = parent && p.doc.nodes[parent] && isRotated(p.doc, parent) ? localDelta(p.doc, parent, dx, dy) : [dx, dy];
              const r = (v: number) => Math.round(v * 100) / 100;
              const key = `${r(ldx)},${r(ldy)}`;
              const g = groups.get(key) ?? { ids: [], dx: r(ldx), dy: r(ldy) };
              g.ids.push(target(id));
              groups.set(key, g);
            }
            for (const g of groups.values()) ops.push({ op: "move", ids: g.ids, dx: g.dx, dy: g.dy });
          }
        }
        return ops.length ? sent(ops, label, d.dup ? mover : undefined) : clear();
      }
      if (d.kind === "rotate") {
        if (!d.started || !d.delta) return clear();
        const ops: Op[] = [];
        for (const [id, f] of rotatedFields(d)) ops.push({ op: "update", id, x: f.x, y: f.y, rotation: f.rotation ?? 0 });
        return ops.length ? sent(ops, stepLabel("Rotate", namesOf(p.doc, d.ids))) : clear();
      }
      if (d.kind === "resizeRot") {
        const f = d.fields;
        if (!d.started || !f || !p.doc.nodes[d.id]) return clear();
        const r2 = (v: number) => Math.round(v * 100) / 100;
        return sent([{ op: "update", id: d.id, x: f.x, y: f.y, w: r2(f.w), h: r2(f.h) }], stepLabel("Resize", namesOf(p.doc, [d.id])));
      }
      if (d.kind === "resize") {
        const ids = d.ids.filter((id) => !!p.doc.nodes[id]);
        if (d.scale) {
          // The Scale tool: one `scale` op, so strokes, radii, effects and text scale with the boxes.
          const k = scaleFactor(d.start, d.box);
          if (!ids.length || !(k > 0) || Math.abs(k - 1) < 1e-4) return clear();
          const [ox, oy] = scaleOrigin(d.handle, d.start, d.center);
          const r4 = (v: number) => Math.round(v * 10000) / 10000;
          return sent([{ op: "scale", ids, factor: r4(k), origin: [r4(ox), r4(oy)] }], `${stepLabel("Scale", namesOf(p.doc, ids))} ${factorLabel(k)}`);
        }
        const ops = resizeOps(p.doc, d.override);
        return ops.length ? sent(ops, stepLabel("Resize", namesOf(p.doc, d.ids))) : clear();
      }
      if (d.kind === "marquee") return clear();
      if (d.kind === "draw") {
        const { tool, from, parent, origin } = d;
        const preset = p.ui.preset;
        let box: Box;
        const extra: Record<string, unknown> = {};
        if (d.started && d.box && (d.box.w > 1 || d.box.h > 1)) {
          box = d.box;
          if (tool === "line") {
            const end = pageAt(e);
            if ((end.px > from[0]) !== (end.py > from[1])) extra.flip = true;
          }
        } else {
          const pr = preset === "custom" ? { w: 320, h: 240 } : PRESETS.find((x) => x.id === preset);
          const sz = clickSize(tool, pr);
          box = { x: from[0], y: from[1], w: sz.w, h: sz.h };
          if (tool === "frame" && preset !== "custom") extra.preset = preset;
        }
        const id = newId(p.doc, tool);
        const op = createOp(tool, id, parent, origin, { x: Math.round(box.x), y: Math.round(box.y), w: Math.round(box.w), h: Math.round(box.h) }, extra);
        if (tool === "text") pending.current = id;
        clear();
        // Back to Move at once (not after the round trip), so the toolbar never lags the drawing.
        p.actions.setTool("move");
        void p.actions.send([op], addLabel(tool), [id]).then((ok) => {
          if (!ok) pending.current = null;
          tryEdit();
        });
        return;
      }
    };

    const dbl = (e: MouseEvent) => {
      const p = P.current;
      if (p.ui.tool === "pen" && S.current.pen) {
        // The second click of a double-click added a twin of the last point: drop it and finish.
        const pts = S.current.pen.state.points;
        const a = pts[pts.length - 1];
        const b = pts[pts.length - 2];
        if (a && b && Math.hypot(a.x - b.x, a.y - b.y) * camOf().zoom < 3) S.current.pen.state = { ...S.current.pen.state, points: pts.slice(0, -1) };
        finishPen();
        return;
      }
      if (p.ui.tool !== "move") return;
      if (S.current.vec) return;
      const { sx, sy, px, py } = pageAt(e);
      if (pinAt(sx, sy)) return;
      const lbl = labelAt(sx, sy);
      if (lbl) return; // the name label: nothing to enter
      const hits = hitsFor(px, py);
      const target = enterTarget(p.doc, hits, p.ui.selection);
      if (!target) return;
      const n = p.doc.nodes[target];
      if (n?.type === "text" && !n.master) {
        setSel([target]);
        openEditor(target);
      } else if (n?.type === "vector" && !n.master) enterEdit(target);
      else setSel([target]);
    };

    // ---- wheel: pan, pinch (ctrl) and ⌘ zoom, toward the pointer ----
    const wheel = (e: WheelEvent) => {
      e.preventDefault();
      const cam = camOf();
      const r = overC.getBoundingClientRect();
      const sx = e.clientX - r.left;
      const sy = e.clientY - r.top;
      const unit = e.deltaMode === 1 ? 16 : e.deltaMode === 2 ? 400 : 1;
      if (e.ctrlKey || e.metaKey) {
        const k = Math.exp((-e.deltaY * unit) / (e.ctrlKey ? 100 : 400));
        P.current.actions.setCamera(zoomTo(cam, sx, sy, clampZoom(cam.zoom * k)));
      } else {
        P.current.actions.setCamera({ ...cam, x: cam.x + (e.shiftKey && !e.deltaX ? e.deltaY : e.deltaX) * unit / cam.zoom, y: cam.y + (e.shiftKey && !e.deltaX ? 0 : e.deltaY) * unit / cam.zoom });
      }
    };
    // WebKit's own trackpad pinch arrives as gesture events.
    let g0: Camera | null = null;
    const gStart = (e: Event) => {
      e.preventDefault();
      g0 = camOf();
    };
    const gChange = (e: Event) => {
      e.preventDefault();
      const ge = e as unknown as { scale: number; clientX: number; clientY: number };
      if (!g0) return;
      const r = overC.getBoundingClientRect();
      P.current.actions.setCamera(zoomTo(g0, ge.clientX - r.left, ge.clientY - r.top, g0.zoom * ge.scale));
    };
    const gEnd = (e: Event) => {
      e.preventDefault();
      g0 = null;
    };

    const leave = () => {
      S.current.pointer = null;
      if (!S.current.drag && (S.current.hover || S.current.measure.lines.length)) {
        S.current.hover = null;
        S.current.measure = { lines: [], boxes: [] };
        request.current();
      }
    };

    // Alt alone (no mouse move) starts and stops the measurement.
    const altKey = (e: KeyboardEvent) => {
      if (e.key !== "Alt") return;
      S.current.alt = e.type === "keydown";
      updateMeasure();
    };
    const blur = () => {
      S.current.alt = false;
      updateMeasure();
    };

    /** Keys the pen and the vector editor own (Enter, Escape, Backspace, arrows), before the root's shortcuts. */
    input.current.key = (e) => {
      if (e.metaKey || e.ctrlKey || e.altKey) return false;
      const st = S.current;
      const p = P.current;
      const k = e.key;
      if (st.eyedrop && eyedropperActive()) {
        if (k === "Escape") endEye(null);
        return true;
      }
      if (st.pen) {
        if (k === "Enter" || k === "Escape") return finishPen(), true;
        if (k === "Backspace" || k === "Delete") {
          const pts = st.pen.state.points;
          if (pts.length <= (st.pen.cont ? st.pen.cont.paths[st.pen.cont.sub].points.length : 1)) {
            st.pen = null;
            if (st.drag?.kind === "pen") st.drag = null;
          } else st.pen.state = { ...st.pen.state, points: pts.slice(0, -1), dragging: false };
          request.current();
          return true;
        }
        return false;
      }
      const vec = st.vec;
      if (vec) {
        if (k === "Enter" || k === "Escape") return exitEdit(), true;
        if (k === "Backspace" || k === "Delete") {
          if (!vec.sel.length) {
            exitEdit();
            p.actions.del([vec.id]);
            return true;
          }
          vec.paths = deletePoints(vec.paths, vec.sel);
          vec.sel = [];
          commitEdit("Delete points");
          request.current();
          return true;
        }
        if (k.startsWith("Arrow") && vec.sel.length) {
          const step = e.shiftKey ? 10 : 1;
          vec.paths = movePoints(vec.paths, vec.sel, k === "ArrowLeft" ? -step : k === "ArrowRight" ? step : 0, k === "ArrowUp" ? -step : k === "ArrowDown" ? step : 0);
          commitEdit("Nudge points");
          request.current();
          return true;
        }
        return false;
      }
      // Enter on a selected vector edits its points.
      if (k === "Enter" && SELECTING.has(p.ui.tool) && p.ui.selection.length === 1 && p.doc.nodes[p.ui.selection[0]]?.type === "vector" && !p.doc.nodes[p.ui.selection[0]].master) {
        enterEdit(p.ui.selection[0]);
        return true;
      }
      return false;
    };
    window.addEventListener("keydown", altKey);
    window.addEventListener("keyup", altKey);
    window.addEventListener("blur", blur);

    // Right-click: the layer under the pointer joins (or becomes) the selection, then the Design menu (menus.ts).
    const menu = (e: MouseEvent) => {
      e.preventDefault();
      const p = P.current;
      if (S.current.drag) return;
      const { sx, sy, px, py } = pageAt(e);
      const lbl = labelAt(sx, sy);
      const hits = lbl ? [lbl] : hitsFor(px, py);
      const target = resolveTarget(p.doc, hits, p.ui.selection, e.metaKey);
      const now = !target ? [] : p.ui.selection.includes(target) ? p.ui.selection : [target];
      if (now !== p.ui.selection) setSel(now);
      void showMenu(designMenu(p.actions, p.doc, now, { rename: now.length === 1 ? () => startRename(now[0]) : undefined, shortcuts: openShortcuts }));
    };
    overC.addEventListener("contextmenu", menu);
    overC.addEventListener("pointerdown", down);
    overC.addEventListener("pointermove", move);
    overC.addEventListener("pointerup", up);
    overC.addEventListener("pointercancel", up);
    overC.addEventListener("pointerleave", leave);
    overC.addEventListener("dblclick", dbl);
    overC.addEventListener("wheel", wheel, { passive: false });
    overC.addEventListener("gesturestart", gStart);
    overC.addEventListener("gesturechange", gChange);
    overC.addEventListener("gestureend", gEnd);
    resize();
    return () => {
      cancelAnimationFrame(S.current.raf);
      S.current.raf = 0;
      ro.disconnect();
      unsubCam();
      unsubTouch();
      unsubAnim();
      offAssets();
      scene.dispose();
      overC.removeEventListener("contextmenu", menu);
      overC.removeEventListener("pointerdown", down);
      overC.removeEventListener("pointermove", move);
      overC.removeEventListener("pointerup", up);
      overC.removeEventListener("pointercancel", up);
      overC.removeEventListener("pointerleave", leave);
      overC.removeEventListener("dblclick", dbl);
      overC.removeEventListener("wheel", wheel);
      overC.removeEventListener("gesturestart", gStart);
      overC.removeEventListener("gesturechange", gChange);
      overC.removeEventListener("gestureend", gEnd);
      window.removeEventListener("keydown", altKey);
      window.removeEventListener("keyup", altKey);
      window.removeEventListener("blur", blur);
      offEye();
      if (input.current) input.current.key = null;
      canvasSizes.delete(P.current.panelKey);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- made once; the handlers read everything through P and S
  }, []);

  const refit = useRef<() => void>(() => {});
  const pinEditRef = useRef<number | null>(null);

  // The document, page, selection, theme or editor changed: repaint (the scene only when the document or theme did).
  useEffect(() => {
    S.current.preview = null;
    S.current.dropHi = null;
    request.current(true);
    refit.current();
  }, [doc, page, theme, editing]);
  // The page's theme flips after this component's effects (App applies it, sometimes after the window's glass):
  // repaint when the attribute itself changes, so the canvas never keeps the old theme's colours.
  useEffect(() => {
    const mo = new MutationObserver(() => request.current(true));
    mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] });
    return () => mo.disconnect();
  }, []);
  useEffect(() => request.current(), [ui.selection, ui.pins, pinEdit]);
  useEffect(() => request.current(true), [cam]);

  // The tool changed: the pen finishes what it drew, point editing ends; other tools drop the pen's and the measure's leftovers.
  useEffect(() => {
    if (ui.tool !== "pen") ctl.current.finishPen();
    if (ui.tool !== "move") ctl.current.exitEdit();
    S.current.measure = { lines: [], boxes: [] };
    request.current();
  }, [ui.tool]);
  // Selecting something else ends point editing; the document answering an edit re-syncs the points being edited.
  useEffect(() => {
    const v = S.current.vec;
    if (v && (ui.selection.length !== 1 || ui.selection[0] !== v.id)) ctl.current.exitEdit();
  }, [ui.selection]);
  useEffect(() => {
    const v = S.current.vec;
    if (!v) return;
    const n = doc.nodes[v.id];
    const d = S.current.drag;
    if (!n || n.type !== "vector" || !n.paths?.length) return ctl.current.exitEdit();
    if (d && (d.kind === "vecMove" || d.kind === "vecHandle" || d.kind === "vecMarquee")) return;
    v.paths = n.paths.map((q) => ({ ...q, points: q.points.map((pt) => ({ ...pt })) }));
    v.sel = v.sel.filter((r) => v.paths[r.sub]?.points[r.i]);
    request.current();
  }, [doc]);
  // The page changed under the pen or the editor (another page, another file): they end.
  useEffect(() => {
    ctl.current.finishPen();
    ctl.current.exitEdit();
  }, [page, entry.rel]);

  // ---- text editing ----
  const openEditor = (id: string) => {
    const n = P.current.doc.nodes[id];
    if (!n || n.type !== "text" || n.master) return;
    pending.current = null;
    setEditing(id);
  };
  const tryEdit = () => {
    const id = pending.current;
    if (id && P.current.doc.nodes[id]) {
      pending.current = null;
      openEditor(id);
    }
  };
  useEffect(tryEdit, [doc]);
  useEffect(() => {
    if (input.current) input.current.edit = openEditor;
    return () => {
      if (input.current) input.current.edit = null;
    };
  });

  const finishText = (id: string, text: string | null) => {
    setEditing(null);
    const n = P.current.doc.nodes[id];
    if (!n || text === null) return;
    if (!text.trim()) return void actions.del([id]);
    if (text === (n.text ?? "")) return;
    // The layer's name follows its words until the person names it (lib/design/textName.ts).
    const name = autoTextName(n.name, n.text ?? "", text);
    void actions.update([id], name ? { text, name } : { text }, stepLabel("Edit text of", [n.name || "Text"]));
  };

  const pins = ui.pins;
  const empty = childrenOf(doc, page).length === 0;
  const curCam = cam ?? DEF_CAM;
  const activePin = pins.find((p) => p.n === pinEdit) ?? null;
  const guides = useMemo(() => doc.pages.find((pg) => pg.id === page)?.guides ?? [], [doc, page]);
  const selBox = useMemo(() => union(ui.selection.filter((i) => doc.nodes[i]).map((i) => (isRotated(doc, i) ? worldBox(doc, i) : { ...absOf(doc, i), w: doc.nodes[i].w, h: doc.nodes[i].h }))), [doc, ui.selection]);
  const savePin = (n: number, note: string) => {
    pinEditRef.current = null;
    setPinEdit(null);
    setUi(panelKey, (u) => ({ pins: u.pins.map((p) => (p.n === n ? { ...p, note } : p)) }));
  };
  const removePin = (n: number) => {
    if (pinEdit === n) {
      pinEditRef.current = null;
      setPinEdit(null);
    }
    setUi(panelKey, (u) => ({ pins: u.pins.filter((p) => p.n !== n) }));
  };

  return (
    <div ref={wrap} className="relative min-h-0 min-w-0 flex-1 select-none overflow-hidden bg-panel">
      <canvas ref={sceneRef} data-design-scene className="absolute inset-0 size-full" />
      <canvas ref={overRef} data-design-canvas data-design-tool-active={ui.tool} className="absolute inset-0 size-full touch-none" />
      {view.rulers && box.w > 0 && <Rulers cam={curCam} size={box} band={{ x: rulerBand(selBox, curCam, "x"), y: rulerBand(selBox, curCam, "y") }} guides={guides} theme={theme} onGuide={(ph, ax, cx, cy) => ctl.current.guide(ph, ax, cx, cy)} />}
      {view.minimap && box.w > 0 && <Minimap doc={doc} page={page} cam={curCam} size={box} selection={ui.selection} theme={theme} onCamera={(c) => actions.setCamera(c)} />}
      {editing && P.current.doc.nodes[editing] && <TextEditor doc={doc} id={editing} cam={curCam} onDone={(t) => finishText(editing, t)} />}
      {activePin && <PinNote pin={activePin} cam={curCam} onDone={(note) => savePin(activePin.n, note)} />}
      {empty && !editing && (
        // One quiet hint, no paragraphs: the frame key and the agent below (the layers list keeps "Add a frame").
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center" data-design-empty-page>
          <div className="flex items-center gap-1.5 text-[12px] text-faint" data-design-empty-hint>
            <span>Press</span>
            <kbd className="inline-flex h-[18px] min-w-[18px] items-center justify-center rounded-[5px] bg-[color-mix(in_oklab,var(--text)_7%,transparent)] px-1 font-sans text-[11px] text-dim">F</kbd>
            <span>to draw a frame, or ask your agent below</span>
          </div>
        </div>
      )}
      {pins.length > 0 && !pinsOpen && (
        <button type="button" onClick={() => setPinsOpen(true)} title="Show pins for your agent" className="absolute right-2 top-2 z-[5] inline-flex h-7 items-center gap-1.5 rounded-full border border-line bg-raised px-2.5 text-[11px] font-medium text-dim shadow-card hover:text-fg" data-design-pins={pins.length}>
          <IPin size={12} /> {pins.length === 1 ? "1 pin" : `${pins.length} pins`}
        </button>
      )}
      {pins.length > 0 && pinsOpen && (
        <div className="absolute right-2 top-2 z-[5] flex max-h-[40%] w-[220px] flex-col gap-0.5 overflow-auto rounded-[10px] border border-line bg-raised p-1 shadow-card" data-design-pins={pins.length}>
          <div className="flex items-center gap-1.5 px-2 pb-0.5 pt-1 text-[11px] font-medium text-dim">
            <IPin size={12} /> <span className="flex-1">Pins for your agent</span>
            <button type="button" title="Fold pins" aria-label="Fold pins" onClick={() => setPinsOpen(false)} className="inline-flex size-5 items-center justify-center rounded-[5px] text-faint hover:bg-press hover:text-fg">
              <IClose size={11} />
            </button>
          </div>
          {pins.map((p) => (
            <div key={p.n} className="group flex items-center gap-2 rounded-[7px] px-2 py-1 text-[12px] hover:bg-hover" data-design-pin={p.n}>
              <button type="button" className="flex min-w-0 flex-1 items-center gap-2 text-left" onClick={() => { pinEditRef.current = p.n; setPinEdit(p.n); }} title="Edit this note">
                <span className="inline-flex size-[16px] shrink-0 items-center justify-center rounded-full bg-[var(--status-running)] text-[10px] font-semibold text-white">{p.n}</span>
                <span className={cx("min-w-0 flex-1 truncate", p.note ? "text-fg" : "text-faint")}>{p.note || (p.node ? `On ${doc.nodes[p.node]?.name ?? p.node}` : "No note yet")}</span>
              </button>
              <button type="button" title={`Remove pin ${p.n}`} aria-label={`Remove pin ${p.n}`} onClick={() => removePin(p.n)} className="hidden size-5 shrink-0 items-center justify-center rounded-[5px] text-faint hover:bg-press hover:text-fg group-hover:inline-flex">
                <IClose size={11} />
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  );
}

export type { DNode, Item };
void clips;
void isFramelike;
void _nudge;
