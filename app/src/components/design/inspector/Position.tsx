// 1. Alignment, position, size (with a lock-ratio toggle) and min / max per axis.

import { useState } from "react";
import { IAlignBottom, IAlignHCenter, IAlignLeft, IAlignRight, IAlignTop, IAlignVCenter, IDistH, IDistV } from "../../icons";
import { cx } from "../../primitives";
import { MiniButton, NumField, PopButton, Section } from "../ui";
import { normaliseAngle } from "../../../lib/design/rotate";
import { every, isMixed, val, type Ctx } from "./shared";

/** Layers whose ratio the person locked (this session). */
const locked = new Set<string>();

export function PositionSection({ c }: { c: Ctx }) {
  const { nodes, actions, set, single } = c;
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  const placed = !parentLayout || every(c, (n) => !!n.absolute);
  const allLine = every(c, (n) => n.type === "line");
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
  return (
    <Section title="Position" data="position">
      <div className="-mx-1 flex items-center justify-between" data-design-align>
        <MiniButton title={single ? "Align left in its frame" : "Align left"} onClick={() => actions.align("left")}><IAlignLeft size={14} /></MiniButton>
        <MiniButton title={single ? "Align centre horizontally in its frame" : "Align centre horizontally"} onClick={() => actions.align("hcenter")}><IAlignHCenter size={14} /></MiniButton>
        <MiniButton title={single ? "Align right in its frame" : "Align right"} onClick={() => actions.align("right")}><IAlignRight size={14} /></MiniButton>
        <span className="h-4 w-px shrink-0 bg-hairline" />
        <MiniButton title={single ? "Align top in its frame" : "Align top"} onClick={() => actions.align("top")}><IAlignTop size={14} /></MiniButton>
        <MiniButton title={single ? "Align centre vertically in its frame" : "Align centre vertically"} onClick={() => actions.align("vcenter")}><IAlignVCenter size={14} /></MiniButton>
        <MiniButton title={single ? "Align bottom in its frame" : "Align bottom"} onClick={() => actions.align("bottom")}><IAlignBottom size={14} /></MiniButton>
        <span className="h-4 w-px shrink-0 bg-hairline" />
        <MiniButton title={nodes.length < 3 ? "Space evenly across: select three or more layers" : "Space evenly across"} disabled={nodes.length < 3} onClick={() => actions.distribute("h")}><IDistH size={14} /></MiniButton>
        <MiniButton title={nodes.length < 3 ? "Space evenly down: select three or more layers" : "Space evenly down"} disabled={nodes.length < 3} onClick={() => actions.distribute("v")}><IDistV size={14} /></MiniButton>
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <NumField label="X" value={val(c, (n) => n.x)} disabled={!placed} onCommit={(v) => set({ x: v }, "position")} data="x" title={placed ? "Position in its parent" : "Auto-layout places this layer: turn on Ignore auto-layout to place it by hand"} />
        <NumField label="Y" value={val(c, (n) => n.y)} disabled={!placed} onCommit={(v) => set({ y: v }, "position")} data="y" title={placed ? "Position in its parent" : "Auto-layout places this layer: turn on Ignore auto-layout to place it by hand"} />
      </div>
      <div className="grid grid-cols-2 items-center gap-1.5" data-design-rotation>
        <NumField label={<svg width="12" height="12" viewBox="0 0 12 12" fill="none" stroke="currentColor" strokeWidth="1.3" strokeLinecap="round" strokeLinejoin="round" aria-label="Rotation"><path d="M10 6.2A4 4 0 1 1 8.3 2.8" /><path d="M8.6 1v2.1H6.5" /></svg>} suffix="°" value={val(c, (n) => n.rotation ?? 0)} step={1} onCommit={(v) => set({ rotation: normaliseAngle(v) }, "rotation")} data="rotation" title="Rotation in degrees, clockwise, about the layer's centre" />
        <button
          type="button"
          title="Rotate 90° clockwise"
          data-design-rotate90
          onClick={() => void c.send(nodes.map((n, i) => ({ op: "update", ids: [c.ids[i]], rotation: normaliseAngle((n.rotation ?? 0) + 90) })), `Rotate ${nodes.length === 1 ? (nodes[0].name || "layer") : `${nodes.length} layers`}`)}
          className="h-[28px] rounded-[6px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2 text-left text-[11.5px] text-dim transition-colors hover:bg-[color-mix(in_oklab,var(--text)_8%,transparent)] hover:text-fg"
        >
          Rotate 90°
        </button>
      </div>
      <div className="grid grid-cols-[1fr_1fr_24px] items-center gap-1.5" key={key}>
        <NumField label="W" value={w} min={allLine ? 0 : 1} onCommit={(v) => setSize("w", v)} data="w" title="Width" />
        <NumField label="H" value={h} min={allLine ? 0 : 1} onCommit={(v) => setSize("h", v)} data="h" title="Height" />
        <MiniButton title={lock ? "Unlock the width / height ratio" : "Lock the width / height ratio"} active={lock} onClick={toggleLock} data="lock-ratio">
          <svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" aria-hidden>
            {lock ? <path d="M6.5 9.5l3-3M5 8L3.6 9.4a2.1 2.1 0 003 3L8 11M11 8l1.4-1.4a2.1 2.1 0 00-3-3L8 5" /> : <path d="M6.5 9.5l3-3M5 8L3.6 9.4a2.1 2.1 0 003 3L8 11M11 8l1.4-1.4a2.1 2.1 0 00-3-3L8 5" strokeDasharray="0.1 2.6" />}
          </svg>
        </MiniButton>
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <Limits c={c} axis="W" min="minW" max="maxW" />
        <Limits c={c} axis="H" min="minH" max="maxH" />
      </div>
    </Section>
  );
}

