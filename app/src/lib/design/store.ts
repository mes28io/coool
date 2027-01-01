// The Design panel's state outside React (APP_SPEC "Design panel"): the documents the app has open (by real path),
// each panel's own view (file, page, selection, tool, camera, pins), what agents just touched, and the global
// services: `design-changed` / `design-note` / `design-open` events, the render service for `design_render` asks (it
// works while no panel is open) and the text measuring that corrects Rust's estimate. Rust owns the documents: this
// copy only follows its events; the panel sends ops and never edits a document locally.

import { create } from "zustand";
import { api } from "../backend";
import { useStore } from "../../store";
import { applyChange } from "./doc.ts";
import type { Camera } from "./panelRules.ts";
import { assetsFor, measureTexts, renderNodePng } from "./render.ts";
import { createGate, isBusy, NOTE_MS, WATCH_MS } from "./outside.ts";
import type { DesignChanged, Doc, Op, Pin } from "./types.ts";

/** The tools with a canvas implementation, then the ones whose helpers are still to land (the id is set, the canvas treats them as Move). */
export type Tool = "move" | "frame" | "rect" | "ellipse" | "line" | "text" | "image" | "pin" | "pen" | "pencil" | "scale" | "slice" | "comment" | "hand";

export interface DocEntry {
  /** The real path (the key of `docs`). */
  path: string;
  rel: string;
  cwd: string;
  doc: Doc;
  version: number;
  canUndo: boolean;
  canRedo: boolean;
}

/** One panel's view of a document (per panel key; in memory like the 3D panel's pins). */
export interface PanelUi {
  rel: string | null;
  page: string | null;
  selection: string[];
  tool: Tool;
  /** The Frame tool's device preset id, or "custom". */
  preset: string;
  pins: Pin[];
  /** null: by width (collapsed below 860 px). */
  layersOpen: boolean | null;
  /** null: by width (collapsed below 640 px). */
  inspectorOpen: boolean | null;
  /** Layers collapsed in the tree. */
  collapsed: string[];
}

/** Each panel's camera by `panelKey|rel#page`: its own store, so panning and zooming re-render only what shows the zoom. */
export const useCams = create<{ cams: Record<string, Camera> }>(() => ({ cams: {} }));
/** Cameras the person moved (the others follow the content until they do). */
export const userMoved = new Set<string>();
export const camStoreKey = (panelKey: string, rel: string, page: string) => `${panelKey}|${rel}#${page}`;

export const DEFAULT_UI: PanelUi = { rel: null, page: null, selection: [], tool: "move", preset: "iphone", pins: [], layersOpen: null, inspectorOpen: null, collapsed: [] };

/** What an agent's step touched, for the outline and its label. */
export interface Touch {
  ids: string[];
  author: string;
  provider: string | null;
  /** The chat whose agent made the step. */
  chat?: number | null;
  /** The tool call it came from. */
  call?: string | null;
  label: string;
  at: number;
}

interface State {
  docs: Record<string, DocEntry>;
  /** `cwd\nrel` → path */
  byRel: Record<string, string>;
  ui: Record<string, PanelUi>;
  touches: Record<string, Touch[]>;
  /** Chats whose agent changed a design while their panel was closed (the header button's dot). */
  unseen: Record<number, true>;
  /** Chats whose agent asked for the panel: the file it works in. */
  asks: Record<number, string>;
  /** Files (by path) that just changed from outside: the "Updated from outside" note shows for 2 s. */
  outside: Record<string, true>;
  /** Files (by path) deleted or renamed outside coool: the canvas keeps the last version and says so. */
  gone: Record<string, true>;
}

export const useDesign = create<State>(() => ({ docs: {}, byRel: {}, ui: {}, touches: {}, unseen: {}, asks: {}, outside: {}, gone: {} }));

const keyOf = (cwd: string, rel: string) => `${cwd}\n${rel}`;

