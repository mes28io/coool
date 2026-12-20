// The left rail's Assets tab: the document's components and variant sets (live thumbnails; click inserts an instance
// at the middle of the view, drag drops one where you let go), then the Library: colour, text, effect and grid styles
// and variable collections, each group only when the file has some; click a row to edit it. Styles and components are
// made from a selected layer (Create style next to a fill, Create component in the inspector's header, ⌥⌘K).
// Search filters every list by name.

import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { dragEndKind } from "../../lib/design/assetDrag";
import { css } from "../../lib/design/doc";
import { frameAt, newId, toPage } from "../../lib/design/panelRules";
import type { Camera } from "../../lib/design/panelRules";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import { camStoreKey, useCams } from "../../lib/design/store";
import type { ColorStyle, Doc, EffectStyle, GridStyle, TextStyle } from "../../lib/design/types";
import { IComponent, ISearch } from "../icons";
import { Collection, ColorStyleRow, StyleName, TextStyleRow, type Send } from "./inspector/DocInspector";
import { cx } from "../primitives";
import { canvasSizes } from "./actions";
import type { Actions } from "./actions";
import { fieldBox, PopButton } from "./ui";

/** The component an asset stands for: itself, or a variant set's first variant. */
const masterOf = (doc: Doc, id: string): string | null => {
  const n = doc.nodes[id];
  if (!n) return null;
  if (n.type === "component") return id;
  return n.type === "variants" ? ((n.children ?? []).find((c) => doc.nodes[c]?.type === "component") ?? null) : null;
};

/** Where on the page a point of the window (client px) falls, when it is over the panel's canvas stage; else null. */
export function stagePoint(stage: Element | null, actions: Actions, panelKey: string, clientX: number, clientY: number): { x: number; y: number } | null {
  const c = actions.ctx();
  if (!stage || !c) return null;
  const r = stage.getBoundingClientRect();
  if (clientX < r.left || clientX > r.right || clientY < r.top || clientY > r.bottom) return null;
  const cam: Camera = useCams.getState().cams[camStoreKey(panelKey, c.e.rel, c.page)] ?? { x: 0, y: 0, zoom: 1 };
  const [x, y] = toPage(cam, clientX - r.left, clientY - r.top);
  return { x, y };
}

/**
 * Drags an asset tile onto the canvas with plain pointer events. HTML5 drag and drop never reaches the page in coool's
 * window (Tauri takes drags for file drops), so the tile follows the pointer as a small ghost and lands where it is let
 * go over the canvas. A press that doesn't move past 4 px stays a click (insert in the middle of the view).
 */
function dragAsset(e: React.PointerEvent<HTMLElement>, actions: Actions, panelKey: string, asset: string, dragged: { current: boolean }) {
  if (e.button !== 0) return;
  const tile = e.currentTarget;
  const stage = tile.closest("[data-design-panel]")?.querySelector("[data-design-stage]") ?? null;
  const x0 = e.clientX;
  const y0 = e.clientY;
  let ghost: HTMLElement | null = null;
  dragged.current = false;
  const move = (m: PointerEvent) => {
    // A move with no button held means the release happened outside the window: the drag is over.
    if (dragEndKind(m) === "cancel") return end(m);
    if (!ghost) {
      if (Math.hypot(m.clientX - x0, m.clientY - y0) < 4) return;
      dragged.current = true;
      const thumb = tile.querySelector("[data-design-asset-thumb]");
      ghost = document.createElement("div");
      ghost.dataset.designAssetGhost = asset;
      ghost.style.cssText = "position:fixed;z-index:60;pointer-events:none;width:72px;height:56px;border-radius:8px;opacity:.85;transform:translate(-50%,-50%);display:flex;align-items:center;justify-content:center;overflow:hidden;background:var(--raised);box-shadow:var(--shadow-float);border:1px solid var(--line)";
      if (thumb) ghost.appendChild(thumb.cloneNode(true));
      document.body.appendChild(ghost);
    }
    ghost.style.left = `${m.clientX}px`;
    ghost.style.top = `${m.clientY}px`;
    const over = !!stagePoint(stage, actions, panelKey, m.clientX, m.clientY);
    if (stage instanceof HTMLElement) {
      if (over) stage.dataset.designDropping = "";
      else delete stage.dataset.designDropping;
    }
  };
  const end = (u: Event) => {
    if (!dragEndKind(u)) return;
    window.removeEventListener("pointermove", move, true);
    window.removeEventListener("pointerup", end, true);
    window.removeEventListener("pointercancel", end, true);
    window.removeEventListener("lostpointercapture", end, true);
    window.removeEventListener("blur", end, true);
    window.removeEventListener("keydown", end, true);
    if (u.type === "keydown" && ghost) u.stopPropagation();
    if (stage instanceof HTMLElement) delete stage.dataset.designDropping;
    if (!ghost) return;
    ghost.remove();
    const up = u as PointerEvent;
    const at = dragEndKind(u) === "drop" ? stagePoint(stage, actions, panelKey, up.clientX, up.clientY) : null;
    if (at) void insertAsset(actions, panelKey, asset, at);
  };
  window.addEventListener("pointermove", move, true);
  window.addEventListener("pointerup", end, true);
  window.addEventListener("pointercancel", end, true);
  window.addEventListener("lostpointercapture", end, true);
  window.addEventListener("blur", end, true);
  window.addEventListener("keydown", end, true);
}

