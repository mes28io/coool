// 7 and 8. Effects (drop shadow, inner shadow, layer blur, background blur; an effect style picker and "Create style")
// and corners (radius with an expand to four corners, and smoothing 0..100%, 0.6 being the iOS curve).

import { useState } from "react";
import { effectsOf } from "../../../lib/design/doc";
import { reorder, uniqueId } from "../../../lib/design/inspectorRules";
import type { Effect, EffectType } from "../../../lib/design/types";
import { cx } from "../../primitives";
import { ColorField } from "../ColorPicker";
import { AddButton, MiniButton, MinusButton, NumField, Section, Select } from "../ui";
import { EyeButton, Grip, listOf, MixedList, rowDrop, useReorder, val, type Ctx } from "./shared";

const TYPES: { value: EffectType; label: string }[] = [
  { value: "drop-shadow", label: "Drop shadow" },
  { value: "inner-shadow", label: "Inner shadow" },
  { value: "layer-blur", label: "Layer blur" },
  { value: "background-blur", label: "Background blur" },
];
const isBlur = (t: EffectType) => t === "layer-blur" || t === "background-blur";

export function EffectsSection({ c }: { c: Ctx }) {
  const { doc } = c;
  const { list, mixed } = listOf(c, (n) => effectsOf(doc, n));
  const style = c.nodes.every((n) => n.effectStyle === c.nodes[0].effectStyle) ? c.nodes[0].effectStyle : undefined;
  const styles = doc.styles.effects ?? [];
  // Editing an effect takes it off its style: the layer keeps its own copy.
  const write = (next: Effect[], what: string) => c.set({ effects: next.length ? next : null, effectStyle: null }, what);
  const edit = (i: number, p: Partial<Effect>) => write(list.map((e, k) => (k === i ? { ...e, ...p } : e)), "effect");
  const rp = useReorder(list.length, (from, to) => write(reorder(list, from, to), "effect order"));
  const createStyle = () => {
    const u = uniqueId("effect", styles.map((s) => s.id));
    void c.send([{ op: "style", kind: "effect", id: u.id, name: `Effect ${u.n}`, effects: list }, { op: "update", ids: c.ids, effectStyle: u.id, effects: null }], `Create effect style Effect ${u.n}`);
  };
  return (
    <Section title="Effects" data="effects" count={list.length} action={<AddButton title="Add an effect (a drop shadow)" onClick={() => write([...list, { type: "drop-shadow", x: 0, y: 4, blur: 12, spread: 0, color: "#00000040" }], "effect")} data="effect-add" />}>
      {mixed && <MixedList onUnify={() => write(list, "effect")} />}
      {!mixed &&
        list.map((e, i) => {
          const r = rp(i);
          return (
            <div key={i} className={rowDrop(r.over)} {...r.row} data-design-effect={i}>
              <div className="flex items-center gap-1">
                <Grip show={list.length > 1} {...r.handle} />
                <Select<EffectType> value={e.type} className="min-w-0 flex-1" options={TYPES} onChange={(v) => edit(i, isBlur(v) ? { type: v, x: undefined, y: undefined, spread: undefined, color: undefined } : { type: v, x: e.x ?? 0, y: e.y ?? 4, color: e.color ?? "#00000040" })} data="effect-type" />
                <EyeButton visible={e.visible !== false} what="effect" onChange={(v) => edit(i, { visible: v ? undefined : false })} />
                <MinusButton title="Remove this effect" onClick={() => write(list.filter((_, k) => k !== i), "effect")} />
              </div>
              {isBlur(e.type) ? (
                <NumField label="Blur" title="Blur radius" value={e.blur ?? 0} min={0} onCommit={(v) => edit(i, { blur: v })} data="effect-blur" className="[&_input]:pl-[34px]" />
              ) : (
                <>
                  <div className="grid grid-cols-2 gap-1.5">
                    <NumField label="X" value={e.x ?? 0} onCommit={(v) => edit(i, { x: v })} data="effect-x" />
                    <NumField label="Y" value={e.y ?? 0} onCommit={(v) => edit(i, { y: v })} data="effect-y" />
                    <NumField label="B" title="Blur" value={e.blur ?? 0} min={0} onCommit={(v) => edit(i, { blur: v })} data="effect-blur" />
                    <NumField label="S" title="Spread" value={e.spread ?? 0} onCommit={(v) => edit(i, { spread: v })} data="effect-spread" />
                  </div>
                  <ColorField doc={doc} value={e.color ?? "#00000040"} allowNone={false} opacity onCommit={(v) => v && edit(i, { color: v })} data="effect-color" />
                </>
              )}
            </div>
          );
        })}
      {(styles.length > 0 || list.length > 0) && (
        <div className="flex items-center gap-1.5" data-design-effect-style>
          <Select
            className="min-w-0 flex-1"
            value={mixed && !style ? undefined : (style ?? "")}
            options={[{ value: "", label: styles.length ? "No effect style" : "No effect styles yet" }, ...styles.map((s) => ({ value: s.id, label: s.name }))]}
            onChange={(v) => c.set({ effectStyle: v || null, effects: null }, "effect style")}
            title="An effect style is shared: change it once and every layer using it follows"
            data="effect-style"
          />
          {list.length > 0 && !mixed && (
            <button type="button" onClick={createStyle} className="h-7 shrink-0 rounded-[6px] px-2 text-[11.5px] font-medium text-dim hover:bg-hover hover:text-fg" title="Save these effects as a style" data-design-create-effect-style>
              Create style
            </button>
          )}
        </div>
      )}
    </Section>
  );
}