/** The open document for a project file, if the app has it. */
export function findDoc(cwd: string, rel: string): DocEntry | null {
  const s = useDesign.getState();
  const p = s.byRel[keyOf(cwd, rel)];
  return p ? (s.docs[p] ?? null) : null;
}

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

// ---------- panel view ----------

export function setUi(key: string, patch: Partial<PanelUi> | ((u: PanelUi) => Partial<PanelUi>)) {
  useDesign.setState((s) => {
    const cur = s.ui[key] ?? DEFAULT_UI;
    const p = typeof patch === "function" ? patch(cur) : patch;
    return { ui: { ...s.ui, [key]: { ...cur, ...p } } };
  });
}
export const getUi = (key: string): PanelUi => useDesign.getState().ui[key] ?? DEFAULT_UI;

// ---------- loading ----------

const loading = new Map<string, Promise<DocEntry>>();
/** Changes that arrived for a file while it was being opened (by path, at most 200 each): replayed onto the snapshot. */
const early = new Map<string, DesignChanged[]>();

/** Opens a design file (or with `create`, makes it) and keeps its document. */
export function loadDoc(cwd: string, rel: string | null, create = false): Promise<DocEntry> {
  const k = keyOf(cwd, rel ?? "");
  const known = rel && !create ? findDoc(cwd, rel) : null;
  if (known) return Promise.resolve(known);
  const busy = loading.get(k);
  if (busy) return busy;
  const p = api()
    .designOpen(cwd, rel, create)
    .then((o) => {
      const prev = useDesign.getState().docs[o.path];
      const entry: DocEntry = prev && prev.version > o.version ? prev : { path: o.path, rel: o.rel, cwd, doc: o.doc, version: o.version, canUndo: o.canUndo, canRedo: o.canRedo };
      useDesign.setState((s) => ({ docs: { ...s.docs, [o.path]: entry }, byRel: { ...s.byRel, [keyOf(cwd, o.rel)]: o.path, ...(rel ? { [keyOf(cwd, rel)]: o.path } : {}) } }));
      // What changed while the snapshot was on its way: the newer changes, in order.
      const missed = (early.get(o.path) ?? []).filter((e) => e.version > entry.version).sort((a, b) => a.version - b.version);
      early.delete(o.path);
      for (const e of missed) onChanged(e);
      measureSoon(o.path);
      return useDesign.getState().docs[o.path] ?? entry;
    })
    .finally(() => {
      loading.delete(k);
      if (!loading.size) early.clear();
    });
  loading.set(k, p);
  return p;
}

// ---------- events ----------

function onChanged(e: DesignChanged) {
  gate.push(e);
}

function applyChanged(e: DesignChanged, afterWait: boolean) {
  if (e.kind === "reload") showOutside(e.path);
  void afterWait;
  const s = useDesign.getState();
  const cur = s.docs[e.path];
  if (!cur) {
    // Not open here yet, but maybe being opened: keep it for the snapshot.
    if (loading.size) {
      const q = early.get(e.path) ?? [];
      q.push(e);
      if (q.length > 200) q.shift();
      early.set(e.path, q);
    }
    return;
  }
  if (e.version <= cur.version && !e.doc) return; // already in the snapshot
  const doc = e.doc ?? applyChange(cur.doc, e.change);
  const entry: DocEntry = { ...cur, doc, version: e.version, canUndo: e.canUndo, canRedo: e.canRedo };
  const gone = new Set(Object.entries(e.change.nodes ?? {}).filter(([, n]) => n === null).map(([id]) => id));
  const ui = { ...s.ui };
  for (const [k, u] of Object.entries(ui)) {
    if (u.rel !== cur.rel) continue;
    const keep = u.selection.filter((id) => (e.doc ? !!doc.nodes[id] : !gone.has(id)));
    const pageGone = u.page && !doc.pages.some((p) => p.id === u.page);
    if (keep.length !== u.selection.length || pageGone) ui[k] = { ...u, selection: keep, page: pageGone ? null : u.page };
  }
  const patch: Partial<State> = { docs: { ...s.docs, [e.path]: entry }, ui };
  if (e.author?.kind === "agent" && e.kind !== "measure") {
    const ids = (e.touched ?? []).filter((id) => !!doc.nodes[id]);
    const now = Date.now();
    patch.touches = { ...s.touches, [e.path]: [...(s.touches[e.path] ?? []).filter((t) => now - t.at < 2000), { ids, author: e.author.name, provider: e.author.provider ?? null, chat: typeof e.author.chat === "number" ? e.author.chat : null, call: e.author.call ?? null, label: e.label ?? "", at: now }] };
    if (typeof e.author.chat === "number") patch.unseen = { ...s.unseen, [e.author.chat]: true };
  }
  useDesign.setState(patch);
  if (e.kind !== "measure") measureSoon(e.path);
}