/** Puts an instance of `asset` on the page: centred on `at` (page coordinates), else on the middle of the view. */
export function insertAsset(actions: Actions, panelKey: string, asset: string, at?: { x: number; y: number }) {
  const c = actions.ctx();
  if (!c) return Promise.resolve(false);
  const comp = masterOf(c.doc, asset);
  if (!comp) return Promise.resolve(false);
  const n = c.doc.nodes[comp];
  let p = at;
  if (!p) {
    const size = canvasSizes.get(panelKey) ?? { w: 0, h: 0 };
    const cam: Camera = useCams.getState().cams[camStoreKey(panelKey, c.e.rel, c.page)] ?? { x: 0, y: 0, zoom: 1 };
    const [x, y] = toPage(cam, size.w / 2, size.h / 2);
    p = { x, y };
  }
  const id = newId(c.doc, "instance");
  const name = c.doc.nodes[asset]?.name || comp;
  // Dropped on a frame: it goes inside it (never inside the component itself), as in Figma.
  const into = at ? frameAt(c.doc, c.page, p.x, p.y, 0, 0, comp) : null;
  const ox = into?.x ?? 0;
  const oy = into?.y ?? 0;
  return actions.send([{ op: "instance", component: comp, id, parent: into?.id ?? c.page, x: Math.round(p.x - n.w / 2 - ox), y: Math.round(p.y - n.h / 2 - oy) }], `Insert ${name}`, [id]);
}

// ---------- thumbnails ----------

const thumbs = new Map<string, string>();
/** A live thumbnail of a node: drawn by the same renderer as the canvas once it scrolls into view, again (after a pause) when the document changes. */
const Thumb = memo(function Thumb({ doc, id, cwd, version }: { doc: Doc; id: string; cwd: string; version: number }) {
  const ref = useRef<HTMLDivElement>(null);
  const [shown, setShown] = useState(false);
  const key = `${cwd}|${id}|${version}`;
  const [src, setSrc] = useState<string | null>(thumbs.get(key) ?? null);
  const docRef = useRef(doc);
  docRef.current = doc;
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const io = new IntersectionObserver((es) => setShown(es.some((e) => e.isIntersecting)), { rootMargin: "80px" });
    io.observe(el);
    return () => io.disconnect();
  }, []);
  useEffect(() => {
    if (!shown) return;
    const hit = thumbs.get(key);
    if (hit) return setSrc(hit);
    let live = true;
    const t = setTimeout(() => {
      const assets = assetsFor(cwd);
      const target = masterOf(docRef.current, id) ?? id;
      renderNodePng(docRef.current, target, 2, 240, (s) => assets.load(s))
        .then((b64) => {
          const url = `data:image/png;base64,${b64}`;
          if (thumbs.size > 300) thumbs.clear();
          thumbs.set(key, url);
          if (live) setSrc(url);
        })
        .catch(() => {});
    }, thumbs.size ? 120 : 0);
    return () => {
      live = false;
      clearTimeout(t);
    };
  }, [shown, key, cwd, id]);
  return (
    <div ref={ref} className="flex h-full w-full items-center justify-center">
      {src ? <img src={src} alt="" draggable={false} className="max-h-full max-w-full object-contain" /> : <span className="size-4 rounded-[4px] bg-[color-mix(in_oklab,var(--text)_8%,transparent)]" />}
    </div>
  );
});

// ---------- the tab ----------

