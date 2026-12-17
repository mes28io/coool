// The canvas (centre of the Design panel): two stacked <canvas>es, the scene and the overlay (selection, handles,
// guides, agent outlines, pins), and all the pointer work: pan and zoom, picking, moving with snapping, resizing,
// drawing, marquee, pins, text editing in place. Pointer state lives in refs and the overlay is drawn imperatively on
// the next animation frame: React renders only when the document, the selection or a toggle changes, never per move.

import { useEffect, useMemo, useRef, useState } from "react";
import { absOf, childrenOf, clips, drawList, isFramelike, subtree } from "../../lib/design/doc";
import type { Item } from "../../lib/design/doc";
import { handleAt, hitsAt, marquee, nudge as _nudge, resizeBox, snapMove, snapResize, union } from "../../lib/design/geometry";
import type { Box, Guide, Handle } from "../../lib/design/geometry";
import {
  addLabel, boxFromDrag, clampZoom, clickSelection, clickSize, createOp, dropParent, enterTarget, fitCamera, insertionLine, layoutDropIndex, lockedOrHidden,
  marqueeScope, marqueeTargets, namesOf, newId, outermost, resolveTarget, stepLabel, toPage, toScreen, touchLabel, zoomTo, visibleRect,
} from "../../lib/design/panelRules";
import type { Camera, DrawTool } from "../../lib/design/panelRules";
import { Assets, assetsFor, drawOverlay, emptyOverlay, SceneRenderer, HANDLE_SIZE, labelRect, themeColors, type OverlayModel, type Preview } from "../../lib/design/render";
import { camStoreKey, tintOf, useCams, useDesign, setUi } from "../../lib/design/store";
import type { DocEntry, PanelUi } from "../../lib/design/store";
import { PRESETS } from "../../lib/design/types";
import type { DNode, Op, Pin } from "../../lib/design/types";
import { useStore } from "../../store";
import { IClose, IPin } from "../icons";
import { Button, cx } from "../primitives";
import { canvasSizes, pageOf, userMoved, type Actions } from "./actions";
import { PinNote, TextEditor } from "./Editors";
import { IFrame } from "../icons";

/** What the root's key handler tells the canvas (space held for panning) and the canvas tells the root (start editing). */
export interface CanvasInput {
  space: boolean;
  edit: ((id: string) => void) | null;
}

const DEF_CAM: Camera = { x: -200, y: -150, zoom: 1 };
const CURSOR: Record<Handle, string> = { nw: "nwse-resize", se: "nwse-resize", ne: "nesw-resize", sw: "nesw-resize", n: "ns-resize", s: "ns-resize", e: "ew-resize", w: "ew-resize" };
const DRAW_TOOLS: DrawTool[] = ["frame", "rect", "ellipse", "line", "text"];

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
    }
  | { kind: "resize"; handle: Handle; ids: string[]; start: Box; boxes: { id: string; box: Box }[]; others: Box[]; sx: number; sy: number; override: Map<string, Box>; box: Box }
  | { kind: "marquee"; from: [number, number]; scope: string; base: string[]; sx: number; sy: number; started: boolean }
  | { kind: "draw"; tool: DrawTool; from: [number, number]; parent: string; origin: { x: number; y: number }; sx: number; sy: number; started: boolean; box: Box | null };

