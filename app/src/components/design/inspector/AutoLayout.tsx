// 2. Auto-layout (direction, wrap, gaps, padding, the 3×3 alignment matrix, space between, sizing of the layer and of its
// children, "ignore auto-layout" for a child) and constraints for layers whose parent has no auto-layout.

import { useState } from "react";
import { layoutToMatrix, matrixToLayout, paddingUniform } from "../../../lib/design/inspectorRules";
import { isFramelike } from "../../../lib/design/doc";
import { shared } from "../../../lib/design/panelRules";
import type { Layout, SizeMode } from "../../../lib/design/types";
import { cx } from "../../primitives";
import { AddButton, FieldRow, Help, MiniButton, MinusButton, NumField, Section, SegRow, Select, Switch } from "../ui";
import { every, val, type Ctx } from "./shared";

const DEFAULT: Layout = { dir: "column", gap: 8, padding: [16, 16, 16, 16], align: "start", justify: "start" };

const Down = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M8 3v10M4.5 9.5L8 13l3.5-3.5" />
  </svg>
);
const Right = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M3 8h10M9.5 4.5L13 8l-3.5 3.5" />
  </svg>
);
const Wrap = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <path d="M3 4.5h8a2.5 2.5 0 010 5H4.5M6.5 7.5l-2 2 2 2" />
  </svg>
);