export function Assets({ panelKey, actions, doc, cwd, version, selection }: { panelKey: string; actions: Actions; doc: Doc; cwd: string; version: number; selection: string[] }) {
  const [q, setQ] = useState("");
  const dragged = useRef(false);
  const words = q.toLowerCase().split(/\s+/).filter(Boolean);
  const hit = (name: string) => words.every((w) => name.toLowerCase().includes(w));

  const comps = useMemo(() => {
    const out: { id: string; name: string; sub: string | null }[] = [];
    for (const [id, n] of Object.entries(doc.nodes)) {
      if (n.type === "variants") out.push({ id, name: n.name || id, sub: `${(n.children ?? []).length} variants` });
      else if (n.type === "component" && doc.nodes[n.parent]?.type !== "variants") out.push({ id, name: n.name || id, sub: null });
    }
    return out.sort((a, b) => a.name.localeCompare(b.name));
  }, [doc.nodes]);
  const colors = (doc.styles.colors ?? []).filter((s) => hit(s.name));
  const texts = (doc.styles.text ?? []).filter((s) => hit(s.name));
  const effects = (doc.styles.effects ?? []).filter((s) => hit(s.name));
  const grids = (doc.styles.grids ?? []).filter((s) => hit(s.name));
  const vars = (doc.variables ?? []).filter((c) => hit(c.name) || c.vars.some((v) => hit(v.name)));
  const compsShown = comps.filter((c) => hit(c.name));
  const total = comps.length + (doc.styles.colors?.length ?? 0) + (doc.styles.text?.length ?? 0) + (doc.styles.effects?.length ?? 0) + (doc.styles.grids?.length ?? 0) + (doc.variables?.length ?? 0);
  const found = compsShown.length + colors.length + texts.length + effects.length + grids.length + vars.length;

  const send: Send = (ops, label) => void actions.send(ops.map((o) => ({ op: "style", ...o })) as never, label);
  const sendVar = (ops: Record<string, unknown>[], label: string) => void actions.send(ops.map((o) => ({ op: "variable", ...o })) as never, label);
  const allVars = (doc.variables ?? []).flatMap((c) => c.vars.map((v) => v.id));
  const libraryShown = colors.length + texts.length + effects.length + grids.length + vars.length > 0;
  const group = (k: string, title: string, body: ReactNode) => (
    <div key={k} data-design-assets-section={k} className="pb-1">
      <div className="flex h-7 items-center px-3 text-[11px] text-faint">{title}</div>
      <div className="flex flex-col px-1.5">{body}</div>
    </div>
  );
  const head = (title: string, n: number) => (
    <div className="flex h-9 items-center justify-between pl-4 pr-3 text-[11px] font-medium text-dim">
      <span>{title}</span>
      <span className="font-mono text-[10.5px] text-faint tnum">{n}</span>
    </div>
  );

  return (
    <div className="flex h-full min-h-0 w-full flex-col" data-design-assets>
      <div className="shrink-0 px-2 pb-1.5 pt-0.5">
        <div className="relative">
          <ISearch size={14} className="pointer-events-none absolute left-2.5 top-1/2 -translate-y-1/2 text-faint" />
          <input value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === "Escape" && (setQ(""), e.stopPropagation())} placeholder="Search assets" aria-label="Search assets" data-design-assets-search className={cx(fieldBox, "w-full pl-8")} />
        </div>
      </div>
      <div className="scroll min-h-0 flex-1 !overflow-x-hidden pb-2">
        {total === 0 ? (
          <div className="flex flex-col items-start gap-0.5 pl-4 pr-3 pt-2 text-small" data-design-assets-empty>
            <span className="text-dim">No components or styles yet</span>
            <button type="button" disabled={!selection.length} onClick={actions.makeComponent} title={selection.length === 1 && doc.nodes[selection[0]] ? `Make ${doc.nodes[selection[0]].name || "the layer"} a component` : selection.length ? "Make the selection a component" : "Select a layer first"} className="-ml-2 inline-flex h-7 w-[calc(100%+8px)] items-center gap-1.5 rounded-[7px] px-2 text-[12px] text-fg transition-colors duration-150 hover:bg-hover disabled:text-faint disabled:hover:bg-transparent">
              <IComponent size={14} className="shrink-0" />
              <span className="min-w-0 flex-1 truncate text-left">Create component</span>
              <span className="shrink-0 font-mono text-[10.5px] text-faint">⌥⌘K</span>
            </button>
          </div>
        ) : found === 0 ? (
          <div className="pl-4 pr-3 pt-2 text-small text-faint">Nothing matches “{q.trim()}”. <button type="button" className="text-dim underline-offset-2 hover:text-fg hover:underline" onClick={() => setQ("")}>Clear the search</button></div>
        ) : (
          <>
            {compsShown.length > 0 && (
              <section data-design-assets-section="components">
                {head("Components", compsShown.length)}
                <div className="grid grid-cols-2 gap-1.5 px-2 pb-2.5">
                  {compsShown.map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      draggable={false}
                      data-design-asset={c.id}
                      title={`${c.name}: click to insert, or drag onto the canvas`}
                      onPointerDown={(e) => dragAsset(e, actions, panelKey, c.id, dragged)}
                      onClick={() => {
                        if (dragged.current) return void (dragged.current = false);
                        void insertAsset(actions, panelKey, c.id);
                      }}
                      className="group flex min-w-0 flex-col gap-1 rounded-[8px] p-1 text-left outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press"
                    >
                      <span data-design-asset-thumb className="flex h-[64px] items-center justify-center overflow-hidden rounded-[6px] bg-[color-mix(in_oklab,var(--text)_4.5%,transparent)] p-1.5 ring-1 ring-inset ring-[var(--hairline)]">
                        <Thumb doc={doc} id={c.id} cwd={cwd} version={version} />
                      </span>
                      <span className="min-w-0 truncate px-0.5 text-[11.5px] text-fg">{c.name}</span>
                      {c.sub && <span className="-mt-1 truncate px-0.5 text-[10.5px] text-faint">{c.sub}</span>}
                    </button>
                  ))}
                </div>
              </section>
            )}
            {libraryShown && (
              <section data-design-library className={cx(compsShown.length > 0 && "border-t border-hairline")}>
                {head("Library", colors.length + texts.length + effects.length + grids.length + vars.length)}
                {colors.length > 0 && group("colors", "Colour styles", colors.map((s) => (
                  <Edit key={s.id} width={252} title={`Edit ${s.name}`} trigger={<ColorRow s={s} doc={doc} />}>
                    <ColorStyleRow c={s} doc={doc} onSend={send} />
                  </Edit>
                )))}
                {texts.length > 0 && group("text", "Text styles", texts.map((s) => (
                  <Edit key={s.id} width={240} title={`Edit ${s.name}`} trigger={<TextRow s={s} />}>
                    <TextStyleRow t={s} onSend={send} />
                  </Edit>
                )))}
                {effects.length > 0 && group("effects", "Effect styles", effects.map((s) => (
                  <Edit key={s.id} width={240} title={`Rename or delete ${s.name}`} trigger={<EffectRow s={s} />}>
                    <StyleName kind="effect" id={s.id} name={s.name} note={`${s.effects.length} effect${s.effects.length === 1 ? "" : "s"}`} onSend={send} />
                  </Edit>
                )))}
                {grids.length > 0 && group("grids", "Grid styles", grids.map((s) => (
                  <Edit key={s.id} width={240} title={`Rename or delete ${s.name}`} trigger={<GridRow s={s} />}>
                    <StyleName kind="grid" id={s.id} name={s.name} note={`${s.grids.length} grid${s.grids.length === 1 ? "" : "s"}`} onSend={send} />
                  </Edit>
                )))}
                {vars.length > 0 && group("variables", "Variables", vars.map((c) => (
                  <Edit key={c.id} width={320} title={`Edit ${c.name}`} trigger={<VarRow c={c} doc={doc} />}>
                    <Collection doc={doc} col={c} send={sendVar} allVars={allVars} />
                  </Edit>
                )))}
              </section>
            )}
          </>
        )}
      </div>
    </div>
  );
}