function Limits({ c, axis, min, max }: { c: Ctx; axis: "W" | "H"; min: "minW" | "minH"; max: "maxW" | "maxH" }) {
  const lo = val(c, (n) => n[min]), hi = val(c, (n) => n[max]);
  const mixed = isMixed(c, (n) => [n[min], n[max]]);
  const summary = mixed ? "Mixed" : lo === undefined && hi === undefined ? "None" : [lo !== undefined ? `min ${lo}` : "", hi !== undefined ? `max ${hi}` : ""].filter(Boolean).join(" · ");
  const field = (key: typeof min | typeof max, label: string, value: number | undefined) => (
    <div className="flex items-center gap-1.5">
      <NumField label={label} value={value} min={0} placeholder="None" className="flex-1" data={`${key}`} onCommit={(v) => c.set({ [key]: v }, `${key.startsWith("min") ? "minimum" : "maximum"} ${axis === "W" ? "width" : "height"}`)} />
      <MiniButton title="Remove the limit" disabled={value === undefined && !mixed} onClick={() => c.set({ [key]: null }, "limit")}>
        <span className="text-[13px] leading-none">×</span>
      </MiniButton>
    </div>
  );
  return (
    <PopButton width={188} title={`Minimum and maximum ${axis === "W" ? "width" : "height"}`} data={`limits-${axis.toLowerCase()}`} trigger={<><span className="shrink-0 text-[10.5px] font-medium text-faint">{axis}</span><span className={cx("min-w-0 flex-1 truncate text-[11.5px]", summary === "None" ? "text-faint" : "text-fg")}>{summary === "None" ? "Min / Max" : summary}</span></>}>
      {() => (
        <div className="flex flex-col gap-2 p-3">
          <div className="text-[11.5px] font-medium text-dim">{axis === "W" ? "Width" : "Height"} limits</div>
          {field(min, "Min", lo)}
          {field(max, "Max", hi)}
          <div className="text-[11px] leading-snug text-faint">Auto-layout and resizing keep the size between these.</div>
        </div>
      )}
    </PopButton>
  );
}