export function DesignCanvas({ panelKey, cwd, actions, entry, ui, input, onAddFrame }: { panelKey: string; cwd: string; actions: Actions; entry: DocEntry; ui: PanelUi; input: React.RefObject<CanvasInput>; onAddFrame: () => void }) {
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
    dropHi: null as string | null,
    raf: 0,
    scene: true,
    cursor: "",
    lastKey: "",
  });
  const request = useRef<(scene?: boolean) => void>(() => {});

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
      const cam = camOf();
      const size = { w, h, dpr };
      if (S.current.scene) {
        S.current.scene = false;
        scene.draw(sctx, p.doc, p.items, cam, size, (src) => assets.get(src), { preview: S.current.preview, skip: p.editing });
      }
      const touchAnim = drawOverlayFrame(octx, cam, size);
      overC.dataset.designCam = `${cam.x.toFixed(2)},${cam.y.toFixed(2)},${cam.zoom.toFixed(4)}`;
      const root = rootEl();
      if (root) root.dataset.designZoom = String(+cam.zoom.toFixed(4));
      if (touchAnim) request.current();
    };
    request.current = (scene = false) => {
      if (scene) S.current.scene = true;
      if (!S.current.raf) S.current.raf = requestAnimationFrame(paint);
    };

    const absBox = (id: string): Box | null => {
      const n = P.current.doc.nodes[id];
      if (!n) return null;
      return { ...absOf(P.current.doc, id), w: n.w, h: n.h };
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
      const boxes = shownBoxes();
      m.selection = boxes.map((b) => b.box);
      m.union = union(m.selection);
      const sel = p.ui.selection;
      const noGroup = !sel.some((i) => p.doc.nodes[i]?.type === "group" || p.doc.nodes[i]?.master);
      m.handles = !!m.union && noGroup && !(st.drag?.kind === "move" && st.drag.started) && st.drag?.kind !== "draw" && !p.editing;
      m.sizeLabel = !!m.union && (st.drag?.kind === "resize" || (st.drag?.kind === "move" && st.drag.started));
      const hover = st.hover ?? st.dropHi;
      if (hover && !sel.includes(hover)) {
        const b = absBox(hover);
        if (b) m.hover = b;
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
      m.pinActive = pinEditRef.current;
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
        m.touches.push({ boxes: bs, label: touchLabel(t.author, t.label, ids.length), tint: tintOf(t.provider, t.author), alpha: age < 900 ? 1 : Math.max(0, 1 - (age - 900) / 300) });
      }
      drawOverlay(ctx, m, cam, size, themeColors());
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
      request.current(true);
      if (w > 0 && h > 0) maybeFit();
    };
    const ro = new ResizeObserver(resize);
    ro.observe(wrapEl);

    /** A camera nobody moved follows the page's content: the first frame appears centred. */
    const maybeFit = () => {
      const p = P.current;
      if (userMoved.has(p.camKey) && useCams.getState().cams[p.camKey]) return;
      const box = union(childrenOf(p.doc, p.page).filter((i) => p.doc.nodes[i]?.visible !== false).map((i) => absBox(i)).filter((b): b is Box => !!b));
      const { w, h } = S.current.size;
      if (!w || !h) return;
      const next = box ? fitCamera(box, { w, h }) : { x: -w / 2, y: -h / 2, zoom: 1 };
      const cur = useCams.getState().cams[p.camKey];
      if (cur && cur.x === next.x && cur.y === next.y && cur.zoom === next.zoom) return;
      useCams.setState((s) => ({ cams: { ...s.cams, [p.camKey]: next } }));
    };
    refit.current = maybeFit;

    const unsubCam = useCams.subscribe((s, prev) => {
      if (s.cams[P.current.camKey] !== prev.cams[P.current.camKey]) request.current(true);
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
      return hitsAt(p.items, px, py, 3 / camOf().zoom).filter((id) => !lockedOrHidden(p.doc, id));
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

    // ---- pointer down ----
    const down = (e: PointerEvent) => {
      if (e.button === 2) return;
      const p = P.current;
      const root = rootEl();
      if (root && document.activeElement !== root && !(document.activeElement instanceof HTMLTextAreaElement && document.activeElement.closest("[data-design-text-editor]"))) root.focus({ preventScroll: true });
      const { sx, sy, px, py } = pageAt(e);
      const cam = camOf();
      overC.setPointerCapture(e.pointerId);
      if (e.button === 1 || input.current?.space) {
        S.current.drag = { kind: "pan", sx, sy, cam };
        setCursor("grabbing");
        return;
      }
      const tool = p.ui.tool;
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
      // Move tool.
      const sel = p.ui.selection.filter((i) => p.doc.nodes[i]);
      const un = selUnionScreen();
      const noGroup = !sel.some((i) => p.doc.nodes[i]?.type === "group" || p.doc.nodes[i]?.master);
      if (un && noGroup) {
        const h = handleAt(un, sx, sy, HANDLE_SIZE + 6);
        if (h) {
          const boxes = sel.map((id) => ({ id, box: absBox(id)! })).filter((b) => b.box);
          const start = union(boxes.map((b) => b.box))!;
          S.current.drag = { kind: "resize", handle: h, ids: sel, start, boxes, others: othersFor(sel), sx, sy, override: new Map(), box: start };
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
      S.current.drag = { kind: "move", ids, target, sx, sy, p: [px, py], started: false, boxes, union: union(boxes.map((b) => b.box))!, others: othersFor(ids), moved, dx: 0, dy: 0, drop: frameParent(ids[0]), layout: null, blank, shift: e.shiftKey };
    };

    // ---- pointer move ----
    const move = (e: PointerEvent) => {
      const p = P.current;
      const st = S.current;
      const cam = camOf();
      const { sx, sy, px, py } = pageAt(e);
      const d = st.drag;
      if (!d) {
        // Hover and cursor.
        let cursor = input.current?.space ? "grab" : p.ui.tool === "move" ? "default" : "crosshair";
        let hover: string | null = null;
        if (p.ui.tool === "move" && !input.current?.space) {
          const un = selUnionScreen();
          const sel = p.ui.selection;
          const noGroup = !sel.some((i) => p.doc.nodes[i]?.type === "group" || p.doc.nodes[i]?.master);
          const h = un && noGroup ? handleAt(un, sx, sy, HANDLE_SIZE + 6) : null;
          if (h) cursor = CURSOR[h];
          else if (pinAt(sx, sy)) cursor = "pointer";
          else {
            const lbl = labelAt(sx, sy);
            const hits = lbl ? [lbl] : hitsFor(px, py);
            hover = resolveTarget(p.doc, hits, sel, e.metaKey || e.ctrlKey);
          }
        }
        if (hover !== st.hover) {
          st.hover = hover;
          request.current();
        }
        setCursor(cursor);
        return;
      }
      const dxs = sx - d.sx;
      const dys = sy - d.sy;
      const thr = Math.hypot(dxs, dys) > 3;
      if (d.kind === "pan") {
        const next = { ...d.cam, x: d.cam.x - dxs / d.cam.zoom, y: d.cam.y - dys / d.cam.zoom };
        p.actions.setCamera(next);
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
        if (e.shiftKey) {
          if (Math.abs(dx) > Math.abs(dy)) dy = 0;
          else dx = 0;
        }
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
          dx += snap.dx;
          dy += snap.dy;
          st.guides = snap.guides;
        }
        d.dx = dx;
        d.dy = dy;
        st.dropHi = drop !== frameParent(d.ids[0]) && drop !== p.page ? drop : null;
        st.preview = { moved: d.moved, dx, dy };
        request.current(true);
      } else if (d.kind === "resize") {
        const z = cam.zoom;
        let dx = dxs / z;
        let dy = dys / z;
        let box = resizeBox(d.start, d.handle, dx, dy, { ratio: e.shiftKey, center: e.altKey, min: 1 });
        st.guides = [];
        if (!e.ctrlKey && !e.shiftKey && !e.altKey) {
          const r = snapResize(box, { l: d.handle.includes("w"), r: d.handle.includes("e"), t: d.handle.includes("n"), b: d.handle.includes("s") }, d.others, 5 / z);
          box = r.box;
          st.guides = r.guides;
        }
        void dx;
        void dy;
        d.box = box;
        d.override = new Map();
        const sx2 = d.start.w ? box.w / d.start.w : 1;
        const sy2 = d.start.h ? box.h / d.start.h : 1;
        for (const b of d.boxes) {
          d.override.set(b.id, d.boxes.length === 1 ? box : { x: box.x + (b.box.x - d.start.x) * sx2, y: box.y + (b.box.y - d.start.y) * sy2, w: b.box.w * sx2, h: b.box.h * sy2 });
        }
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
        if (!keepPreview) st.preview = null;
        request.current(true);
      };
      // A step was sent: the preview stays until the document answers (a failed step puts the layers back).
      const sent = (ops: Op[], label: string) => {
        clear(true);
        const pv = st.preview;
        void p.actions.send(ops, label).then((ok) => {
          const drop = () => {
            if (st.preview === pv) {
              st.preview = null;
              request.current(true);
            }
          };
          if (!ok) drop();
          else setTimeout(drop, 400);
        });
      };
      if (!d) return;
      if (d.kind === "pan") {
        setCursor(input.current?.space ? "grab" : "default");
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
        if (d.layout) {
          if (!there(d.layout.parent)) return clear();
          ops.push({ op: "reparent", ids, parent: d.layout.parent, index: d.layout.index });
          label = stepLabel(frameParent(ids[0]) === d.layout.parent ? "Reorder" : "Move", names);
        } else {
          const dx = Math.round(d.dx * 100) / 100;
          const dy = Math.round(d.dy * 100) / 100;
          if (there(d.drop)) {
            for (const id of ids) {
              if (frameParent(id) !== d.drop && !p.doc.nodes[id]?.master) ops.push({ op: "reparent", id, parent: d.drop });
            }
          }
          if (dx || dy) ops.push({ op: "move", ids, dx, dy });
        }
        return ops.length ? sent(ops, label) : clear();
      }
      if (d.kind === "resize") {
        const ops: Op[] = [];
        for (const [id, b] of d.override) {
          const n = p.doc.nodes[id];
          if (!n) continue;
          const po = n.parent && p.doc.nodes[n.parent] ? absOf(p.doc, n.parent) : { x: 0, y: 0 };
          const r = (v: number) => Math.round(v * 100) / 100;
          ops.push({ op: "update", id, x: r(b.x - po.x), y: r(b.y - po.y), w: r(Math.max(1, b.w)), h: r(Math.max(n.type === "line" ? 0 : 1, b.h)) });
        }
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
        void p.actions.send([op], addLabel(tool), [id]).then((ok) => {
          if (ok) {
            p.actions.setTool("move");
          } else pending.current = null;
          tryEdit();
        });
        return;
      }
    };

    const dbl = (e: MouseEvent) => {
      const p = P.current;
      if (p.ui.tool !== "move") return;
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
      } else setSel([target]);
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
      if (!S.current.drag && S.current.hover) {
        S.current.hover = null;
        request.current();
      }
    };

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
      offAssets();
      scene.dispose();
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
    if (text !== (n.text ?? "")) void actions.update([id], { text }, stepLabel("Edit text of", [n.name || "Text"]));
  };

  const pins = ui.pins;
  const empty = childrenOf(doc, page).length === 0;
  const curCam = cam ?? DEF_CAM;
  const activePin = pins.find((p) => p.n === pinEdit) ?? null;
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
      {editing && P.current.doc.nodes[editing] && <TextEditor doc={doc} id={editing} cam={curCam} onDone={(t) => finishText(editing, t)} />}
      {activePin && <PinNote pin={activePin} cam={curCam} onDone={(note) => savePin(activePin.n, note)} />}
      {empty && !editing && (
        <div className="pointer-events-none absolute inset-0 flex items-center justify-center" data-design-empty-page>
          <div className="pointer-events-auto flex max-w-[320px] flex-col items-center gap-2 text-center">
            <IFrame size={26} className="text-faint" />
            <div className="text-[14px] font-semibold text-fg">This page is empty</div>
            <div className="text-small text-dim">Start with a frame, or ask your agent to design something and watch it appear here.</div>
            <Button variant="primary" onClick={onAddFrame} data-design-add-frame>
              Add a frame
            </Button>
            <div className="mt-1 flex flex-wrap justify-center gap-x-3 gap-y-1 text-[11px] text-faint">
              <span>
                <b className="font-medium text-dim">F</b> Frame
              </span>
              <span>
                <b className="font-medium text-dim">R</b> Rectangle
              </span>
              <span>
                <b className="font-medium text-dim">O</b> Ellipse
              </span>
              <span>
                <b className="font-medium text-dim">T</b> Text
              </span>
              <span>
                <b className="font-medium text-dim">P</b> Pin
              </span>
            </div>
          </div>
        </div>
      )}
      {pins.length > 0 && (
        <div className="absolute right-2 top-2 z-[5] flex max-h-[40%] w-[220px] flex-col gap-0.5 overflow-auto rounded-[10px] border border-line bg-raised p-1 shadow-card" data-design-pins={pins.length}>
          <div className="flex items-center gap-1.5 px-2 pb-0.5 pt-1 text-[11px] font-medium text-dim">
            <IPin size={12} /> Pins for your agent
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
