// The colour picker: a saturation/brightness square, hue and alpha sliders, a hex field, RGB / HSB numbers, an
// eyedropper, the document's colours, colour styles and colour variables, and (for paints) Solid / Linear / Radial /
// Angular / Image with a gradient stops bar. Drags preview inside the picker and send ONE edit on release (one undo
// step). `ColorField` is the compact swatch + hex + opacity row the sections use.

import { useEffect, useMemo, useRef, useState, type ReactNode } from "react";
import { api } from "../../lib/backend";
import { colorAt, css, paintObj } from "../../lib/design/doc";
import { docColors, formatColor, hsvToRgb, normalizeHex, opaque, parseColor, rgbToHsv, startEyedropper, withAlpha, type Hsva } from "../../lib/design/color";
import { addStop, convertPaint, moveStop, removeStop, rotateHandles, setStopColor } from "../../lib/design/inspectorRules";
import type { Doc, ImageFit, Paint, PaintObj, PaintType, Stop } from "../../lib/design/types";
import { useStore } from "../../store";
import { IClose, IImage, IRefresh } from "../icons";
import { cx } from "../primitives";
import { MiniButton, NumField, PopButton, RefChip, SegRow, TextField } from "./ui";

const CHECKER = "repeating-conic-gradient(#c9c9c9 0% 25%, #fff 0% 50%) 50% / 8px 8px";
const clamp01 = (n: number) => Math.min(1, Math.max(0, n));

// ---------- swatches ----------

/** The CSS background of a paint: a colour, a gradient, or null (images and nothing). */
export function paintCss(doc: Doc, p: Paint | undefined | null, at: string | null = null): string | null {
  if (p === undefined || p === null) return null;
  const o = paintObj(p);
  const col = (c: string | undefined) => {
    const r = colorAt(doc, at, c);
    const v = r ? parseColor(r) : null;
    return v ? (v.a >= 1 ? opaque(r!) : `rgba(${v.r}, ${v.g}, ${v.b}, ${+v.a.toFixed(3)})`) : "transparent";
  };
  if (o.type === "solid") return col(o.color);
  if (o.type === "image") return null;
  const stops = (o.stops ?? []).map((s) => `${col(s.color)} ${Math.round(s.at * 100)}%`).join(", ");
  if (!stops) return null;
  if (o.type === "linear") {
    const f = o.from ?? [0.5, 0], t = o.to ?? [0.5, 1];
    const deg = (Math.atan2(t[0] - f[0], -(t[1] - f[1])) * 180) / Math.PI;
    return `linear-gradient(${Math.round(deg)}deg, ${stops})`;
  }
  if (o.type === "radial") return `radial-gradient(circle at 50% 50%, ${stops})`;
  return `conic-gradient(from 0deg at 50% 50%, ${stops})`;
}

/** A square of colour over a checkerboard, with a hairline ring. */
export function Swatch({ bg, size = 20, round = 5, className, children }: { bg: string | null; size?: number; round?: number; className?: string; children?: ReactNode }) {
  return (
    <span className={cx("relative inline-block shrink-0 overflow-hidden ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_16%,transparent)]", className)} style={{ width: size, height: size, borderRadius: round, background: CHECKER }}>
      <span className="absolute inset-0" style={{ background: bg ?? "transparent" }} />
      {children}
    </span>
  );
}

// ---------- drag ----------

function dragger(onMove: (fx: number, fy: number) => void, onEnd: () => void) {
  return (e: React.PointerEvent<HTMLElement>) => {
    if (e.button !== 0) return;
    e.preventDefault();
    const el = e.currentTarget;
    el.setPointerCapture(e.pointerId);
    const at = (ev: PointerEvent) => {
      const r = el.getBoundingClientRect();
      onMove(clamp01((ev.clientX - r.left) / Math.max(1, r.width)), clamp01((ev.clientY - r.top) / Math.max(1, r.height)));
    };
    at(e.nativeEvent);
    const mv = (ev: PointerEvent) => at(ev);
    const up = () => {
      el.removeEventListener("pointermove", mv);
      el.removeEventListener("pointerup", up);
      el.removeEventListener("pointercancel", up);
      onEnd();
    };
    el.addEventListener("pointermove", mv);
    el.addEventListener("pointerup", up);
    el.addEventListener("pointercancel", up);
  };
}

