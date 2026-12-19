// 2. Layout: size with the ratio lock, sizing modes, min / max, auto-layout (direction, wrap, the 3×3 alignment matrix,
// gaps, space between, padding), "ignore auto-layout" for a child; and constraints for layers whose parent has no
// auto-layout.

import { useState } from "react";
import { layoutToMatrix, matrixToLayout, paddingUniform } from "../../../lib/design/inspectorRules";
import { isFramelike } from "../../../lib/design/doc";
import { shared } from "../../../lib/design/panelRules";
import type { Layout, SizeMode } from "../../../lib/design/types";
import { cx } from "../../primitives";
import { AddButton, IconMenu, MenuRow, MiniButton, MinusButton, NumField, Section, SegRow, Select, Strip, SubLabel } from "../ui";
import { IDistH, IMore } from "../../icons";
import { GCorners, GFill, GFixed, GHug, GLink, GUnlink } from "../glyphs";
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

/** Layers whose ratio the person locked (this session). */
const locked = new Set<string>();
/** Layers whose min / max row the person opened from ⋯ (this session). */
const limitsShown = new Set<string>();

const SIZE_ICON = { fixed: GFixed, hug: GHug, fill: GFill } as const;
const SIZE_NAME = { fixed: "Fixed", hug: "Hug contents", fill: "Fill container" } as const;

/**
 * Layout: the size (W, the ratio lock, H), how each axis sizes (fixed / hug / fill as icons, where it applies),
 * auto-layout (a + on the section; its controls in the body once on), and behind ⋯ the min / max row, a layout grid
 * (frames) and Ignore auto-layout (children of an auto-layout).
 */