/** A Library row that opens its editor in a popover. */
function Edit({ trigger, children, width, title }: { trigger: ReactNode; children: ReactNode; width: number; title: string }) {
  return (
    <PopButton width={width} title={title} className="w-full" triggerClassName="block w-full rounded-[7px] text-left outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]" trigger={trigger}>
      {() => <div className="flex flex-col gap-2 p-3">{children}</div>}
    </PopButton>
  );
}

const row = "flex h-[30px] items-center gap-2 rounded-[7px] px-1.5 text-[12px] text-fg transition-colors duration-150 hover:bg-hover";
const sub = "ml-auto shrink-0 font-mono text-[10.5px] text-faint";

function ColorRow({ s, doc }: { s: ColorStyle; doc: Doc }) {
  return (
    <div className={row} data-design-style={s.id}>
      <span className="size-[18px] shrink-0 rounded-[5px] ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_16%,transparent)]" style={{ background: css(doc, s.value) ?? "transparent" }} />
      <span className="min-w-0 flex-1 truncate">{s.name}</span>
      <span className={sub}>{s.value.startsWith("#") ? s.value.toUpperCase() : ""}</span>
    </div>
  );
}

function TextRow({ s }: { s: TextStyle }) {
  const f = s.font;
  return (
    <div className={row} data-design-style={s.id}>
      <span className="w-[26px] shrink-0 truncate text-center text-dim" style={{ fontFamily: f.family, fontWeight: f.weight, fontStyle: f.italic ? "italic" : undefined, fontSize: Math.min(f.size ?? 14, 17), lineHeight: 1 }}>Aa</span>
      <span className="min-w-0 flex-1 truncate">{s.name}</span>
      <span className={sub}>{f.size ? `${f.size}${f.lineHeight ? `/${f.lineHeight}` : ""}` : ""}</span>
    </div>
  );
}