function Slider({ value, onChange, onEnd, background, label, thumbColor }: { value: number; onChange: (v: number) => void; onEnd: () => void; background: string; label: string; thumbColor: string }) {
  return (
    <div
      role="slider"
      tabIndex={0}
      aria-label={label}
      aria-valuenow={Math.round(value * 100)}
      onPointerDown={dragger((x) => onChange(x), onEnd)}
      onKeyDown={(e) => {
        const d = (e.shiftKey ? 0.1 : 0.01) * (e.key === "ArrowRight" || e.key === "ArrowUp" ? 1 : e.key === "ArrowLeft" || e.key === "ArrowDown" ? -1 : 0);
        if (!d) return;
        e.preventDefault();
        e.stopPropagation();
        onChange(clamp01(value + d));
        onEnd();
      }}
      className="relative h-3 w-full cursor-pointer touch-none rounded-full outline-none ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_14%,transparent)] focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
      style={{ background }}
    >
      <span className="pointer-events-none absolute top-1/2 size-[14px] -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgb(0_0_0/0.35),0_1px_3px_rgb(0_0_0/0.4)]" style={{ left: `${value * 100}%`, background: thumbColor }} />
    </div>
  );
}

// ---------- the colour body ----------

type Mode = "rgb" | "hsb";

/**
 * Edits one colour string. `value` is `#RRGGBB[AA]`, `@style` or `$variable`; `onCommit` gets the new one once per
 * edit (a drag commits on release). Below the controls: the document's colours, colour styles and variables.
 * An empty `value` (no paint yet) starts the square at a neutral grey with an empty hex field ("None"); nothing is
 * committed until the person picks something.
 */