const gate = createGate<DesignChanged>(
  () => {
    const a = typeof document === "undefined" ? null : document.activeElement;
    return isBusy({ pointerDown, focus: a ? { tag: a.tagName, editable: (a as HTMLElement).isContentEditable === true } : null });
  },
  applyChanged,
);
let pointerDown = false;
const noteTimers = new Map<string, ReturnType<typeof setTimeout>>();

/** "Updated from outside" for 2 s. */
function showOutside(path: string) {
  useDesign.setState((s) => ({ outside: { ...s.outside, [path]: true } }));
  clearTimeout(noteTimers.get(path));
  noteTimers.set(
    path,
    setTimeout(() => {
      noteTimers.delete(path);
      useDesign.setState((s) => {
        const outside = { ...s.outside };
        delete outside[path];
        return { outside };
      });
    }, NOTE_MS),
  );
}

/**
 * Watches `rel` while it is open in Design mode: asks Rust every 300 ms (it reloads the file when something outside
 * coool changed it and says `design-changed`) and keeps the "gone" state. Returns the stop function.
 */
export function watchDesignFile(cwd: string, rel: string): () => void {
  let stopped = false;
  let busy = false;
  const tick = async () => {
    gate.flush();
    if (busy || stopped) return;
    busy = true;
    try {
      const present = await api().designCheck(cwd, rel);
      const path = findDoc(cwd, rel)?.path;
      if (path && !stopped) {
        const was = !!useDesign.getState().gone[path];
        if (was === present) {
          useDesign.setState((s) => {
            const gone = { ...s.gone };
            if (present) delete gone[path];
            else gone[path] = true;
            return { gone };
          });
        }
      }
    } catch {
      /* a file that doesn't parse (mid-write) or a backend hiccup: the open document stays, the next tick asks again */
    } finally {
      busy = false;
    }
  };
  const t = setInterval(() => void tick(), WATCH_MS);
  return () => {
    stopped = true;
    clearInterval(t);
  };
}

let wired = false;
/** Listens for the backend's design events and asks (once, from App). */
export function wireDesign() {
  if (wired) return;
  wired = true;
  if (typeof window !== "undefined") {
    const down = () => (pointerDown = true);
    const up = () => {
      pointerDown = false;
      setTimeout(() => gate.flush(), 60);
    };
    window.addEventListener("pointerdown", down, true);
    window.addEventListener("pointerup", up, true);
    window.addEventListener("pointercancel", up, true);
    window.addEventListener("focusout", () => setTimeout(() => gate.flush(), 60), true);
  }
  const b = api();
  b.onDesignChanged(onChanged);
  b.onDesignNote((n) => useStore.getState().toast(n.text, "info"));
  b.onDesignOpenAsk(({ chat, rel }) => useDesign.setState((s) => ({ asks: { ...s.asks, [chat]: rel } })));
  b.onDesignRender(async (a) => {
    try {
      const e = findDoc(a.cwd, a.rel) ?? (await loadDoc(a.cwd, a.rel));
      const assets = assetsFor(a.cwd);
      const png = await renderNodePng(e.doc, a.node, a.scale, a.max, (src) => assets.load(src), a.format === "jpeg" ? "jpeg" : "png");
      await b.designRenderDone(a.req, png, null);
    } catch (err) {
      await b.designRenderDone(a.req, null, msg(err)).catch(() => {});
    }
  });
}