function EffectRow({ s }: { s: EffectStyle }) {
  const sh = s.effects.find((e) => e.type === "drop-shadow");
  const blur = s.effects.find((e) => e.type === "layer-blur" || e.type === "background-blur");
  return (
    <div className={row} data-design-style={s.id}>
      <span className="flex size-[22px] shrink-0 items-center justify-center">
        <span className="size-[12px] rounded-[3px] bg-raised ring-1 ring-inset ring-[var(--hairline)]" style={{ boxShadow: sh ? `${Math.min(sh.x ?? 0, 3)}px ${Math.min(sh.y ?? 2, 3)}px ${Math.min(sh.blur ?? 4, 6)}px ${sh.color ?? "rgba(0,0,0,.35)"}` : undefined, filter: blur ? `blur(${Math.min(blur.blur ?? 2, 2)}px)` : undefined }} />
      </span>
      <span className="min-w-0 flex-1 truncate">{s.name}</span>
      <span className={sub}>{s.effects.length > 1 ? `${s.effects.length} effects` : (s.effects[0]?.type ?? "").replace("-", " ")}</span>
    </div>
  );
}

function GridRow({ s }: { s: GridStyle }) {
  const g = s.grids[0];
  return (
    <div className={row} data-design-style={s.id}>
      <span className="relative size-[22px] shrink-0 overflow-hidden rounded-[4px] ring-1 ring-inset ring-[var(--hairline)]" style={{ backgroundImage: g?.type === "rows" ? "repeating-linear-gradient(to bottom, var(--faint) 0 1px, transparent 1px 5px)" : g?.type === "columns" ? "repeating-linear-gradient(to right, var(--faint) 0 3px, transparent 3px 6px)" : "linear-gradient(var(--faint) 1px, transparent 1px), linear-gradient(90deg, var(--faint) 1px, transparent 1px)", backgroundSize: g?.type === "grid" ? "5px 5px" : undefined, opacity: 0.7 }} />
      <span className="min-w-0 flex-1 truncate">{s.name}</span>
      <span className={sub}>{g ? (g.type === "grid" ? `${g.size ?? 8}px` : `${g.count ?? ""} ${g.type}`.trim()) : ""}</span>
    </div>
  );
}

function VarRow({ c, doc }: { c: NonNullable<Doc["variables"]>[number]; doc: Doc }) {
  const mode = c.modes[0]?.id;
  const swatches = c.vars.filter((v) => v.type === "color").slice(0, 5);
  return (
    <div className={row} data-design-collection={c.id} title={c.modes.map((m) => m.name).join(", ")}>
      <span className="flex w-[26px] shrink-0 -space-x-1">
        {swatches.length ? swatches.map((v) => <span key={v.id} className="size-[12px] rounded-full ring-1 ring-[var(--bg)]" style={{ background: css(doc, String(v.values[mode ?? ""] ?? "")) ?? "var(--faint)" }} />) : <span className="size-[12px] rounded-full bg-[color-mix(in_oklab,var(--text)_14%,transparent)]" />}
      </span>
      <span className="min-w-0 flex-1 truncate">{c.name}</span>
      <span className={sub}>{c.vars.length} · {c.modes.length} {c.modes.length === 1 ? "mode" : "modes"}</span>
    </div>
  );
}