export function LayoutSection({ c }: { c: Ctx }) {
  const { nodes, set } = c;
  const frame = every(c, (n) => isFramelike(n) && !n.master);
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  const allLine = every(c, (n) => n.type === "line");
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
  const key = c.ids.join(",");
  const [, bump] = useState(0);
  const lock = c.ids.every((i) => locked.has(i));
  const toggleLock = () => {
    for (const i of c.ids) {
      if (lock) locked.delete(i);
      else locked.add(i);
    }
    bump((n) => n + 1);
  };
  const hasLimits = nodes.some((n) => n.minW !== undefined || n.maxW !== undefined || n.minH !== undefined || n.maxH !== undefined);
  const showLimits = hasLimits || c.ids.every((i) => limitsShown.has(i));
  const toggleLimits = () => {
    for (const i of c.ids) {
      if (showLimits) limitsShown.delete(i);
      else limitsShown.add(i);
    }
    if (showLimits && hasLimits) set({ minW: null, maxW: null, minH: null, maxH: null }, "size limits");
    bump((n) => n + 1);
  };
  const w = val(c, (n) => n.w), h = val(c, (n) => n.h);
  const needFixed = (axis: "w" | "h") => (nodes.some((n) => (n.sizing?.[axis] ?? "fixed") !== "fixed") ? { sizing: { [axis]: "fixed" } } : {});
  const setSize = (axis: "w" | "h", v: number) => {
    if (lock && nodes.length) {
      // Each layer keeps its own ratio: one update per layer, one undo step.
      const ops = nodes.map((n, i) => {
        const other = axis === "w" ? "h" : "w";
        const ratio = n[axis] > 0 ? n[other] / n[axis] : 1;
        return { op: "update", ids: [c.ids[i]], [axis]: v, [other]: Math.max(allLine ? 0 : 1, Math.round(v * ratio * 100) / 100), sizing: { w: "fixed", h: "fixed" } };
      });
      void c.send(ops, `Resize ${nodes.length === 1 ? (nodes[0].name || "layer") : `${nodes.length} layers`}`);
    } else set({ [axis]: v, ...needFixed(axis) }, "size");
  };
  // Sizing modes: hug needs auto-layout on the layer (or text), fill needs an auto-layout parent.
  const canHug = some || every(c, (n) => n.type === "text");
  const sizingShown = canHug || parentLayout;
  const modes = (): SizeMode[] => ["fixed", ...(canHug ? (["hug"] as const) : []), ...(parentLayout ? (["fill"] as const) : [])];
  const sizing = (axis: "w" | "h") => val(c, (n) => n.sizing?.[axis] ?? "fixed");
  const children = nodes.flatMap((n) => (n.layout ? (n.children ?? []) : [])).filter((id) => c.doc.nodes[id] && !c.doc.nodes[id].absolute);
  const grids = frame && nodes.some((n) => (n.grids?.length ?? 0) > 0 || !!n.gridStyle);
  const absolute = parentLayout && every(c, (n) => !!n.absolute);
  return (
    <Section
      title="Layout"
      data="layout"
      action={
        <>
          {frame &&
            (has ? (
              <MinusButton title="Remove auto-layout (layers keep where they are)" onClick={() => set({ layout: null }, "auto-layout")} data="layout-remove" />
            ) : (
              <AddButton title="Add auto-layout: stack the children with even gaps and padding (⇧A)" onClick={() => set({ layout: { dir: "column", gap: 8, padding: [16, 16, 16, 16] } }, "auto-layout")} data="layout-add" />
            ))}
          <IconMenu title="More layout options" icon={<IMore size={16} />} data="layout-more">
            {(close) => (
              <div className="p-1">
                <MenuRow checked={showLimits} onClick={() => (close(), toggleLimits())} data="limits">Min and max size</MenuRow>
                {frame && !grids && (
                  <MenuRow onClick={() => (close(), set({ grids: [GRID], gridStyle: null }, "layout grid"))} data="grid-add">Add a layout grid</MenuRow>
                )}
                {parentLayout && (
                  <MenuRow checked={absolute} onClick={() => (close(), set({ absolute: absolute ? null : true }, "layout"))} data="absolute">Ignore auto-layout</MenuRow>
                )}
                {some && children.length > 0 && (
                  <>
                    <div className="my-1 h-px bg-hairline" />
                    <MenuRow onClick={() => (close(), void c.send([{ op: "update", ids: children, sizing: { w: "fill" } }], "Set children's width to fill"))}>Children fill the width</MenuRow>
                    <MenuRow onClick={() => (close(), void c.send([{ op: "update", ids: children, sizing: { w: "hug" } }], "Set children's width to hug"))}>Children hug their width</MenuRow>
                  </>
                )}
              </div>
            )}
          </IconMenu>
        </>
      }
    >
      <SubLabel>Dimensions</SubLabel>
      <div className="flex items-center gap-1" key={key}>
        <NumField label="W" value={w} min={allLine ? 0 : 1} onCommit={(v) => setSize("w", v)} data="w" title="Width" className="min-w-0 flex-1" />
        <MiniButton title={lock ? "Unlock the width / height ratio" : "Lock the width / height ratio"} active={lock} onClick={toggleLock} data="lock-ratio" className="!size-[24px]">
          {lock ? <GLink size={14} /> : <GUnlink size={14} />}
        </MiniButton>
        <NumField label="H" value={h} min={allLine ? 0 : 1} onCommit={(v) => setSize("h", v)} data="h" title="Height" className="min-w-0 flex-1" />
      </div>
      {sizingShown && (
        <div className="grid grid-cols-2 gap-2" data-design-sizing>
          {(["w", "h"] as const).map((axis) => (
            <Strip
              key={axis}
              data={`sizing-${axis}`}
              items={modes().map((m) => {
                const Icon = SIZE_ICON[m];
                return { key: m, title: `${axis === "w" ? "Width" : "Height"}: ${SIZE_NAME[m]}`, icon: <Icon size={16} vertical={axis === "h"} />, active: sizing(axis) === m, onClick: () => set({ sizing: { [axis]: m } }, `${axis === "w" ? "width" : "height"} mode`), data: `sizing-${axis}-${m}` };
              })}
            />
          ))}
        </div>
      )}
      {showLimits && (
        <div className="grid grid-cols-2 gap-2" data-design-limits>
          <NumField label="↓W" title="Minimum width" value={val(c, (n) => n.minW)} min={0} placeholder="Min W" onCommit={(v) => set({ minW: v }, "minimum width")} data="minW" />
          <NumField label="↑W" title="Maximum width" value={val(c, (n) => n.maxW)} min={0} placeholder="Max W" onCommit={(v) => set({ maxW: v }, "maximum width")} data="maxW" />
          <NumField label="↓H" title="Minimum height" value={val(c, (n) => n.minH)} min={0} placeholder="Min H" onCommit={(v) => set({ minH: v }, "minimum height")} data="minH" />
          <NumField label="↑H" title="Maximum height" value={val(c, (n) => n.maxH)} min={0} placeholder="Max H" onCommit={(v) => set({ maxH: v }, "maximum height")} data="maxH" />
        </div>
      )}
      {some && (
        <>
          <SubLabel className="mt-1">Auto layout</SubLabel>
          <div className="flex items-center gap-2">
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
          <div className="flex gap-2">
            <Matrix dir={base.dir} align={lay((l) => l.align)} justify={lay((l) => l.justify)} onPick={(col, row) => setLayout(matrixToLayout(base.dir, col, row, lay((l) => l.justify) === "between" ? "between" : "start"), "alignment")} />
            <div className="flex min-w-0 flex-1 flex-col gap-2">
              <NumField label={<GapGlyph />} title={lay((l) => l.justify) === "between" ? "Gap: auto (space between)" : "Gap between children"} value={lay((l) => l.gap)} min={0} onCommit={(v) => setLayout({ gap: v, ...(lay((l) => l.justify) === "between" ? { justify: "start" } : {}) }, "gap")} data="gap" />
              {lay((l) => !!l.wrap) && <NumField label="↕" title="Gap between lines" value={lay((l) => l.crossGap ?? l.gap)} min={0} onCommit={(v) => setLayout({ crossGap: v }, "line gap")} data="cross-gap" />}
              <div className="flex items-center gap-1">
                <MiniButton title="Space between: spread the children to the edges" active={lay((l) => l.justify) === "between"} onClick={() => setLayout({ justify: lay((l) => l.justify) === "between" ? "start" : "between" }, "distribution")} data="between">
                  <IDistH size={16} />
                </MiniButton>
                <MiniButton title="Stretch the children across" active={lay((l) => l.align) === "stretch"} onClick={() => setLayout({ align: lay((l) => l.align) === "stretch" ? "start" : "stretch" }, "alignment")} data="stretch">
                  <GFill size={16} vertical={dir === "row"} />
                </MiniButton>
              </div>
            </div>
          </div>
          <Padding c={c} layout={base} uniform={lays.every((l) => paddingUniform(l.padding) && l.padding[0] === base.padding[0])} />
        </>
      )}
    </Section>
  );
}