export function CornersSection({ c }: { c: Ctx }) {
  const arr = c.nodes.every((n) => Array.isArray(n.radius));
  const cur = c.nodes[0].radius;
  const one = (n: { radius?: number | number[] }) => (Array.isArray(n.radius) ? n.radius : (n.radius ?? 0));
  const r = val(c, one);
  const four = (n: number): [number, number, number, number] => [n, n, n, n];
  const smooth = val(c, (n) => n.smoothing ?? 0);
  const [drag, setDrag] = useState<number | null>(null);
  const shown = drag ?? smooth;
  return (
    <Section
      title="Corners"
      data="radius"
      action={
        <MiniButton title={arr ? "Same radius on every corner" : "Set each corner on its own"} active={arr} onClick={() => c.set({ radius: arr ? (Array.isArray(cur) ? cur[0] : 0) : four(typeof cur === "number" ? cur : 0) }, "radius")} data="radius-expand">
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" aria-hidden>
            <path d="M3 6V4.5A1.5 1.5 0 014.5 3H6M10 3h1.5A1.5 1.5 0 0113 4.5V6M13 10v1.5a1.5 1.5 0 01-1.5 1.5H10M6 13H4.5A1.5 1.5 0 013 11.5V10" />
          </svg>
        </MiniButton>
      }
    >
      {arr && Array.isArray(cur) ? (
        <div className="grid grid-cols-2 gap-1.5">
          {(["TL", "TR", "BR", "BL"] as const).map((l, i) => (
            <NumField
              key={l}
              label={l}
              title={`Radius ${l}`}
              value={(Array.isArray(r) ? r[i] : undefined) ?? undefined}
              min={0}
              onCommit={(v) => {
                const n = [...cur] as [number, number, number, number];
                n[i] = v;
                c.set({ radius: n }, "radius");
              }}
              data={`radius-${l.toLowerCase()}`}
            />
          ))}
        </div>
      ) : (
        <NumField label="R" title="Corner radius" value={Array.isArray(r) ? undefined : (r as number | undefined)} min={0} onCommit={(v) => c.set({ radius: v === 0 ? null : v }, "radius")} data="radius" />
      )}
      <div className="flex items-center gap-2" data-design-smoothing>
        <span className="w-[68px] shrink-0 text-[11.5px] text-dim" title="Corner smoothing: 0% is a plain circle arc, 60% is the continuous curve of iOS icons">Smoothing</span>
        <input
          type="range"
          min={0}
          max={100}
          step={1}
          value={Math.round((shown ?? 0) * 100)}
          aria-label="Corner smoothing"
          onChange={(e) => setDrag(Number(e.target.value) / 100)}
          onPointerUp={(e) => {
            const v = Number((e.currentTarget as HTMLInputElement).value) / 100;
            setDrag(null);
            if (v !== smooth) c.set({ smoothing: v === 0 ? null : v }, "corner smoothing");
          }}
          onKeyUp={(e) => {
            if (!e.key.startsWith("Arrow") && e.key !== "Home" && e.key !== "End") return;
            const v = Number((e.currentTarget as HTMLInputElement).value) / 100;
            setDrag(null);
            if (v !== smooth) c.set({ smoothing: v === 0 ? null : v }, "corner smoothing");
          }}
          className="h-4 min-w-0 flex-1 accent-[var(--text)]"
        />
        <span className={cx("tnum w-[34px] shrink-0 text-right text-[11.5px]", shown === undefined ? "text-faint" : "text-fg")}>{shown === undefined ? "Mixed" : `${Math.round(shown * 100)}%`}</span>
        <button type="button" title="60%: the smoothing iOS uses for icons and cards" onClick={() => c.set({ smoothing: 0.6 }, "corner smoothing")} className={cx("h-6 shrink-0 rounded-[5px] px-1.5 text-[10.5px] font-medium hover:bg-hover", smooth === 0.6 ? "bg-press text-fg" : "text-dim")} data-design-ios="">
          iOS
        </button>
      </div>
    </Section>
  );
}
