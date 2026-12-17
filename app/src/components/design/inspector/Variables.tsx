// 11 and 12. Variable modes for a frame (a menu per collection), and Export (the layer's export list and the Export button).

import { isFramelike } from "../../../lib/design/doc";
import type { ExportSet } from "../../../lib/design/types";
import { IExport } from "../../icons";
import { Button } from "../../primitives";
import { AddButton, FieldRow, Help, MinusButton, NumField, Section, Select, TextField } from "../ui";
import { every, listOf, MixedList, type Ctx } from "./shared";

export function ModesSection({ c }: { c: Ctx }) {
  const cols = c.doc.variables ?? [];
  if (!cols.length || !every(c, (n) => isFramelike(n) && !n.master)) return null;
  return (
    <Section title="Variable modes" data="modes">
      {cols.map((col) => {
        const cur = c.nodes.every((n) => (n.modes?.[col.id] ?? "") === (c.nodes[0].modes?.[col.id] ?? "")) ? (c.nodes[0].modes?.[col.id] ?? "") : undefined;
        return (
          <FieldRow key={col.id} label={col.name} title={`Which ${col.name} mode this frame and everything inside it uses`}>
            <Select
              className="w-full"
              value={cur}
              options={[{ value: "", label: `Inherit (${col.modes[0]?.name ?? "default"})` }, ...col.modes.map((m) => ({ value: m.id, label: m.name }))]}
              onChange={(v) => c.set({ modes: { [col.id]: v || null } }, `${col.name} mode`)}
              data={`mode-${col.id}`}
            />
          </FieldRow>
        );
      })}
      <Help>Variables resolve in the mode picked here, else in the nearest parent that picks one.</Help>
    </Section>
  );
}

const FORMATS = [{ value: "png", label: "PNG" }, { value: "jpg", label: "JPG" }, { value: "svg", label: "SVG" }, { value: "pdf", label: "PDF" }] as { value: ExportSet["format"]; label: string }[];

export function ExportSection({ c }: { c: Ctx }) {
  const { list, mixed } = listOf<ExportSet>(c, (n) => n.exports ?? []);
  const write = (next: ExportSet[], what: string) => c.set({ exports: next.length ? next : null }, what);
  const edit = (i: number, p: Partial<ExportSet>) => write(list.map((e, k) => (k === i ? { ...e, ...p } : e)), "export");
  const name = c.single ? (c.single.name || "layer") : `${c.nodes.length} layers`;
  const first = list[0];
  return (
    <Section title="Export" data="export" count={list.length} action={<AddButton title="Add an export setting" onClick={() => write([...list, { format: "png", scale: list.length ? 2 : 1 }], "export")} data="export-add" />}>
      {mixed && <MixedList onUnify={() => write(list, "export")} />}
      {!mixed &&
        list.map((e, i) => (
          <div key={i} className="flex items-center gap-1.5" data-design-export={i}>
            <NumField value={e.scale} min={0.1} max={8} step={0.25} suffix="×" className="w-[62px] shrink-0" onCommit={(v) => edit(i, { scale: v })} title="Scale (0.1 to 8)" data="export-scale" />
            <TextField value={e.suffix ?? ""} placeholder="Suffix" onCommit={(t) => edit(i, { suffix: t || undefined })} className="min-w-0 flex-1" data="export-suffix" title="Added to the file name, like @2x" />
            <Select<ExportSet["format"]> value={e.format} options={FORMATS} onChange={(v) => edit(i, { format: v })} className="w-[66px] shrink-0" data="export-format" />
            <MinusButton title="Remove this export setting" onClick={() => write(list.filter((_, k) => k !== i), "export")} />
          </div>
        ))}
      <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" onClick={() => void c.actions.exportAs(first?.format === "svg" ? "svg" : "png")} disabled={c.nodes.length === 0} data-design-export-button title={`Export ${name} to the project's design folder`}>
        <IExport size={14} /> Export {name}
      </Button>
      {list.length === 0 && <Help>Without settings it exports a PNG at 2×. Add settings to export several sizes at once.</Help>}
    </Section>
  );
}