const GRID = { type: "columns", count: 5, gutter: 16, margin: 16, align: "stretch", color: "#FF2D2D1A" } as const;

const PadGlyph = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
    <rect x="2.25" y="2.25" width="11.5" height="11.5" rx="1.5" />
    <rect x="5.75" y="5.75" width="4.5" height="4.5" rx="0.75" />
  </svg>
);

const GapGlyph = () => (
  <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.5" strokeLinecap="round" aria-hidden>
    <path d="M2.75 2.25v11.5M13.25 2.25v11.5M6.25 8h3.5" />
  </svg>
);

function Padding({ c, layout, uniform }: { c: Ctx; layout: Layout; uniform: boolean }) {
  const [open, setOpen] = useState(!paddingUniform(layout.padding));
  const pad = (i: number, v: number) => {
    const p = [...layout.padding] as Layout["padding"];
    p[i] = v;
    c.set({ layout: { padding: p } }, "padding");
  };
  return (
    <div className="flex flex-col gap-2" data-design-padding>
      <div className="flex items-center gap-1">
        {open ? (
          <div className="grid min-w-0 flex-1 grid-cols-2 gap-2">
            {(["T", "R", "B", "L"] as const).map((l, i) => (
              <NumField key={l} label={l} title={`Padding ${["top", "right", "bottom", "left"][i]}`} value={layout.padding[i]} min={0} onCommit={(v) => pad(i, v)} data={`pad-${l.toLowerCase()}`} />
            ))}
          </div>
        ) : (
          <NumField label={<PadGlyph />} title="Padding on every side" value={uniform ? layout.padding[0] : undefined} min={0} className="flex-1" onCommit={(v) => c.set({ layout: { padding: [v, v, v, v] } }, "padding")} data="pad" />
        )}
        <MiniButton title={open ? "One padding for every side" : "Set each side on its own"} active={open} onClick={() => setOpen((o) => !o)} data="pad-expand" className="self-start">
          <GCorners size={16} />
        </MiniButton>
      </div>
    </div>
  );
}

/** The 3×3 alignment matrix: a cell is where the children sit in the frame. */
function Matrix({ dir, align, justify, onPick }: { dir: "row" | "column"; align: string | undefined; justify: string | undefined; onPick: (col: number, row: number) => void }) {
  const cur = align && justify && align !== "stretch" ? layoutToMatrix(dir, align, justify === "between" ? "start" : justify) : null;
  return (
    <div role="group" aria-label="Alignment" data-design-matrix className="grid size-[68px] shrink-0 grid-cols-3 grid-rows-3 rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] p-1">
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
    <Section title="Constraints" data="constraints" hint="How it moves when its frame is resized">
      <div className="grid grid-cols-2 gap-2">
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
    </Section>
  );
}
