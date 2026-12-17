// The left rail's Assets tab: the document's components and variant sets (live thumbnails; click inserts an instance
// at the middle of the view, drag drops one where you let go), then its colour, text, effect and grid styles and
// variable collections with swatches and previews. Search filters every list by name.

import { memo, useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { css } from "../../lib/design/doc";
import { newId, toPage } from "../../lib/design/panelRules";
import type { Camera } from "../../lib/design/panelRules";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import { camStoreKey, useCams } from "../../lib/design/store";
import type { ColorStyle, Doc, EffectStyle, GridStyle, TextStyle } from "../../lib/design/types";
import { IChevron, IComponent, ISearch } from "../icons";
import { cx } from "../primitives";
import { canvasSizes } from "./actions";
import type { Actions } from "./actions";
import { fieldBox } from "./ui";

export const COMPONENT_MIME = "application/x-coool-component";

/** The component an asset stands for: itself, or a variant set's first variant. */
const masterOf = (doc: Doc, id: string): string | null => {
  const n = doc.nodes[id];
  if (!n) return null;
  if (n.type === "component") return id;
  return n.type === "variants" ? ((n.children ?? []).find((c) => doc.nodes[c]?.type === "component") ?? null) : null;
};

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
  return actions.send([{ op: "instance", component: comp, id, parent: c.page, x: Math.round(p.x - n.w / 2), y: Math.round(p.y - n.h / 2) }], `Insert ${name}`, [id]);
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
  const [folded, setFolded] = useState<Record<string, boolean>>({});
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

  const fold = (k: string) => setFolded((f) => ({ ...f, [k]: !f[k] }));
  const sec = (k: string, title: string, n: number, body: ReactNode) => (
    <section key={k} data-design-assets-section={k} className="border-t border-hairline first:border-t-0">
      <button type="button" onClick={() => fold(k)} aria-expanded={!folded[k]} className="flex h-8 w-full items-center gap-1.5 px-3 text-left text-[11px] font-medium text-dim outline-none transition-colors duration-150 hover:text-fg focus-visible:bg-hover">
        <IChevron size={11} className={cx("shrink-0 text-faint transition-transform duration-150", !folded[k] && "rotate-90")} />
        <span className="flex-1">{title}</span>
        <span className="font-mono text-[10.5px] text-faint tnum">{n}</span>
      </button>
      {!folded[k] && <div className="px-2 pb-2.5">{body}</div>}
    </section>
  );

  return (
    <div className="flex h-full min-h-0 w-full flex-col" data-design-assets>
      <div className="shrink-0 px-2 pb-1.5 pt-0.5">
        <div className="relative">
          <ISearch size={13} className="pointer-events-none absolute left-2 top-1/2 -translate-y-1/2 text-faint" />
          <input value={q} onChange={(e) => setQ(e.target.value)} onKeyDown={(e) => e.key === "Escape" && (setQ(""), e.stopPropagation())} placeholder="Search assets" aria-label="Search assets" data-design-assets-search className={cx(fieldBox, "w-full pl-7")} />
        </div>
      </div>
      <div className="min-h-0 flex-1 overflow-y-auto overflow-x-hidden pb-2">
        {total === 0 ? (
          <div className="flex flex-col items-start gap-2 px-3 pt-2 text-small text-faint" data-design-assets-empty>
            <span className="text-dim">Nothing to reuse yet.</span>
            <span className="leading-snug">Components, colour and text styles, effects, grids and variables of this design list here. Make a component from a frame to start.</span>
            <button type="button" disabled={!selection.length} onClick={actions.makeComponent} className="inline-flex h-7 items-center gap-1.5 rounded-[7px] px-2 text-[12px] font-medium text-dim transition-colors duration-150 hover:bg-hover hover:text-fg disabled:opacity-40 disabled:hover:bg-transparent">
              <IComponent size={13} /> Make component <span className="font-mono text-[10.5px] text-faint">⌥⌘K</span>
            </button>
            {!selection.length && <span className="text-[11px]">Select a layer first.</span>}
          </div>
        ) : found === 0 ? (
          <div className="px-3 pt-2 text-small text-faint">Nothing matches “{q.trim()}”. <button type="button" className="text-dim underline-offset-2 hover:text-fg hover:underline" onClick={() => setQ("")}>Clear the search</button></div>
        ) : (
          <>
            {comps.length > 0 && compsShown.length > 0 &&
              sec(
                "components",
                "Components",
                compsShown.length,
                <div className="grid grid-cols-2 gap-1.5">
                  {compsShown.map((c) => (
                    <button
                      key={c.id}
                      type="button"
                      draggable
                      data-design-asset={c.id}
                      title={`${c.name}: click to insert, or drag onto the canvas`}
                      onDragStart={(e) => {
                        e.dataTransfer.setData(COMPONENT_MIME, c.id);
                        e.dataTransfer.effectAllowed = "copy";
                      }}
                      onClick={() => void insertAsset(actions, panelKey, c.id)}
                      className="group flex min-w-0 flex-col gap-1 rounded-[8px] p-1 text-left outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press"
                    >
                      <span className="flex h-[64px] items-center justify-center overflow-hidden rounded-[6px] bg-[color-mix(in_oklab,var(--text)_4.5%,transparent)] p-1.5 ring-1 ring-inset ring-[var(--hairline)]">
                        <Thumb doc={doc} id={c.id} cwd={cwd} version={version} />
                      </span>
                      <span className="min-w-0 truncate px-0.5 text-[11.5px] text-fg">{c.name}</span>
                      {c.sub && <span className="-mt-1 truncate px-0.5 text-[10.5px] text-faint">{c.sub}</span>}
                    </button>
                  ))}
                </div>,
              )}
            {colors.length > 0 && sec("colors", "Colour styles", colors.length, <div className="flex flex-col">{colors.map((s) => <ColorRow key={s.id} s={s} doc={doc} />)}</div>)}
            {texts.length > 0 && sec("text", "Text styles", texts.length, <div className="flex flex-col">{texts.map((s) => <TextRow key={s.id} s={s} />)}</div>)}
            {effects.length > 0 && sec("effects", "Effect styles", effects.length, <div className="flex flex-col">{effects.map((s) => <EffectRow key={s.id} s={s} />)}</div>)}
            {grids.length > 0 && sec("grids", "Grid styles", grids.length, <div className="flex flex-col">{grids.map((s) => <GridRow key={s.id} s={s} />)}</div>)}
            {vars.length > 0 && sec("variables", "Variables", vars.length, <div className="flex flex-col">{vars.map((c) => <VarRow key={c.id} c={c} doc={doc} />)}</div>)}
          </>
        )}
      </div>
    </div>
  );
}

const row = "flex h-8 items-center gap-2 rounded-[6px] px-1.5 text-[12px] text-fg transition-colors duration-150 hover:bg-hover";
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
