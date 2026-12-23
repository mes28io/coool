// What the person can do in the Design panel, as commands over the store: each reads the current document and view
// when it runs (never a stale closure), turns itself into ops and sends them as one undo step. The canvas, the
// layers, the inspector and the keyboard all call these.

import { api } from "../../lib/backend";
import { absOf, childrenOf, isFramelike, relOf } from "../../lib/design/doc";
import { BOOL_LABEL, easeOut, lerpCamera, regionDoc, selectionCamera } from "../../lib/design/canvasTools";
import type { BoolOp } from "../../lib/design/canvasTools";
import { align as alignBoxes, distribute as distributeBoxes, union } from "../../lib/design/geometry";
import type { Box } from "../../lib/design/geometry";
import {
  actualSize, addLabel, copyNodes, fitCamera, namesOf, newId, outermost, pasteOps, pasteParent, stackIndex, stepLabel, stepZoom, zoomTo,
} from "../../lib/design/panelRules";
import type { Camera, Clip } from "../../lib/design/panelRules";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import { camStoreKey, findDoc, getUi, loadDoc, sendOps, setUi, useCams } from "../../lib/design/store";
import type { DocEntry, Tool } from "../../lib/design/store";
import { PRESETS } from "../../lib/design/types";
import type { DNode, Doc, Op } from "../../lib/design/types";
import { useStore } from "../../store";

const toast = (text: string, tone: "info" | "error" | "done" = "info", action?: { label: string; run: () => void }) => useStore.getState().toast(text, tone, action ? { action } : undefined);
const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

/** The canvas's size per panel (set by the canvas, read by zoom and fit). */
export const canvasSizes = new Map<string, { w: number; h: number }>();

let clipboard: Clip | null = null;
const anims = new Map<string, number>();
/** The glide each panel is on (a stopped or finished glide drops its entry). */
const glides = new Map<string, number>();
let glideSeq = 0;
/** Cameras the person moved (the others follow the content until they do). */
export const userMoved = new Set<string>();
/** Where agents are sketching, by camera (set by DesignMode): what follows the content follows this too. */
export const sketchedAt = new Map<string, Box[]>();

export interface Ctx {
  e: DocEntry;
  doc: Doc;
  page: string;
  selection: string[];
  cwd: string;
}

/** The page the panel shows: its own pick when it exists, else the document's first. */
export function pageOf(doc: Doc, want: string | null): string {
  return want && doc.pages.some((p) => p.id === want) ? want : (doc.pages[0]?.id ?? "");
}


