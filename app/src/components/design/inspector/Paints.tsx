// 5 and 6. Fills and strokes: a list of paints (drag to reorder, eye, minus, + adds a solid). A row is a swatch that opens
// the picker, the hex / @style / $variable chip, and opacity. Strokes add width, placement, dash, cap and join.

import { colorLabel, PaintSwatch, tidyPaint } from "../ColorPicker";
import { paintObj } from "../../../lib/design/doc";
import { dashKind, dashPreset, reorder } from "../../../lib/design/inspectorRules";
import type { Paint, PaintObj, Stroke, StrokeAlign } from "../../../lib/design/types";
import { normalizeHex, parseColor } from "../../../lib/design/color";
import { AddButton, MinusButton, Menu, NumField, RefChip, Section, SegRow, TextField } from "../ui";
import { EyeButton, Grip, listOf, MixedList, rowDrop, useReorder, type Ctx } from "./shared";
import { useStore } from "../../../store";

const TYPE_NAME: Record<string, string> = { linear: "Linear gradient", radial: "Radial gradient", angular: "Angular gradient", image: "Image" };

/** One paint row: grip, swatch, label, opacity, eye, minus. */
function PaintRow({ c, paint, onChange, onRemove, grip, rowProps, over, what }: { c: Ctx; paint: Paint; onChange: (p: Paint) => void; onRemove: () => void; grip: React.ReactNode; rowProps: object; over: boolean; what: string }) {
  const { doc } = c;
  const o = paintObj(paint);
  const lab = o.type === "solid" ? colorLabel(doc, o.color) : { text: o.type === "image" ? (o.src?.replace(/^.*\//, "") ?? "Image") : (TYPE_NAME[o.type] ?? o.type) };
  const set = (p: Partial<PaintObj>) => onChange(tidyPaint({ ...o, ...p }));
  return (
    <div className={rowDrop(over)} {...rowProps} data-design-paint-row={what}>
      <div className="flex items-center gap-1.5">
        {grip}
        <PaintSwatch doc={doc} paint={paint} cwd={c.cwd} onChange={onChange} />
        <div className="min-w-0 flex-1">
          {o.type === "solid" && !lab.chip ? (
            <TextField
              value={o.color ?? ""}
              mono
              className="!bg-transparent px-1 hover:!bg-hover"
              data={`${what}-hex`}
              onCommit={(t) => {
                const s = t.trim();
                const style = (doc.styles.colors ?? []).find((x) => x.name.toLowerCase() === s.toLowerCase());
                if (style) return set({ color: `@${style.id}` });
                const h = normalizeHex(s);
                if (h) set({ color: h });
                else useStore.getState().toast(`"${s}" isn't a colour: use #RGB, #RRGGBB or #RRGGBBAA.`, "error");
              }}
            />
          ) : (
            <button type="button" className="flex h-7 w-full min-w-0 items-center rounded-[6px] px-1 text-left text-[12px] hover:bg-hover" title={lab.chip ? "Detach: use the colour itself" : "Edit"} onClick={() => lab.chip && o.color && onChange(tidyPaint({ ...o, color: colorLabelResolved(c, o.color) }))}>
              {lab.chip ? <RefChip kind={lab.chip} name={lab.text} /> : <span className="truncate text-dim">{lab.text}</span>}
            </button>
          )}
        </div>
        <NumField value={Math.round((o.opacity ?? 1) * 100)} min={0} max={100} suffix="%" className="w-[58px] shrink-0" title="Opacity of this paint" onCommit={(v) => set({ opacity: v === 100 ? undefined : v / 100 })} data={`${what}-opacity`} />
        <EyeButton visible={o.visible !== false} what={what} onChange={(v) => set({ visible: v ? undefined : false })} />
        <MinusButton title={`Remove the ${what}`} onClick={onRemove} />
      </div>
    </div>
  );
}

const colorLabelResolved = (c: Ctx, ref: string) => {
  const st = ref.startsWith("@") ? c.doc.styles.colors?.find((s) => s.id === ref.slice(1))?.value : undefined;
  return st ?? (parseColor(ref) ? ref : "#000000");
};

export function FillsSection({ c }: { c: Ctx }) {
  const isText = c.nodes.every((n) => n.type === "text");
  const { list, mixed } = listOf<Paint>(c, (n) => n.fills ?? []);
  const write = (next: Paint[], what: string) => c.set({ fills: next }, what);
  const rp = useReorder(list.length, (from, to) => write(reorder(list, from, to), "fill order"));
  // Fills are listed bottom to top in the file; the inspector shows the top one first.
  return (
    <Section title={isText ? "Text colour" : "Fill"} data="fill" count={list.length} action={<AddButton title={isText ? "Add a colour" : "Add a fill"} onClick={() => write([...list, "#D9D9D9"], "fill")} data="fill-add" />}>
      {mixed && <MixedList onUnify={() => write(list, "fill")} />}
      {!mixed &&
        list.length > 0 &&
        list
          .map((p, i) => ({ p, i }))
          .reverse()
          .map(({ p, i }) => {
            const r = rp(i);
            return <PaintRow key={i} c={c} paint={p} what="fill" over={r.over} rowProps={r.row} grip={<Grip show={list.length > 1} {...r.handle} />} onChange={(n) => write(list.map((x, k) => (k === i ? n : x)), "fill")} onRemove={() => write(list.filter((_, k) => k !== i), "fill")} />;
          })}
    </Section>
  );
}

const strokePaint = (s: Stroke): Paint => tidyPaint({ ...(s as PaintObj), type: s.type ?? "solid" } as PaintObj);

export function StrokesSection({ c, line }: { c: Ctx; line: boolean }) {
  const { list, mixed } = listOf<Stroke>(c, (n) => n.strokes ?? []);
  const write = (next: Stroke[], what: string) => c.set({ strokes: next }, what);
  const rp = useReorder(list.length, (from, to) => write(reorder(list, from, to), "stroke order"));
  const edit = (i: number, p: Partial<Stroke>) => write(list.map((s, k) => (k === i ? { ...s, ...p } : s)), "stroke");
  return (
    <Section title={line ? "Line" : "Stroke"} data="stroke" count={list.length} action={<AddButton title="Add a stroke" onClick={() => write([...list, { color: "#000000", width: 1, align: "inside" } as Stroke], "stroke")} data="stroke-add" />}>
      {mixed && <MixedList onUnify={() => write(list, "stroke")} />}
      {!mixed &&
        list
          .map((s, i) => ({ s, i }))
          .reverse()
          .map(({ s, i }) => {
            const r = rp(i);
            const extras = { width: s.width, align: s.align, dash: s.dash, cap: s.cap, join: s.join };
            const kind = dashKind(s.dash, s.width);
            return (
              <div key={i} className={rowDrop(r.over)} {...r.row} data-design-stroke={i}>
                <PaintRow
                  c={c}
                  paint={strokePaint(s)}
                  what="stroke"
                  over={false}
                  rowProps={{}}
                  grip={<Grip show={list.length > 1} {...r.handle} />}
                  onChange={(p) => write(list.map((x, k) => (k === i ? ({ ...extras, ...paintObj(p) } as Stroke) : x)), "stroke")}
                  onRemove={() => write(list.filter((_, k) => k !== i), "stroke")}
                />
                <div className="grid grid-cols-2 gap-1.5">
                  <NumField label="W" title="Stroke width" value={s.width} min={0} step={0.5} onCommit={(v) => edit(i, { width: v })} data="stroke-w" />
                  <Menu<StrokeAlign>
                    value={s.align ?? "inside"}
                    groups={[{ items: [{ value: "inside", label: "Inside" }, { value: "center", label: "Centre" }, { value: "outside", label: "Outside" }] }]}
                    onChange={(v) => edit(i, { align: v })}
                    title="Where the stroke sits on the edge"
                    data="stroke-align"
                  />
                </div>
                <div className="flex items-center gap-1.5">
                  <SegRow
                    value={kind}
                    className="min-w-0 flex-1"
                    data="stroke-dash"
                    options={[{ value: "solid", label: "Solid", title: "Solid line" }, { value: "dashed", label: "Dash", title: "Dashed line" }, { value: "dotted", label: "Dot", title: "Dotted line" }, { value: "custom", label: "Custom", title: "Your own dash and gap" }]}
                    onChange={(v) => edit(i, { dash: dashPreset(v, s.width) })}
                  />
                </div>
                {kind !== "solid" && (
                  <div className="grid grid-cols-2 gap-1.5" data-design-dash>
                    <NumField label="D" title="Dash length" value={s.dash?.[0]} min={0} onCommit={(v) => edit(i, { dash: [v, s.dash?.[1] ?? v] })} data="dash" />
                    <NumField label="G" title="Gap between dashes" value={s.dash?.[1] ?? s.dash?.[0]} min={0} onCommit={(v) => edit(i, { dash: [s.dash?.[0] ?? v, v] })} data="gap" />
                  </div>
                )}
                <div className="grid grid-cols-2 gap-1.5">
                  <Menu<"butt" | "round" | "square">
                    value={s.cap ?? "butt"}
                    groups={[{ label: "Line ends", items: [{ value: "butt", label: "Flat" }, { value: "round", label: "Round" }, { value: "square", label: "Square" }] }]}
                    onChange={(v) => edit(i, { cap: v })}
                    title="The ends of lines and dashes"
                    data="stroke-cap"
                  />
                  <Menu<"miter" | "round" | "bevel">
                    value={s.join ?? "miter"}
                    groups={[{ label: "Corners", items: [{ value: "miter", label: "Sharp" }, { value: "round", label: "Round" }, { value: "bevel", label: "Bevel" }] }]}
                    onChange={(v) => edit(i, { join: v })}
                    title="Where lines meet at a corner"
                    data="stroke-join"
                  />
                </div>
              </div>
            );
          })}
    </Section>
  );
}