export function AutoLayoutSection({ c }: { c: Ctx }) {
  const { nodes, set } = c;
  const frame = every(c, (n) => isFramelike(n) && !n.master);
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  if (!frame && !parentLayout) return null;
  const has = frame && every(c, (n) => !!n.layout);
  const some = frame && nodes.some((n) => !!n.layout);
  const lays = nodes.filter((n) => n.layout).map((n) => n.layout!);
  const lay = <T,>(f: (l: Layout) => T): T | undefined => {
    const s = shared(lays.map(f));
    return s.mixed ? undefined : s.value;
  };
  const base = lays[0] ?? DEFAULT;
  const dir = lay((l) => l.dir);
  const setLayout = (p: Partial<Layout> | Record<string, unknown>, what: string) => set({ layout: p }, what);
  const children = nodes.flatMap((n) => (n.layout ? (n.children ?? []) : [])).filter((id) => c.doc.nodes[id] && !c.doc.nodes[id].absolute);
  const childSizing = (axis: "w" | "h"): SizeMode | undefined => {
    const s = shared(children.map((id) => c.doc.nodes[id].sizing?.[axis] ?? "fixed"));
    return children.length && !s.mixed ? (s.value as SizeMode) : undefined;
  };
  const setChildren = (axis: "w" | "h", v: SizeMode) => void c.send([{ op: "update", ids: children, sizing: { [axis]: v } }], `Set children's ${axis === "w" ? "width" : "height"} to ${v}`);
  const sizeOpts = (fill: boolean) => [{ value: "fixed" as SizeMode, label: "Fixed" }, { value: "hug" as SizeMode, label: "Hug contents" }, ...(fill ? [{ value: "fill" as SizeMode, label: "Fill container" }] : [])];
  return (
    <Section
      title="Auto layout"
      data="layout"
      count={undefined}
      action={
        frame &&
        (has ? (
          <MinusButton title="Remove auto-layout (layers keep where they are)" onClick={() => set({ layout: null }, "auto-layout")} data="layout-remove" />
        ) : (
          <AddButton title="Add auto-layout: stacks the children and spaces them evenly (Shift A)" onClick={() => set({ layout: { dir: "column", gap: 8, padding: [16, 16, 16, 16] } }, "auto-layout")} data="layout-add" />
        ))
      }
    >
      {frame && !some && <Help>Stacks the children in a row or a column with even gaps and padding.</Help>}
      {some && (
        <>
          <div className="flex items-center gap-1.5">
            <SegRow
              value={dir}
              className="flex-1"
              data="layout-dir"
              options={[{ value: "column", label: <Down />, title: "Stack downward" }, { value: "row", label: <Right />, title: "Stack sideways" }]}
              onChange={(v) => setLayout({ dir: v }, "auto-layout direction")}
            />
            <MiniButton title={lay((l) => !!l.wrap) ? "Don't wrap" : "Wrap children onto new lines when they don't fit"} active={!!lay((l) => !!l.wrap)} onClick={() => setLayout({ wrap: lay((l) => !!l.wrap) ? null : true }, "wrapping")} data="layout-wrap">
              <Wrap />
            </MiniButton>
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <NumField label="↔" title="Gap between children" value={lay((l) => l.gap)} min={0} onCommit={(v) => setLayout({ gap: v }, "gap")} data="gap" />
            {lay((l) => !!l.wrap) ? (
              <NumField label="↕" title="Gap between lines" value={lay((l) => l.crossGap ?? l.gap)} min={0} onCommit={(v) => setLayout({ crossGap: v }, "line gap")} data="cross-gap" />
            ) : (
              <span />
            )}
          </div>
          <Padding c={c} layout={base} uniform={lays.every((l) => paddingUniform(l.padding) && l.padding[0] === base.padding[0])} />
          <div className="flex gap-2">
            <Matrix dir={base.dir} align={lay((l) => l.align)} justify={lay((l) => l.justify)} onPick={(col, row) => setLayout(matrixToLayout(base.dir, col, row, lay((l) => l.justify) === "between" ? "between" : "start"), "alignment")} />
            <div className="flex min-w-0 flex-1 flex-col gap-1.5">
              <label className="flex h-7 items-center justify-between gap-2 text-[11.5px] text-dim">
                Space between
                <Switch checked={lay((l) => l.justify) === "between"} onChange={(on) => setLayout({ justify: on ? "between" : "start" }, "distribution")} data="between" title="Spread the children to the edges with equal gaps" />
              </label>
              <label className="flex h-7 items-center justify-between gap-2 text-[11.5px] text-dim">
                Stretch across
                <Switch checked={lay((l) => l.align) === "stretch"} onChange={(on) => setLayout({ align: on ? "stretch" : "start" }, "alignment")} data="stretch" title="Make children fill the cross axis" />
              </label>
            </div>
          </div>
        </>
      )}
      {(some || parentLayout) && (
        <div className="flex flex-col gap-1.5 border-t border-hairline pt-2" data-design-sizing>
          <div className="text-[11px] text-faint">This layer</div>
          <div className="grid grid-cols-2 gap-1.5">
            <Select value={val(c, (n) => n.sizing?.w ?? "fixed")} options={sizeOpts(parentLayout)} onChange={(v) => set({ sizing: { w: v } }, "width mode")} title="Width: fixed, hug the content, or fill the container" data="sizing-w" />
            <Select value={val(c, (n) => n.sizing?.h ?? "fixed")} options={sizeOpts(parentLayout)} onChange={(v) => set({ sizing: { h: v } }, "height mode")} title="Height: fixed, hug the content, or fill the container" data="sizing-h" />
          </div>
          <div className="grid grid-cols-2 gap-1.5 text-[11px] text-faint"><span>Width</span><span>Height</span></div>
        </div>
      )}
      {some && children.length > 0 && (
        <div className="flex flex-col gap-1.5" data-design-children-sizing>
          <div className="text-[11px] text-faint">All children</div>
          <div className="grid grid-cols-2 gap-1.5">
            <Select value={childSizing("w")} options={sizeOpts(true)} onChange={(v) => setChildren("w", v)} title="Width of every child" data="children-w" />
            <Select value={childSizing("h")} options={sizeOpts(true)} onChange={(v) => setChildren("h", v)} title="Height of every child" data="children-h" />
          </div>
        </div>
      )}
      {parentLayout && (
        <FieldRow label="Absolute" title="Ignore the parent's auto-layout and place this layer by hand">
          <Switch checked={every(c, (n) => !!n.absolute)} onChange={(on) => set({ absolute: on ? true : null }, "layout")} data="absolute" title="Ignore auto-layout" />
          <span className="text-[11px] text-faint">Ignore auto-layout</span>
        </FieldRow>
      )}
    </Section>
  );
}

