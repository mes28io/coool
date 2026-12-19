// 3. Layout grids: a list (columns / rows / grid) and the grid style picker.

import { gridsOf } from "../../../lib/design/doc";
import { reorder, uniqueId } from "../../../lib/design/inspectorRules";
import type { Grid } from "../../../lib/design/types";
import { ColorField } from "../ColorPicker";
import { AddButton, IconMenu, MenuRow, MinusButton, NumField, Section, Select } from "../ui";
import { IMore } from "../../icons";
import { EyeButton, Grip, listOf, MixedList, rowDrop, useReorder, type Ctx } from "./shared";

const DEFAULT: Grid = { type: "columns", count: 5, gutter: 16, margin: 16, align: "stretch", color: "#FF2D2D1A" };

export function GridsSection({ c }: { c: Ctx }) {
  const { doc } = c;
  const { list, mixed } = listOf(c, (n) => gridsOf(doc, n));
  const style = c.nodes.every((n) => n.gridStyle === c.nodes[0].gridStyle) ? c.nodes[0].gridStyle : undefined;
  const styles = doc.styles.grids ?? [];
  // Editing a grid takes it off its style: the layer keeps its own copy.
  const write = (next: Grid[], what: string) => c.set({ grids: next.length ? next : null, gridStyle: null }, what);
  const edit = (i: number, p: Partial<Grid>) => write(list.map((g, k) => (k === i ? { ...g, ...p } : g)), "layout grid");
  const rp = useReorder(list.length, (from, to) => write(reorder(list, from, to), "grid order"));
  const createStyle = () => {
    const u = uniqueId("grid", styles.map((s) => s.id));
    void c.send([{ op: "style", kind: "grid", id: u.id, name: `Grid ${u.n}`, grids: list }, { op: "update", ids: c.ids, gridStyle: u.id, grids: null }], `Create grid style Grid ${u.n}`);
  };
  return (
    <Section
      title="Layout grid"
      data="grids"
      action={
        <>
          {list.length > 0 && !mixed && (
            <IconMenu title="More grid options" icon={<IMore size={16} />} data="grids-more">
              {(close) => (
                <div className="p-1">
                  <MenuRow onClick={() => (close(), createStyle())} data="create-grid-style">Create grid style</MenuRow>
                </div>
              )}
            </IconMenu>
          )}
          <AddButton title="Add a layout grid" onClick={() => write([...list, DEFAULT], "layout grid")} data="grid-add" />
        </>
      }
    >
      {mixed && <MixedList onUnify={() => write(list, "layout grid")} />}
      {!mixed &&
        list.map((g, i) => {
          const r = rp(i);
          return (
            <div key={i} className={rowDrop(r.over)} {...r.row} data-design-grid={i}>
              <div className="flex items-center gap-1">
                <Grip show={list.length > 1} {...r.handle} />
                <Select<Grid["type"]> value={g.type} className="flex-1" options={[{ value: "columns", label: "Columns" }, { value: "rows", label: "Rows" }, { value: "grid", label: "Grid" }]} onChange={(v) => edit(i, { type: v })} data="grid-type" />
                <EyeButton visible={g.visible !== false} what="grid" onChange={(v) => edit(i, { visible: v ? undefined : false })} />
                <MinusButton title="Remove this grid" onClick={() => write(list.filter((_, k) => k !== i), "layout grid")} />
              </div>
              <div className="grid grid-cols-2 gap-2">
                {g.type !== "grid" && <NumField label="#" title="How many" value={g.count} min={1} max={64} onCommit={(v) => edit(i, { count: Math.round(v) })} data="grid-count" />}
                <NumField label="Sz" title={g.type === "grid" ? "Cell size" : "Size (when not stretched)"} value={g.size} min={1} onCommit={(v) => edit(i, { size: v })} data="grid-size" placeholder="Auto" />
                {g.type !== "grid" && <NumField label="Gt" title="Gutter between" value={g.gutter} min={0} onCommit={(v) => edit(i, { gutter: v })} data="grid-gutter" />}
                {g.type !== "grid" && <NumField label="Mg" title="Margin at the edges" value={g.margin} min={0} onCommit={(v) => edit(i, { margin: v })} data="grid-margin" />}
              </div>
              {g.type !== "grid" && (
                <Select<NonNullable<Grid["align"]>> value={g.align ?? "stretch"} options={[{ value: "stretch", label: "Stretch" }, { value: "start", label: "Start" }, { value: "center", label: "Centre" }, { value: "end", label: "End" }]} onChange={(v) => edit(i, { align: v })} title="How the tracks sit when they have a size" data="grid-align" />
              )}
              <ColorField doc={doc} value={g.color ?? "#FF2D2D1A"} allowNone={false} opacity onCommit={(v) => v && edit(i, { color: v })} data="grid-color" />
            </div>
          );
        })}
      {styles.length > 0 && (
        <div className="flex items-center gap-1.5" data-design-grid-style>
          <Select
            className="min-w-0 flex-1"
            value={mixed && !style ? undefined : (style ?? "")}
            options={[{ value: "", label: "No grid style" }, ...styles.map((s) => ({ value: s.id, label: s.name }))]}
            onChange={(v) => c.set({ gridStyle: v || null, grids: null }, "grid style")}
            title="A grid style is shared: change it once and every layer using it follows"
            data="grid-style"
          />
        </div>
      )}
    </Section>
  );
}