export function ColorBody({ doc, value: given, onCommit, refs = true }: { doc: Doc; value: string | null | undefined; onCommit: (c: string) => void; refs?: boolean }) {
  const value = given ?? "";
  const resolved = (value ? colorAt(doc, null, value) : null) ?? (value ? "#000000" : "#808080");
  const parsed = parseColor(resolved) ?? { r: 0, g: 0, b: 0, a: 1 };
  const [picked, setPicked] = useState(false);
  const [hsv, setHsv] = useState<Hsva>(() => rgbToHsv(parsed));
  const live = useRef(hsv);
  live.current = hsv;
  const dragging = useRef(false);
  const [mode, setMode] = useState<Mode>("rgb");
  const [tab, setTab] = useState<"doc" | "style" | "var">("doc");
  // The outside changed the colour (undo, an agent): follow it, keeping the hue of a grey.
  useEffect(() => {
    if (dragging.current) return;
    if (formatColor(hsvToRgb(live.current)) === formatColor(parsed)) return;
    const n = rgbToHsv(parsed);
    setHsv((h) => ({ ...n, h: n.s === 0 || n.v === 0 ? h.h : n.h }));
    // eslint-disable-next-line react-hooks/exhaustive-deps -- by value
  }, [resolved]);
  const rgb = hsvToRgb(hsv);
  const hex = formatColor(rgb);
  const hue = formatColor(hsvToRgb({ h: hsv.h, s: 1, v: 1, a: 1 }));
  const begin = () => ((dragging.current = true), setPicked(true));
  const end = () => {
    dragging.current = false;
    onCommit(formatColor(hsvToRgb(live.current)));
  };
  const setAndCommit = (h: Hsva) => {
    setPicked(true);
    setHsv(h);
    live.current = h;
    onCommit(formatColor(hsvToRgb(h)));
  };
  const fromRgb = (patch: Partial<{ r: number; g: number; b: number }>) => {
    const c = { ...rgb, ...patch };
    const n = rgbToHsv({ r: Math.min(255, Math.max(0, c.r)), g: Math.min(255, Math.max(0, c.g)), b: Math.min(255, Math.max(0, c.b)), a: hsv.a });
    setAndCommit({ ...n, h: n.s === 0 || n.v === 0 ? hsv.h : n.h });
  };
  const styles = refs ? (doc.styles.colors ?? []) : [];
  const vars = refs ? (doc.variables ?? []).flatMap((c) => c.vars.filter((v) => v.type === "color").map((v) => ({ id: v.id, name: v.name, col: c.name }))) : [];
  const used = useMemo(() => docColors(doc).slice(0, 28), [doc]);
  const tabs = [{ value: "doc" as const, label: "Document" }, ...(styles.length ? [{ value: "style" as const, label: "Styles" }] : []), ...(vars.length ? [{ value: "var" as const, label: "Variables" }] : [])];
  const eyedrop = () => {
    const ok = startEyedropper((h) => h && setAndCommit({ ...rgbToHsv({ ...(parseColor(h) ?? rgb), a: hsv.a }), h: rgbToHsv(parseColor(h) ?? rgb).s === 0 ? hsv.h : rgbToHsv(parseColor(h) ?? rgb).h }));
    if (!ok) useStore.getState().toast("The eyedropper isn't available here yet", "info");
  };
  const isRef = value.startsWith("@") || value.startsWith("$");
  const none = !value && !picked;
  return (
    <div className="flex flex-col gap-2 p-3" data-design-color-body>
      <div
        className="relative h-[132px] w-full cursor-crosshair touch-none overflow-hidden rounded-[8px] ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_14%,transparent)]"
        style={{ background: `linear-gradient(to top, #000, transparent), linear-gradient(to right, #fff, ${hue})` }}
        data-design-sv
        onPointerDown={(e) => {
          begin();
          dragger(
            (x, y) => setHsv((h) => ({ ...h, s: x, v: 1 - y })),
            end,
          )(e);
        }}
      >
        <span className="pointer-events-none absolute size-[14px] -translate-x-1/2 -translate-y-1/2 rounded-full border-2 border-white shadow-[0_0_0_1px_rgb(0_0_0/0.4),0_1px_3px_rgb(0_0_0/0.4)]" style={{ left: `${hsv.s * 100}%`, top: `${(1 - hsv.v) * 100}%`, background: opaque(hex) }} />
      </div>
      <div className="flex items-center gap-2">
        <button type="button" title="Pick a colour from the screen" aria-label="Eyedropper" onClick={eyedrop} className="inline-flex size-7 shrink-0 items-center justify-center rounded-[6px] text-dim hover:bg-hover hover:text-fg">
          <svg width="15" height="15" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            <path d="M10.2 2.6a1.9 1.9 0 112.7 2.7l-1.1 1.1-2.7-2.7zM9.1 3.7l2.7 2.7-5.6 5.6c-.3.3-.6.5-1 .6l-1.9.5.5-1.9c.1-.4.3-.7.6-1z" />
          </svg>
        </button>
        <div className="flex min-w-0 flex-1 flex-col gap-2">
          <Slider value={hsv.h / 360} label="Hue" onChange={(v) => (begin(), setHsv((h) => ({ ...h, h: Math.min(359.99, v * 360) })))} onEnd={end} thumbColor={hue} background="linear-gradient(to right, #f00, #ff0, #0f0, #0ff, #00f, #f0f, #f00)" />
          <Slider
            value={hsv.a}
            label="Opacity"
            onChange={(v) => (begin(), setHsv((h) => ({ ...h, a: Math.round(v * 100) / 100 })))}
            onEnd={end}
            thumbColor={opaque(hex)}
            background={`linear-gradient(to right, transparent, ${opaque(hex)}), ${CHECKER}`}
          />
        </div>
      </div>
      <div className="flex items-center gap-1.5">
        <SegRow<Mode> value={mode} onChange={setMode} options={[{ value: "rgb", label: "RGB", title: "Red, green, blue" }, { value: "hsb", label: "HSB", title: "Hue, saturation, brightness" }]} className="w-[84px] shrink-0" />
        <div className="min-w-0 flex-1">
          <TextField
            value={isRef ? value : none ? "" : hex.toUpperCase()}
            mono
            data="hex"
            placeholder={none ? "None" : "#RRGGBB"}
            onCommit={(t) => {
              const s = t.trim();
              const style = styles.find((x) => x.name.toLowerCase() === s.toLowerCase() || `@${x.id}` === s);
              if (style) return onCommit(`@${style.id}`);
              const h = normalizeHex(s);
              if (h) setAndCommit(rgbToHsv(parseColor(h)!));
            }}
          />
        </div>
      </div>
      <div className="grid grid-cols-[1fr_1fr_1fr_1.25fr] gap-x-1.5 gap-y-1" data-design-color-values>
        {(mode === "rgb"
          ? [
              { k: "R", v: rgb.r, max: 255, d: "r", on: (v: number) => fromRgb({ r: v }) },
              { k: "G", v: rgb.g, max: 255, d: "g", on: (v: number) => fromRgb({ g: v }) },
              { k: "B", v: rgb.b, max: 255, d: "b", on: (v: number) => fromRgb({ b: v }) },
            ]
          : [
              { k: "H", v: Math.round(hsv.h), max: 360, d: "h", on: (v: number) => setAndCommit({ ...hsv, h: v % 360 }) },
              { k: "S", v: Math.round(hsv.s * 100), max: 100, d: "s", on: (v: number) => setAndCommit({ ...hsv, s: v / 100 }) },
              { k: "B", v: Math.round(hsv.v * 100), max: 100, d: "v", on: (v: number) => setAndCommit({ ...hsv, v: v / 100 }) },
            ]
        ).map((f) => (
          <NumField key={f.d} title={f.k} value={f.v} min={0} max={f.max} onCommit={f.on} data={f.d} />
        ))}
        <NumField title="Opacity" value={Math.round(hsv.a * 100)} min={0} max={100} suffix="%" onCommit={(v) => setAndCommit({ ...hsv, a: v / 100 })} data="a" />
        {(mode === "rgb" ? ["R", "G", "B", "A"] : ["H", "S", "B", "A"]).map((k, i) => (
          <span key={i} className="text-center text-[11px] font-medium text-faint">{k}</span>
        ))}
      </div>
      {tabs.length > 0 && (
        <div className="flex flex-col gap-2 border-t border-hairline pt-2">
          {tabs.length > 1 ? <SegRow value={tab} onChange={setTab} options={tabs.map((t) => ({ value: t.value, label: t.label, title: t.label }))} /> : <div className="text-[11px] font-medium text-faint">Document colours</div>}
          {tab === "doc" &&
            (used.length ? (
              <div className="grid grid-cols-8 gap-1.5" data-design-doc-colors>
                {used.map((u) => (
                  <button key={u.color} type="button" title={`${u.color} · used ${u.count}×`} onClick={() => onCommit(u.color)} className="rounded-[5px] outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]">
                    <Swatch bg={css(doc, u.color)} size={22} round={5} className={cx(u.color === hex && "ring-2 ring-[var(--text)]")} />
                  </button>
                ))}
              </div>
            ) : (
              <div className="text-[11px] text-faint">Colours you use in this design show up here.</div>
            ))}
          {tab === "style" && (
            <div className="flex max-h-[140px] flex-col overflow-auto">
              {styles.map((s) => (
                <button key={s.id} type="button" onClick={() => onCommit(`@${s.id}`)} className={cx("flex h-7 shrink-0 items-center gap-2 rounded-[7px] px-1.5 text-left text-[12px] hover:bg-hover", value === `@${s.id}` && "bg-hover")}>
                  <Swatch bg={css(doc, s.value)} size={16} round={4} />
                  <span className="min-w-0 flex-1 truncate">{s.name}</span>
                  <span className="font-mono text-[10.5px] text-faint">{s.value}</span>
                </button>
              ))}
            </div>
          )}
          {tab === "var" && (
            <div className="flex max-h-[140px] flex-col overflow-auto">
              {vars.map((v) => (
                <button key={v.id} type="button" onClick={() => onCommit(`$${v.id}`)} className={cx("flex h-7 shrink-0 items-center gap-2 rounded-[7px] px-1.5 text-left text-[12px] hover:bg-hover", value === `$${v.id}` && "bg-hover")}>
                  <Swatch bg={css(doc, `$${v.id}`)} size={16} round={4} />
                  <span className="min-w-0 flex-1 truncate">{v.name}</span>
                  <span className="truncate text-[10.5px] text-faint">{v.col}</span>
                </button>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

// ---------- the paint picker ----------

const TYPES: { value: PaintType; label: string }[] = [
  { value: "solid", label: "Solid" },
  { value: "linear", label: "Linear" },
  { value: "radial", label: "Radial" },
  { value: "angular", label: "Angular" },
  { value: "image", label: "Image" },
];

/** Chooses a picture from disk into design/assets (the same import "Add image" uses); null when cancelled or it failed. */
export async function pickImage(cwd: string): Promise<string | null> {
  try {
    const { open } = await import("@tauri-apps/plugin-dialog");
    const r = await open({ multiple: false, directory: false, title: "Choose a picture", filters: [{ name: "Pictures", extensions: ["png", "jpg", "jpeg", "gif", "webp", "svg"] }] });
    if (typeof r !== "string") return null;
    return (await api().designImportImage(cwd, r)).rel;
  } catch (e) {
    useStore.getState().toast(`Couldn't add that picture: ${e instanceof Error ? e.message : String(e)}`, "error");
    return null;
  }
}

/** A paint's compact form: a plain colour string when nothing else is set. */
export function tidyPaint(o: PaintObj): Paint {
  const keys = Object.keys(o).filter((k) => (o as unknown as Record<string, unknown>)[k] !== undefined);
  return o.type === "solid" && o.color && keys.every((k) => k === "type" || k === "color") ? o.color : o;
}

/** The picker for a fill or a stroke: type switch, then the colour, the gradient (stops bar and the stop's colour) or the image. */
export function PaintPicker({ doc, paint, onChange, cwd, types = ["solid", "linear", "radial", "angular", "image"] }: { doc: Doc; paint: Paint; onChange: (p: Paint) => void; cwd: string; types?: PaintType[] }) {
  const o = paintObj(paint);
  const [sel, setSel] = useState(0);
  const commit = (n: PaintObj) => onChange(tidyPaint(n));
  const switchTo = async (t: PaintType) => {
    if (t === o.type) return;
    if (t === "image") {
      const src = o.src || (await pickImage(cwd));
      if (!src) return;
      return commit({ ...convertPaint(o, "image"), src });
    }
    setSel(0);
    commit(convertPaint(o, t, "#000000"));
  };
  return (
    <div data-design-paint-picker={o.type}>
      {types.length > 1 && (
        <div className="px-3 pt-3">
          <SegRow<PaintType> value={o.type} onChange={(t) => void switchTo(t)} options={TYPES.filter((t) => types.includes(t.value)).map((t) => ({ value: t.value, label: t.label, title: t.label }))} className="w-full" data="paint-type" />
        </div>
      )}
      {o.type === "solid" && <ColorBody doc={doc} value={o.color ?? "#000000"} onCommit={(c) => commit({ ...o, color: c })} />}
      {(o.type === "linear" || o.type === "radial" || o.type === "angular") && <GradientEditor doc={doc} o={o} sel={sel} setSel={setSel} commit={commit} />}
      {o.type === "image" && <ImageEditor o={o} cwd={cwd} commit={commit} />}
    </div>
  );
}

function GradientEditor({ doc, o, sel, setSel, commit }: { doc: Doc; o: PaintObj; sel: number; setSel: (i: number) => void; commit: (o: PaintObj) => void }) {
  const stops = o.stops ?? [];
  const [drag, setDrag] = useState<{ i: number; at: number } | null>(null);
  const shownStops: Stop[] = drag ? moveStop(stops, drag.i, drag.at) : stops;
  const i = Math.min(sel, stops.length - 1);
  const bar = useRef<HTMLDivElement>(null);
  const bg = `linear-gradient(to right, ${[...shownStops].sort((a, b) => a.at - b.at).map((s) => `${css(doc, s.color) ?? "transparent"} ${s.at * 100}%`).join(", ")})`;
  const down = (idx: number) => (e: React.PointerEvent) => {
    if (e.button !== 0) return;
    e.preventDefault();
    e.stopPropagation();
    setSel(idx);
    const el = bar.current!;
    el.focus();
    const handle = e.currentTarget as HTMLElement;
    handle.setPointerCapture(e.pointerId);
    let cur = stops[idx].at;
    let moved = false;
    const mv = (ev: PointerEvent) => {
      const r = el.getBoundingClientRect();
      cur = Math.round(clamp01((ev.clientX - r.left) / r.width) * 1000) / 1000;
      moved = true;
      setDrag({ i: idx, at: cur });
    };
    const up = () => {
      handle.removeEventListener("pointermove", mv);
      handle.removeEventListener("pointerup", up);
      setDrag(null);
      if (moved) commit({ ...o, stops: moveStop(stops, idx, cur) });
    };
    handle.addEventListener("pointermove", mv);
    handle.addEventListener("pointerup", up);
  };
  const stop = stops[i];
  return (
    <div className="flex flex-col gap-2 px-3 pt-3" data-design-gradient>
      <div className="flex items-center gap-1.5">
        <div
          ref={bar}
          tabIndex={0}
          role="group"
          aria-label="Gradient stops: click to add, drag to move, Delete removes"
          title="Click to add a stop · drag to move · Delete removes the selected stop"
          data-design-stops
          onPointerDown={(e) => {
            if (e.target !== e.currentTarget) return;
            const r = e.currentTarget.getBoundingClientRect();
            const next = addStop(stops, (e.clientX - r.left) / r.width);
            const idx = next.findIndex((s) => !stops.includes(s) && !stops.some((t) => t.at === s.at && t.color === s.color));
            setSel(idx < 0 ? 0 : idx);
            commit({ ...o, stops: next });
          }}
          onKeyDown={(e) => {
            if ((e.key === "Delete" || e.key === "Backspace") && stops.length > 2) {
              e.preventDefault();
              e.stopPropagation();
              commit({ ...o, stops: removeStop(stops, i) });
              setSel(Math.max(0, i - 1));
            }
          }}
          className="relative h-[20px] flex-1 cursor-copy rounded-[6px] outline-none ring-1 ring-inset ring-[color-mix(in_oklab,var(--text)_14%,transparent)] focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
          style={{ background: `${bg}, ${CHECKER}` }}
        >
          {shownStops.map((s, k) => (
            <span
              key={k}
              onPointerDown={down(k)}
              className={cx("absolute top-1/2 size-[14px] -translate-x-1/2 -translate-y-1/2 cursor-grab rounded-full border-2 shadow-[0_0_0_1px_rgb(0_0_0/0.4)] active:cursor-grabbing", k === i ? "z-10 border-[var(--status-running)]" : "border-white")}
              style={{ left: `${s.at * 100}%`, background: css(doc, s.color) ?? "transparent" }}
              data-design-stop={k}
            />
          ))}
        </div>
        {o.type === "linear" && (
          <MiniButton
            title="Rotate the gradient 90°"
            onClick={() => commit({ ...o, ...rotateHandles(o.from, o.to, "linear") })}
            data="rotate-gradient"
          >
            <IRefresh size={13} />
          </MiniButton>
        )}
      </div>
      {stop && (
        <div className="flex items-center gap-1.5">
          <NumField label="%" value={Math.round(stop.at * 100)} min={0} max={100} onCommit={(v) => commit({ ...o, stops: moveStop(stops, i, v / 100) })} className="w-[72px] shrink-0" title="Where this stop sits" data="stop-at" />
          <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-faint">{stop.color}</span>
          <MiniButton title={stops.length <= 2 ? "A gradient keeps two stops" : "Remove this stop"} disabled={stops.length <= 2} onClick={() => (commit({ ...o, stops: removeStop(stops, i) }), setSel(Math.max(0, i - 1)))}>
            <IClose size={12} />
          </MiniButton>
        </div>
      )}
      {stop && <ColorBody key={i} doc={doc} value={stop.color} onCommit={(c) => commit({ ...o, stops: setStopColor(stops, i, c) })} />}
    </div>
  );
}

function ImageEditor({ o, cwd, commit }: { o: PaintObj; cwd: string; commit: (o: PaintObj) => void }) {
  const fit = o.fit ?? "fill";
  return (
    <div className="flex flex-col gap-2 p-3" data-design-image-paint>
      <button
        type="button"
        onClick={async () => {
          const src = await pickImage(cwd);
          if (src) commit({ ...o, src });
        }}
        className="flex h-9 items-center gap-2 rounded-[8px] border border-line px-2.5 text-left text-[12px] hover:bg-hover"
        data-design-choose-image
      >
        <IImage size={15} className="shrink-0 text-faint" />
        <span className="min-w-0 flex-1 truncate">{o.src ? o.src.replace(/^.*\//, "") : "Choose an image"}</span>
        <span className="text-[11px] text-faint">{o.src ? "Replace" : "Browse"}</span>
      </button>
      <SegRow<ImageFit>
        value={fit}
        onChange={(f) => commit({ ...o, fit: f })}
        options={[{ value: "fill", label: "Fill", title: "Cover the shape" }, { value: "fit", label: "Fit", title: "Show the whole picture" }, { value: "crop", label: "Crop", title: "Show a part of the picture" }, { value: "tile", label: "Tile", title: "Repeat the picture" }]}
        className="w-full"
        data="image-fit"
      />
      {fit === "tile" && <NumField label="×" title="Tile scale" value={Math.round((o.scale ?? 1) * 100)} min={1} max={1000} suffix="%" onCommit={(v) => commit({ ...o, scale: v / 100 })} data="image-scale" />}
      <div className="text-[11px] leading-snug text-faint">Copied into design/assets so the design file stays portable.</div>
    </div>
  );
}

// ---------- compact fields ----------

/** The label of a colour string: its hex, or the name of its style / variable. */
export function colorLabel(doc: Doc, c: string | undefined): { text: string; chip?: "style" | "variable" } {
  if (!c) return { text: "" };
  if (c.startsWith("@")) return { text: doc.styles.colors?.find((s) => s.id === c.slice(1))?.name ?? c.slice(1), chip: "style" };
  if (c.startsWith("$")) {
    for (const col of doc.variables ?? []) {
      const v = col.vars.find((x) => x.id === c.slice(1));
      if (v) return { text: v.name, chip: "variable" };
    }
    return { text: c.slice(1), chip: "variable" };
  }
  return { text: c.replace(/^#/, "").toUpperCase() };
}

/** A swatch that opens the paint picker (to the left of the inspector). */
export function PaintSwatch({ doc, paint, onChange, cwd, types, title = "Edit the paint", at }: { doc: Doc; paint: Paint; onChange: (p: Paint) => void; cwd: string; types?: PaintType[]; title?: string; at?: string | null }) {
  const o = paintObj(paint);
  return (
    <PopButton
      width={252}
      side="left"
      title={title}
      data="paint"
      triggerClassName="block rounded-[5px] outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
      trigger={
        <Swatch bg={paintCss(doc, paint, at)} size={22} round={5}>
          {o.type === "image" && <IImage size={12} className="absolute inset-0 m-auto text-white mix-blend-difference" />}
        </Swatch>
      }
    >
      {() => <PaintPicker doc={doc} paint={paint} onChange={onChange} cwd={cwd} types={types} />}
    </PopButton>
  );
}

/**
 * A colour string as a row: swatch (opens the picker), hex or the @style / $variable chip, and optionally an opacity
 * field. `value` undefined = mixed, null = none.
 */
export function ColorField({ doc, value, onCommit, allowNone = true, data, opacity = false, className }: { doc: Doc; value: string | null | undefined; onCommit: (v: string | null) => void; allowNone?: boolean; allowStyles?: boolean; data?: string; opacity?: boolean; className?: string }) {
  const resolved = value ? (colorAt(doc, null, value) ?? null) : null;
  const lab = colorLabel(doc, value ?? undefined);
  const alpha = resolved ? Math.round((parseColor(resolved)?.a ?? 1) * 100) : 100;
  return (
    <div className={cx("flex items-center gap-1.5", className)} data-design-color={data}>
      <PopButton
        width={252}
        side="left"
        title="Pick a colour"
        data="color"
        triggerClassName="block rounded-[5px] outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
        trigger={<Swatch bg={value ? css(doc, value) : null} size={22} round={5}>{value === null && <span className="absolute left-0 top-1/2 h-px w-full -rotate-45 bg-[var(--error)]" />}</Swatch>}
      >
        {() => <ColorBody doc={doc} value={value} onCommit={(c) => onCommit(c)} />}
      </PopButton>
      <div className="min-w-0 flex-1">
        {lab.chip ? (
          <button type="button" className="flex h-7 w-full items-center rounded-[6px] px-1 hover:bg-hover" title="Detach: use the colour itself" onClick={() => resolved && onCommit(resolved)}>
            <RefChip kind={lab.chip} name={lab.text} />
          </button>
        ) : (
          <TextField
            value={value === undefined ? undefined : (value ?? "")}
            placeholder={value === null ? "None" : "RRGGBB"}
            mono
            data={data}
            className="!bg-transparent px-1 hover:!bg-hover"
            onCommit={(t) => {
              const s = t.trim();
              if (!s) return allowNone ? onCommit(null) : undefined;
              const style = (doc.styles.colors ?? []).find((x) => x.name.toLowerCase() === s.toLowerCase());
              if (style) return onCommit(`@${style.id}`);
              const h = normalizeHex(s);
              if (h) onCommit(h);
              else useStore.getState().toast(`"${s}" isn't a colour: use #RGB, #RRGGBB or #RRGGBBAA.`, "error");
            }}
          />
        )}
      </div>
      {opacity && resolved && (
        <NumField value={alpha} min={0} max={100} suffix="%" onCommit={(v) => onCommit(value && !value.startsWith("@") && !value.startsWith("$") ? withAlpha(value, v / 100) : withAlpha(resolved, v / 100))} className="w-[58px] shrink-0" title="Opacity" data={data ? `${data}-opacity` : undefined} />
      )}
    </div>
  );
}