export function makeActions(panelKey: string, cwd: string) {
  const ctx = (): Ctx | null => {
    const ui = getUi(panelKey);
    const e = ui.rel ? findDoc(cwd, ui.rel) : null;
    if (!e) return null;
    return { e, doc: e.doc, page: pageOf(e.doc, ui.page), selection: ui.selection.filter((i) => e.doc.nodes[i]), cwd };
  };

  const select = (ids: string[]) => setUi(panelKey, { selection: ids });
  const setTool = (tool: Tool) => setUi(panelKey, { tool });

  const send = async (ops: Op[], label: string, then?: string[]) => {
    const c = ctx();
    if (!c) return false;
    const ok = await sendOps(cwd, c.e.rel, ops, label);
    if (ok && then) select(then);
    return ok;
  };

  /** An `update` of props on ids (null removes a field). */
  const update = (ids: string[], props: Record<string, unknown>, label: string) => {
    if (!ids.length) return Promise.resolve(false);
    return send([{ op: "update", ids, ...props }], label);
  };

  const camera = (): Camera => {
    const c = ctx();
    return (c && useCams.getState().cams[camStoreKey(panelKey, c.e.rel, c.page)]) || { x: -200, y: -150, zoom: 1 };
  };
  const applyCamera = (cam: Camera) => {
    const c = ctx();
    if (!c) return;
    userMoved.add(camStoreKey(panelKey, c.e.rel, c.page));
    useCams.setState((s) => ({ cams: { ...s.cams, [camStoreKey(panelKey, c.e.rel, c.page)]: cam } }));
  };
  const stopAnim = () => {
    const a = anims.get(panelKey);
    if (a !== undefined) cancelAnimationFrame(a);
    anims.delete(panelKey);
    glides.delete(panelKey);
  };
  /** The camera the person set (panning, pinching): ends any glide in progress. */
  const setCamera = (cam: Camera) => {
    stopAnim();
    applyCamera(cam);
  };
  /** Glides to `target` over ~200 ms with an ease-out (at once when the person prefers reduced motion). */
  const cameraTo = (target: Camera, ms = 200) => {
    stopAnim();
    const size = canvasSizes.get(panelKey);
    const from = camera();
    const reduced = typeof matchMedia === "function" && matchMedia("(prefers-reduced-motion: reduce)").matches;
    if (!size || reduced || from.zoom === target.zoom && from.x === target.x && from.y === target.y) return applyCamera(target);
    const t0 = performance.now();
    const gen = ++glideSeq;
    glides.set(panelKey, gen);
    const step = (now: number) => {
      const t = Math.min(1, (now - t0) / ms);
      applyCamera(t >= 1 ? target : lerpCamera(from, target, easeOut(t), size));
      if (t < 1) anims.set(panelKey, requestAnimationFrame(step));
      else {
        anims.delete(panelKey);
        glides.delete(panelKey);
      }
    };
    anims.set(panelKey, requestAnimationFrame(step));
    // WebKit can hold animation frames back (a window being re-keyed, a busy frame): the glide still ends where it
    // was going, so ⇧1 / ⇧2 never leave the view halfway.
    setTimeout(() => {
      if (glides.get(panelKey) !== gen) return;
      stopAnim();
      applyCamera(target);
    }, ms + 120);
  };

  /** The box of everything on the page (or of the ids). */
  const contentBox = (ids?: string[]): Box | null => {
    const c = ctx();
    if (!c) return null;
    const list = ids ?? childrenOf(c.doc, c.page);
    return union(list.filter((i) => c.doc.nodes[i] && c.doc.nodes[i].visible !== false).map((i) => ({ ...absOf(c.doc, i), w: c.doc.nodes[i].w, h: c.doc.nodes[i].h })));
  };

  const fit = (ids?: string[]) => {
    const size = canvasSizes.get(panelKey);
    if (!size) return;
    cameraTo(fitCamera(contentBox(ids), size));
  };
  /** ⇧2: frame the selection (a nudge to select something when nothing is). */
  const zoomSelection = () => {
    const c = ctx();
    const size = canvasSizes.get(panelKey);
    if (!c || !size) return;
    if (!c.selection.length) return toast("Select something to zoom to it", "info");
    cameraTo(selectionCamera(contentBox(c.selection), size));
  };
  const zoomBy = (dir: 1 | -1) => {
    const size = canvasSizes.get(panelKey);
    if (!size) return;
    const cam = camera();
    cameraTo(zoomTo(cam, size.w / 2, size.h / 2, stepZoom(cam.zoom, dir)), 140);
  };
  const zoom100 = () => {
    const size = canvasSizes.get(panelKey);
    if (size) cameraTo(actualSize(camera(), size));
  };

  /** ⌥⇧U / S / I / X: combine the selected shapes into a boolean (Rust keeps the operands inside it). */
  const combine = (boolOp: BoolOp) => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection).filter((i) => !c.doc.nodes[i].master);
    if (ids.length < 2) return toast("Select two or more shapes to combine them", "info");
    void send([{ op: "boolean", ids, boolOp }], stepLabel(BOOL_LABEL[boolOp], namesOf(c.doc, ids)));
  };

  /** ⌘E: turn the selected shapes, groups or booleans into plain vectors. */
  const flatten = () => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection).filter((i) => !c.doc.nodes[i].master);
    if (!ids.length) return toast("Select a shape, group or boolean to flatten it", "info");
    void send([{ op: "flatten", ids }], stepLabel("Flatten", namesOf(c.doc, ids)));
  };

  const undo = async () => {
    const c = ctx();
    if (!c) return;
    try {
      const r = await api().designUndo(cwd, c.e.rel);
      if (!r) toast("Nothing to undo in this design", "info");
    } catch (e) {
      toast(`Couldn't undo: ${msg(e)}`, "error");
    }
  };
  const redo = async () => {
    const c = ctx();
    if (!c) return;
    try {
      const r = await api().designRedo(cwd, c.e.rel);
      if (!r) toast("Nothing to redo in this design", "info");
    } catch (e) {
      toast(`Couldn't redo: ${msg(e)}`, "error");
    }
  };

  const removable = (c: Ctx, ids: string[]) => {
    const own = outermost(c.doc, ids).filter((i) => !c.doc.nodes[i].master);
    if (own.length < ids.length && !own.length) toast("This layer is part of an instance: hide it, or change its component", "info");
    return own;
  };

  const del = (ids?: string[]) => {
    const c = ctx();
    if (!c) return;
    const own = removable(c, ids ?? c.selection);
    if (!own.length) return;
    void send([{ op: "delete", ids: own }], stepLabel("Delete", namesOf(c.doc, own)), []);
  };

  const group = () => {
    const c = ctx();
    if (!c || !c.selection.length) return;
    const ids = removable(c, c.selection);
    if (!ids.length) return;
    const parents = new Set(ids.map((i) => c.doc.nodes[i].parent));
    if (parents.size > 1) return toast("Group layers that share a parent: select them inside the same frame", "info");
    const id = newId(c.doc, "group");
    void send([{ op: "group", ids, id }], stepLabel("Group", namesOf(c.doc, ids)), [id]);
  };

  const ungroup = () => {
    const c = ctx();
    if (!c) return;
    const groups = c.selection.filter((i) => c.doc.nodes[i]?.type === "group");
    if (!groups.length) return toast("Select a group to ungroup it", "info");
    const kids = groups.flatMap((g) => c.doc.nodes[g].children ?? []);
    void send([{ op: "ungroup", ids: groups }], stepLabel("Ungroup", namesOf(c.doc, groups)), kids);
  };

  const makeComponent = () => {
    const c = ctx();
    if (!c) return;
    const ids = c.selection.filter((i) => c.doc.nodes[i] && (c.doc.nodes[i].type === "frame" || c.doc.nodes[i].type === "group"));
    if (!ids.length) {
      // A shape or text on its own: wrap it (or them) in a component of its own name, as in Figma.
      const loose = removable(c, c.selection);
      if (!loose.length) return toast("Select layers to make a component", "info");
      if (new Set(loose.map((i) => c.doc.nodes[i].parent)).size > 1) return toast("Make a component from layers that share a parent", "info");
      const id = newId(c.doc, "group");
      const name = loose.length === 1 ? c.doc.nodes[loose[0]].name : "Component";
      return void send([{ op: "group", ids: loose, id, name }, { op: "component", ids: [id] }], stepLabel("Make component:", namesOf(c.doc, loose)), [id]);
    }
    void send([{ op: "component", ids }], stepLabel("Make component:", namesOf(c.doc, ids)));
  };

  const stack = (dir: 1 | -1) => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection);
    const order = [...ids].sort((a, b) => (childrenOf(c.doc, c.doc.nodes[a].parent).indexOf(a) - childrenOf(c.doc, c.doc.nodes[b].parent).indexOf(b)) * -dir);
    const ops: Op[] = [];
    for (const id of order) {
      const to = stackIndex(c.doc, id, dir);
      if (to !== null) ops.push({ op: "reparent", id, parent: c.doc.nodes[id].parent, index: to });
    }
    if (!ops.length) return;
    void send(ops, stepLabel(dir > 0 ? "Bring forward" : "Send backward", namesOf(c.doc, ids)));
  };

  const addAutoLayout = () => {
    const c = ctx();
    if (!c) return;
    const ids = c.selection.filter((i) => {
      const n = c.doc.nodes[i];
      return n && isFramelike(n) && !n.master;
    });
    if (!ids.length) return toast("Select a frame to add auto-layout", "info");
    void update(ids, { layout: { dir: "column", gap: 8, padding: [16, 16, 16, 16] } }, stepLabel("Add auto-layout to", namesOf(c.doc, ids)));
  };

  const nudge = (dx: number, dy: number) => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection).filter((i) => !c.doc.nodes[i].master);
    if (!ids.length) return;
    void send([{ op: "move", ids, dx, dy }], stepLabel("Move", namesOf(c.doc, ids)));
  };

  const copy = () => {
    const c = ctx();
    if (!c || !c.selection.length) return false;
    const k = copyNodes(c.doc, c.selection);
    if (!k.roots.length) {
      toast("Parts of an instance can't be copied alone: copy the instance, or the component's layer", "info");
      return false;
    }
    clipboard = k;
    return true;
  };

  const paste = (forceOver = false) => {
    const c = ctx();
    if (!c || !clipboard) return;
    const { parent, over } = pasteParent(c.doc, clipboard, c.selection, c.page);
    const { ops, ids } = pasteOps(c.doc, clipboard, parent, over || forceOver);
    if (!ops.length) return;
    const names = clipboard.roots.map((r) => clipboard!.nodes[r]?.name ?? "layer");
    void send(ops, stepLabel(forceOver ? "Duplicate" : "Paste", names), ids);
  };

  const duplicate = () => {
    if (copy()) paste(true);
  };

  const rename = (id: string, name: string) => {
    const c = ctx();
    if (!c || !name.trim() || c.doc.nodes[id]?.name === name.trim()) return;
    void update([id], { name: name.trim() }, `Rename ${c.doc.nodes[id]?.name ?? "layer"}`);
  };

  const absBoxes = (c: Ctx, ids: string[]) => ids.map((id) => ({ id, box: { ...absOf(c.doc, id), w: c.doc.nodes[id].w, h: c.doc.nodes[id].h } }));

  const align = (how: "left" | "hcenter" | "right" | "top" | "vcenter" | "bottom") => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection).filter((i) => !c.doc.nodes[i].master);
    if (!ids.length) return;
    let within: Box | undefined;
    if (ids.length === 1) {
      const p = c.doc.nodes[ids[0]].parent;
      const pn = c.doc.nodes[p];
      if (!pn) return toast("Put the layer in a frame to align it to the frame", "info");
      within = { ...absOf(c.doc, p), w: pn.w, h: pn.h };
    }
    const moves = alignBoxes(absBoxes(c, ids), how, within);
    if (!moves.length) return;
    void send(moves.map((m) => ({ op: "move", id: m.id, dx: m.dx, dy: m.dy })), stepLabel("Align", namesOf(c.doc, ids)));
  };

  const distribute = (axis: "h" | "v") => {
    const c = ctx();
    if (!c) return;
    const ids = outermost(c.doc, c.selection).filter((i) => !c.doc.nodes[i].master);
    if (ids.length < 3) return toast("Select three or more layers to space them evenly", "info");
    const moves = distributeBoxes(absBoxes(c, ids), axis);
    if (!moves.length) return;
    void send(moves.map((m) => ({ op: "move", id: m.id, dx: m.dx, dy: m.dy })), stepLabel("Distribute", namesOf(c.doc, ids)));
  };

  /** The node an export or a picture goes to: the selected node, else the page's first frame. */
  const exportTarget = (c: Ctx): string | null => {
    const sel = c.selection[0];
    if (sel) return sel;
    return childrenOf(c.doc, c.page).find((i) => c.doc.nodes[i]?.type === "frame" || c.doc.nodes[i]?.type === "component") ?? null;
  };

  const exportAs = async (format: "png" | "jpg" | "pdf" | "svg" | "react" | "swiftui") => {
    const c = ctx();
    if (!c) return;
    const id = exportTarget(c);
    if (!id) return toast("Add a frame to export, or select the layer to export", "info");
    const name = c.doc.nodes[id].name || id;
    try {
      let png: string | undefined;
      if (format === "png" || format === "jpg" || format === "pdf") {
        // A slice draws nothing itself: its region of the page is rendered through a clipping frame.
        const sliced = c.doc.nodes[id].type === "slice" ? regionDoc(c.doc, c.page, id) : null;
        const scale = c.doc.nodes[id].exports?.find((x) => x.format === format)?.scale ?? 2;
        // PDF pages carry a JPEG picture of the layer at that scale (the page itself is the layer's size in points).
        png = await renderNodePng(sliced ?? c.doc, sliced ? "__slice" : id, scale, 4096, (src) => assetsFor(cwd).load(src), format === "png" ? "png" : "jpeg");
      }
      const files = await api().designExport(cwd, c.e.rel, id, format, png);
      const first = files[0] ?? "";
      const text = files.length > 1 ? `Exported ${name} to ${files.join(" and ")}` : `Exported ${name} to ${first}`;
      toast(text, "done", first ? { label: "Show in Finder", run: () => void api().designReveal(cwd, first).catch(() => {}) } : undefined);
    } catch (e) {
      toast(`Couldn't export ${name} as ${({ png: "PNG", jpg: "JPG", pdf: "PDF", svg: "SVG", react: "React", swiftui: "SwiftUI" } as const)[format]}: ${msg(e)}`, "error");
    }
  };

  const addImage = async (at?: { x: number; y: number }) => {
    const c = ctx();
    if (!c) return;
    let from: string | null = null;
    try {
      const { open } = await import("@tauri-apps/plugin-dialog");
      const r = await open({ multiple: false, directory: false, title: "Add a picture to the design", filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "gif", "webp", "svg"] }] });
      from = typeof r === "string" ? r : null;
    } catch (e) {
      return toast(`Couldn't open the file picker: ${msg(e)}`, "error");
    }
    if (!from) return;
    try {
      const img = await api().designImportImage(cwd, from);
      const cur = ctx();
      if (!cur) return;
      const cam = camera();
      const size = canvasSizes.get(panelKey) ?? { w: 600, h: 400 };
      const centre = at ?? { x: cam.x + size.w / 2 / cam.zoom, y: cam.y + size.h / 2 / cam.zoom };
      const maxSide = 480;
      const k = Math.min(1, maxSide / Math.max(img.w, img.h));
      const w = Math.max(1, Math.round(img.w * k));
      const h = Math.max(1, Math.round(img.h * k));
      const id = newId(cur.doc, "image");
      await send([{ op: "create", type: "image", id, parent: cur.page, x: Math.round(centre.x - w / 2), y: Math.round(centre.y - h / 2), w, h, src: img.rel, name: img.rel.replace(/^.*\//, "") }], addLabel("image"), [id]);
      setTool("move");
    } catch (e) {
      toast(`Couldn't add that picture: ${msg(e)}`, "error");
    }
  };

  const addFrame = (presetId: string) => {
    const c = ctx();
    if (!c) return;
    const p = PRESETS.find((x) => x.id === presetId) ?? PRESETS[0];
    // Beside the page's last artboard, else at the origin.
    const box = contentBox();
    const id = newId(c.doc, "frame");
    void send([{ op: "create", type: "frame", id, parent: c.page, x: box ? Math.round(box.x + box.w + 80) : 0, y: box ? Math.round(box.y) : 0, w: p.w, h: p.h, preset: p.id }], addLabel("frame"), [id]).then(() => {
      setTool("move");
      requestAnimationFrame(() => fit([id]));
    });
  };

  const createFile = async (name: string): Promise<boolean> => {
    try {
      const e = await loadDoc(cwd, relOf(name), true);
      setUi(panelKey, { rel: e.rel, page: null, selection: [] });
      toast(`Created ${e.rel}`, "done");
      return true;
    } catch (e) {
      toast(`Couldn't create the design file: ${msg(e)}`, "error");
      return false;
    }
  };

  return { addFrame, ctx, select, setTool, send, update, camera, setCamera, cameraTo, zoomSelection, combine, flatten, fit, zoomBy, zoom100, undo, redo, del, group, ungroup, makeComponent, stack, addAutoLayout, nudge, copy, paste, duplicate, rename, align, distribute, exportAs, addImage, createFile, contentBox };
}

export type Actions = ReturnType<typeof makeActions>;

export const nodeOf = (doc: Doc, id: string): DNode | undefined => doc.nodes[id];
