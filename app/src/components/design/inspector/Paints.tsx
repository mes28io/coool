// 5 and 6. Fills and strokes: a list of paints (drag to reorder, eye, minus, + adds a solid). A row is a swatch that opens
// the picker, the hex / @style / $variable chip, and opacity. Strokes add width, placement, dash, cap and join.

import { colorLabel, PaintSwatch, tidyPaint } from "../ColorPicker";
import { paintObj } from "../../../lib/design/doc";
import { dashKind, dashPreset, reorder, uniqueId } from "../../../lib/design/inspectorRules";
import type { Paint, PaintObj, Stroke, StrokeAlign } from "../../../lib/design/types";
import { normalizeHex, parseColor } from "../../../lib/design/color";
import { AddButton, IconMenu, MenuRow, MinusButton, Menu, NumField, RefChip, Section, TextField } from "../ui";
import { IMore } from "../../icons";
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
      <div className="flex items-center gap-1">
        {grip}
        <div className="flex h-[32px] min-w-0 flex-1 items-center gap-1.5 rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] pl-[5px]">
          <PaintSwatch doc={doc} paint={paint} cwd={c.cwd} onChange={onChange} />
          <div className="min-w-0 flex-1">
            {o.type === "solid" && !lab.chip ? (
              <TextField
                value={(o.color ?? "").replace(/^#/, "").toUpperCase()}
                mono
                className="!h-[30px] !bg-transparent !px-1 !ring-0 tnum"
                data={`${what}-hex`}
                title="A colour like #2F6BFF, or a colour style's name"
                onCommit={(t) => {
                  const s = t.trim();
                  const style = (doc.styles.colors ?? []).find((x) => x.name.toLowerCase() === s.toLowerCase());
                  if (style) return set({ color: `@${style.id}` });
                  const h = normalizeHex(s.startsWith("#") ? s : `#${s}`);
                  if (h) set({ color: h });
                  else useStore.getState().toast(`"${s}" isn't a colour: use #RGB, #RRGGBB or #RRGGBBAA.`, "error");
                }}
              />
            ) : (
              <button type="button" className="flex h-[30px] w-full min-w-0 items-center rounded-[6px] px-1 text-left text-[12px]" title={lab.chip ? "Detach: use the colour itself" : "Edit"} onClick={() => lab.chip && o.color && onChange(tidyPaint({ ...o, color: colorLabelResolved(c, o.color) }))}>
                {lab.chip ? <RefChip kind={lab.chip} name={lab.text} /> : <span className="truncate text-fg">{lab.text}</span>}
              </button>
            )}
          </div>
          <span className="h-[18px] w-px shrink-0 bg-[var(--panel)]" aria-hidden />
          <NumField value={Math.round((o.opacity ?? 1) * 100)} min={0} max={100} suffix="%" className="w-[58px] shrink-0 [&_input]:!bg-transparent" title="Opacity of this paint" onCommit={(v) => set({ opacity: v === 100 ? undefined : v / 100 })} data={`${what}-opacity`} />
        </div>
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
  // "Create colour style" from the top fill when it is a plain colour (not already a style or a variable).
  const topIdx = list.length - 1;
  const top = !mixed && topIdx >= 0 ? paintObj(list[topIdx]) : null;
  const solid = top && top.type === "solid" && top.color && top.color.startsWith("#") ? top : null;
  const createStyle = () => {
    if (!solid?.color) return;
    const styles = c.doc.styles.colors ?? [];
    const u = uniqueId("colour", styles.map((x) => x.id));
    void c.send(
      [
        { op: "style", kind: "color", id: u.id, name: `Colour ${u.n}`, value: solid.color },
        { op: "update", ids: c.ids, fills: list.map((p, k) => (k === topIdx ? tidyPaint({ ...solid, color: `@${u.id}` }) : p)) },
      ],
      `Create colour style Colour ${u.n}`,
    );
  };
  // Fills are listed bottom to top in the file; the inspector shows the top one first.
  return (
    <Section
      title={isText ? "Text colour" : "Fill"}
      data="fill"
      action={
        <>
          {solid && (
            <IconMenu title="More fill options" icon={<IMore size={16} />} data="fill-more">
              {(close) => (
                <div className="p-1">
                  <MenuRow onClick={() => (close(), createStyle())} data="create-color-style">Create colour style</MenuRow>
                </div>
              )}
            </IconMenu>
          )}
          <AddButton title={isText ? "Add a colour" : "Add a fill"} onClick={() => write([...list, "#D9D9D9"], "fill")} data="fill-add" />
        </>
      }
    >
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
    <Section title={line ? "Line" : "Stroke"} data="stroke" action={<AddButton title="Add a stroke" onClick={() => write([...list, { color: "#000000", width: 1, align: "inside" } as Stroke], "stroke")} data="stroke-add" />}>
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
                <div className="flex items-center gap-1">
                  <div className="grid min-w-0 flex-1 grid-cols-2 gap-2">
                    <NumField label={<WeightGlyph />} title="Stroke width" value={s.width} min={0} step={0.5} onCommit={(v) => edit(i, { width: v })} data="stroke-w" />
                    <Menu<StrokeAlign>
                      value={s.align ?? "inside"}
                      groups={[{ items: [{ value: "inside", label: "Inside" }, { value: "center", label: "Centre" }, { value: "outside", label: "Outside" }] }]}
                      onChange={(v) => edit(i, { align: v })}
                      title="Where the stroke sits on the edge"
                      data="stroke-align"
                    />
                  </div>
                  <IconMenu title="Dashes, ends and corners" icon={<IMore size={16} />} active={kind !== "solid"} data="stroke-more" width={200}>
                    {(close) => (
                      <div className="p-1" role="menu" data-design-stroke-menu>
                        {(["solid", "dashed", "dotted", "custom"] as const).map((k) => (
                          <MenuRow key={k} checked={kind === k} onClick={() => (close(), edit(i, { dash: dashPreset(k, s.width) }))} data={`dash-${k}`}>
                            {{ solid: "Solid", dashed: "Dashed", dotted: "Dotted", custom: "Custom dashes" }[k]}
                          </MenuRow>
                        ))}
                        <div className="my-1 h-px bg-hairline" />
                        <div className="px-2 pb-0.5 pt-1 text-[10.5px] font-medium text-faint">Line ends</div>
                        {(["butt", "round", "square"] as const).map((k) => (
                          <MenuRow key={k} checked={(s.cap ?? "butt") === k} onClick={() => (close(), edit(i, { cap: k }))} data={`cap-${k}`}>
                            {{ butt: "Flat", round: "Round", square: "Square" }[k]}
                          </MenuRow>
                        ))}
                        <div className="my-1 h-px bg-hairline" />
                        <div className="px-2 pb-0.5 pt-1 text-[10.5px] font-medium text-faint">Corners</div>
                        {(["miter", "round", "bevel"] as const).map((k) => (
                          <MenuRow key={k} checked={(s.join ?? "miter") === k} onClick={() => (close(), edit(i, { join: k }))} data={`join-${k}`}>
                            {{ miter: "Sharp", round: "Round", bevel: "Bevel" }[k]}
                          </MenuRow>
                        ))}
                      </div>
                    )}
                  </IconMenu>
                </div>
                {kind !== "solid" && (
                  <div className="grid grid-cols-2 gap-2 pr-[30px]" data-design-dash>
                    <NumField label="D" title="Dash length" value={s.dash?.[0]} min={0} onCommit={(v) => edit(i, { dash: [v, s.dash?.[1] ?? v] })} data="dash" />
                    <NumField label="G" title="Gap between dashes" value={s.dash?.[1] ?? s.dash?.[0]} min={0} onCommit={(v) => edit(i, { dash: [s.dash?.[0] ?? v, v] })} data="gap" />
                  </div>
                )}
              </div>
            );
          })}
    </Section>
  );
}


const WeightGlyph = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeLinecap="round" aria-hidden>
    <path d="M2.75 3.75h10.5" strokeWidth="1" />
    <path d="M2.75 7.75h10.5" strokeWidth="1.5" />
    <path d="M2.75 12h10.5" strokeWidth="2.5" />
  </svg>
);