function Padding({ c, layout, uniform }: { c: Ctx; layout: Layout; uniform: boolean }) {
  const [open, setOpen] = useState(!paddingUniform(layout.padding));
  const pad = (i: number, v: number) => {
    const p = [...layout.padding] as Layout["padding"];
    p[i] = v;
    c.set({ layout: { padding: p } }, "padding");
  };
  return (
    <div className="flex flex-col gap-1.5" data-design-padding>
      <div className="flex items-center gap-1.5">
        {open ? (
          <div className="grid min-w-0 flex-1 grid-cols-2 gap-1.5">
            {(["T", "R", "B", "L"] as const).map((l, i) => (
              <NumField key={l} label={l} title={`Padding ${["top", "right", "bottom", "left"][i]}`} value={layout.padding[i]} min={0} onCommit={(v) => pad(i, v)} data={`pad-${l.toLowerCase()}`} />
            ))}
          </div>
        ) : (
          <NumField label="▢" title="Padding on every side" value={uniform ? layout.padding[0] : undefined} min={0} className="flex-1" onCommit={(v) => c.set({ layout: { padding: [v, v, v, v] } }, "padding")} data="pad" />
        )}
        <MiniButton title={open ? "One padding for every side" : "Set each side on its own"} active={open} onClick={() => setOpen((o) => !o)} data="pad-expand" className="self-start">
          <svg width="13" height="13" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" aria-hidden>
            <rect x="2.5" y="2.5" width="11" height="11" rx="2" strokeDasharray={open ? "0" : "2 2"} />
          </svg>
        </MiniButton>
      </div>
    </div>
  );
}

/** The 3×3 alignment matrix: a cell is where the children sit in the frame. */
function Matrix({ dir, align, justify, onPick }: { dir: "row" | "column"; align: string | undefined; justify: string | undefined; onPick: (col: number, row: number) => void }) {
  const cur = align && justify && align !== "stretch" ? layoutToMatrix(dir, align, justify === "between" ? "start" : justify) : null;
  return (
    <div role="group" aria-label="Alignment" data-design-matrix className="grid size-[64px] shrink-0 grid-cols-3 grid-rows-3 rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] p-1">
      {[0, 1, 2].flatMap((row) =>
        [0, 1, 2].map((col) => {
          const on = cur?.col === col && cur?.row === row;
          const names = ["top", "middle", "bottom"], cols = ["left", "centre", "right"];
          return (
            <button key={`${col}${row}`} type="button" title={`Align ${names[row]} ${cols[col]}`} aria-pressed={on} onClick={() => onPick(col, row)} className="group/cell flex items-center justify-center rounded-[5px] outline-none hover:bg-hover focus-visible:ring-1 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]">
              {on ? (
                <span className={cx("block rounded-full bg-fg", dir === "row" ? "h-[10px] w-[5px]" : "h-[5px] w-[10px]")} />
              ) : (
                <span className="block size-[3px] rounded-full bg-[color-mix(in_oklab,var(--text)_30%,transparent)] group-hover/cell:bg-dim" />
              )}
            </button>
          );
        }),
      )}
    </div>
  );
}

export function ConstraintsSection({ c }: { c: Ctx }) {
  const hasParent = every(c, (n) => !!c.doc.nodes[n.parent]);
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  if (!hasParent || parentLayout) return null;
  return (
    <Section title="Constraints" data="constraints">
      <div className="grid grid-cols-2 gap-1.5">
        <Select
          value={val(c, (n) => n.constraints?.h ?? "left")}
          options={[{ value: "left", label: "Left" }, { value: "right", label: "Right" }, { value: "center", label: "Centre" }, { value: "stretch", label: "Left and right" }, { value: "scale", label: "Scale" }]}
          onChange={(v) => c.set({ constraints: { h: v } }, "constraints")}
          title="How it follows its frame's width"
          data="constraint-h"
        />
        <Select
          value={val(c, (n) => n.constraints?.v ?? "top")}
          options={[{ value: "top", label: "Top" }, { value: "bottom", label: "Bottom" }, { value: "center", label: "Centre" }, { value: "stretch", label: "Top and bottom" }, { value: "scale", label: "Scale" }]}
          onChange={(v) => c.set({ constraints: { v } }, "constraints")}
          title="How it follows its frame's height"
          data="constraint-v"
        />
      </div>
      <Help>How it moves when its frame is resized.</Help>
    </Section>
  );
}