/** Takes `chat`'s open ask (the file), or null. */
export function takeDesignAsk(chat: number): string | null {
  const rel = useDesign.getState().asks[chat];
  if (rel === undefined) return null;
  useDesign.setState((s) => {
    const asks = { ...s.asks };
    delete asks[chat];
    return { asks };
  });
  return rel;
}

export function clearUnseen(chat: number) {
  if (!useDesign.getState().unseen[chat]) return;
  useDesign.setState((s) => {
    const unseen = { ...s.unseen };
    delete unseen[chat];
    return { unseen };
  });
}

// ---------- sending ops ----------

/** Applies the person's ops as one undo step. Errors show as a toast naming the step; returns whether it landed. */
export async function sendOps(cwd: string, rel: string, ops: Op[], label: string): Promise<boolean> {
  if (!ops.length) return true;
  try {
    await api().designApply(cwd, rel, ops, label);
    return true;
  } catch (e) {
    useStore.getState().toast(`Couldn't ${label.charAt(0).toLowerCase()}${label.slice(1)}: ${msg(e)}`, "error");
    return false;
  }
}

// ---------- measuring text ----------

const measureTimers = new Map<string, ReturnType<typeof setTimeout>>();
const lastSent = new Map<string, { key: string; at: number }>();

/** After a document loads or changes: texts whose real size differs from the stored box by more than half a pixel are corrected once. */
function measureSoon(path: string) {
  clearTimeout(measureTimers.get(path));
  measureTimers.set(
    path,
    setTimeout(() => {
      measureTimers.delete(path);
      const e = useDesign.getState().docs[path];
      if (!e) return;
      const sizes = measureTexts(e.doc);
      const diff: Record<string, [number, number]> = {};
      for (const [id, [w, h]] of Object.entries(sizes)) {
        const n = e.doc.nodes[id];
        const widthMatters = (n.textSize ?? "auto-width") === "auto-width";
        if (Math.abs(n.h - h) > 0.5 || (widthMatters && Math.abs(n.w - w) > 0.5)) diff[id] = [w, h];
      }
      if (!Object.keys(diff).length) return;
      const key = JSON.stringify(diff);
      const prev = lastSent.get(path);
      if (prev && prev.key === key && Date.now() - prev.at < 2000) return;
      lastSent.set(path, { key, at: Date.now() });
      void api().designMeasure(e.cwd, e.rel, diff).catch(() => {});
    }, 100),
  );
}

/** The project folder each mounted panel shows. */
export const panelCwds = new Map<string, string>();

// ---------- handles for the self-test and the panel ----------

/** Drops a pin on `panelKey`'s panel (page coordinates), numbered after its last. */
export function addPin(panelKey: string, pin: { x: number; y: number; node?: string | null; note?: string }): Pin {
  const n = getUi(panelKey).pins.reduce((m, p) => Math.max(m, p.n), 0) + 1;
  const p: Pin = { n, node: pin.node ?? null, x: pin.x, y: pin.y, note: pin.note ?? "" };
  setUi(panelKey, (u) => ({ pins: [...u.pins, p] }));
  return p;
}

/** Switches `panelKey`'s panel to a design file of the project (opening it first). */
export async function openFile(panelKey: string, rel: string, cwd?: string): Promise<void> {
  const dir = cwd ?? panelCwds.get(panelKey) ?? "";
  const e = await loadDoc(dir, rel);
  setUi(panelKey, { rel: e.rel, page: null, selection: [] });
}
