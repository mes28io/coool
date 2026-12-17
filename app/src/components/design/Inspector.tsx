// The inspector (right of the canvas): the selection's fields, or the document's styles and components when nothing is
// selected. Every field commits one `update` op (Enter or blur), so each edit is one undo step; mixed values show
// "Mixed" and set every selected layer when edited.

import type { ReactNode } from "react";
import { dropShadow, fillColor, firstStroke, fontOf as fontOfNode, isFramelike, pageOf as pageOfNode } from "../../lib/design/doc";
import { namesOf, shared, stepLabel } from "../../lib/design/panelRules";
import { setUi } from "../../lib/design/store";
import type { ColorStyle, DNode, Doc, Layout, TextStyle } from "../../lib/design/types";
import { IAlignBottom, IAlignHCenter, IAlignLeft, IAlignRight, IAlignTop, IAlignVCenter, IComponent, IDistH, IDistV, IPlus, ITrash } from "../icons";
import { Button, cx } from "../primitives";
import type { Actions } from "./actions";
import { KIND_ICON } from "./Layers";
import { AddButton, ColorField, MiniButton, NumField, Section, SegRow, Select, TextField } from "./ui";

const WEIGHTS = [
  { value: "300", label: "Light" },
  { value: "400", label: "Regular" },
  { value: "500", label: "Medium" },
  { value: "600", label: "Semibold" },
  { value: "700", label: "Bold" },
  { value: "800", label: "Extra bold" },
  { value: "900", label: "Black" },
];

const num = (m: { mixed: boolean; value: number | undefined }) => (m.mixed ? undefined : m.value);

export function Inspector({ panelKey, actions, doc, selection }: { panelKey: string; actions: Actions; doc: Doc; selection: string[] }) {
  const ids = selection.filter((i) => doc.nodes[i]);
  if (!ids.length) return <DocInspector panelKey={panelKey} actions={actions} doc={doc} />;
  return <NodeInspector panelKey={panelKey} actions={actions} doc={doc} ids={ids} />;
}

function NodeInspector({ actions, doc, ids }: { panelKey: string; actions: Actions; doc: Doc; ids: string[] }) {
  const nodes = ids.map((i) => doc.nodes[i]);
  const names = namesOf(doc, ids);
  const single = nodes.length === 1 ? nodes[0] : null;
  const set = (props: Record<string, unknown>, what: string) => void actions.update(ids, props, stepLabel(`Change ${what} of`, names));
  const every = (f: (n: DNode) => boolean) => nodes.every(f);
  const allText = every((n) => n.type === "text");
  const allGroup = every((n) => n.type === "group");
  const allLine = every((n) => n.type === "line");
  const framelike = every((n) => isFramelike(n) && !n.master);
  const sh = <T,>(f: (n: DNode) => T) => shared(nodes.map(f));
  const parentLayout = every((n) => !!doc.nodes[n.parent]?.layout);
  const parentNode = every((n) => !!doc.nodes[n.parent]);
  const Icon = single ? KIND_ICON[single.type] : null;

  const x = sh((n) => n.x), y = sh((n) => n.y), w = sh((n) => n.w), h = sh((n) => n.h);

  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto" data-design-inspector-body="selection">
      <div className="flex items-center gap-2 px-3 pb-2 pt-3">
        {Icon && <Icon size={15} className="shrink-0 text-faint" />}
        {single ? (
          <TextField value={single.name ?? ""} placeholder="Name" onCommit={(t) => actions.rename(ids[0], t)} className="!bg-transparent px-1 font-medium hover:!bg-[color-mix(in_oklab,var(--text)_6%,transparent)]" data="name" />
        ) : (
          <span className="text-[12px] font-medium text-fg">{nodes.length} layers</span>
        )}
      </div>

      <Section title="Layout">
        <div className="grid grid-cols-2 gap-1.5">
          <NumField label="X" value={num(x)} onCommit={(v) => set({ x: v }, "position")} data="x" title={parentLayout ? "Auto-layout places this layer" : "Position in its parent"} />
          <NumField label="Y" value={num(y)} onCommit={(v) => set({ y: v }, "position")} data="y" />
          <NumField label="W" value={num(w)} min={allLine ? 0 : 1} onCommit={(v) => set({ w: v }, "size")} data="w" />
          <NumField label="H" value={num(h)} min={allLine ? 0 : 1} onCommit={(v) => set({ h: v }, "size")} data="h" />
        </div>
        {parentLayout && <div className="text-[11px] leading-snug text-faint">Its parent has auto-layout, which sets the position. Turn on "Ignore auto-layout" to place it by hand.</div>}
        {parentLayout && (
          <label className="flex items-center gap-2 text-[12px] text-dim">
            <input type="checkbox" checked={every((n) => !!n.absolute)} onChange={(e) => set({ absolute: e.target.checked ? true : null }, "layout")} className="accent-[var(--status-running)]" />
            Ignore auto-layout
          </label>
        )}
        <div className="mt-0.5 flex flex-wrap items-center gap-0.5" data-design-align>
          <MiniButton title={single ? "Align left in its frame" : "Align left"} onClick={() => actions.align("left")}><IAlignLeft size={14} /></MiniButton>
          <MiniButton title={single ? "Align centre horizontally in its frame" : "Align centre horizontally"} onClick={() => actions.align("hcenter")}><IAlignHCenter size={14} /></MiniButton>
          <MiniButton title={single ? "Align right in its frame" : "Align right"} onClick={() => actions.align("right")}><IAlignRight size={14} /></MiniButton>
          <span className="mx-0.5 h-4 w-px bg-hairline" />
          <MiniButton title={single ? "Align top in its frame" : "Align top"} onClick={() => actions.align("top")}><IAlignTop size={14} /></MiniButton>
          <MiniButton title={single ? "Align centre vertically in its frame" : "Align centre vertically"} onClick={() => actions.align("vcenter")}><IAlignVCenter size={14} /></MiniButton>
          <MiniButton title={single ? "Align bottom in its frame" : "Align bottom"} onClick={() => actions.align("bottom")}><IAlignBottom size={14} /></MiniButton>
          <span className="mx-0.5 h-4 w-px bg-hairline" />
          <MiniButton title={nodes.length < 3 ? "Space evenly across: select three or more layers" : "Space evenly across"} disabled={nodes.length < 3} onClick={() => actions.distribute("h")}><IDistH size={14} /></MiniButton>
          <MiniButton title={nodes.length < 3 ? "Space evenly down: select three or more layers" : "Space evenly down"} disabled={nodes.length < 3} onClick={() => actions.distribute("v")}><IDistV size={14} /></MiniButton>
        </div>
      </Section>

      {parentNode && !parentLayout && (
        <Section title="Constraints">
          <div className="grid grid-cols-2 gap-1.5">
            <Select
              value={sh((n) => n.constraints?.h ?? "left").mixed ? undefined : (nodes[0].constraints?.h ?? "left")}
              options={[{ value: "left", label: "Left" }, { value: "right", label: "Right" }, { value: "center", label: "Centre" }, { value: "stretch", label: "Left and right" }, { value: "scale", label: "Scale" }]}
              onChange={(v) => set({ constraints: { h: v } }, "constraints")}
              title="How it follows its frame's width"
              data="constraint-h"
            />
            <Select
              value={sh((n) => n.constraints?.v ?? "top").mixed ? undefined : (nodes[0].constraints?.v ?? "top")}
              options={[{ value: "top", label: "Top" }, { value: "bottom", label: "Bottom" }, { value: "center", label: "Centre" }, { value: "stretch", label: "Top and bottom" }, { value: "scale", label: "Scale" }]}
              onChange={(v) => set({ constraints: { v } }, "constraints")}
              title="How it follows its frame's height"
              data="constraint-v"
            />
          </div>
          <div className="text-[11px] leading-snug text-faint">How it moves when its frame is resized.</div>
        </Section>
      )}

      {framelike && <AutoLayout nodes={nodes} set={set} />}

      {(every((n) => !!n.layout) || parentLayout) && (
        <Section title="Sizing">
          <div className="grid grid-cols-2 gap-1.5">
            <Select value={sh((n) => n.sizing?.w ?? "fixed").mixed ? undefined : (nodes[0].sizing?.w ?? "fixed")} options={SIZING} onChange={(v) => set({ sizing: { w: v } }, "width mode")} title="Width: fixed, fit the content, or fill the space" data="sizing-w" />
            <Select value={sh((n) => n.sizing?.h ?? "fixed").mixed ? undefined : (nodes[0].sizing?.h ?? "fixed")} options={SIZING} onChange={(v) => set({ sizing: { h: v } }, "height mode")} title="Height: fixed, fit the content, or fill the space" data="sizing-h" />
          </div>
          <div className="grid grid-cols-2 gap-1.5 text-[11px] text-faint">
            <span>Width</span>
            <span>Height</span>
          </div>
        </Section>
      )}

      {!allGroup && !allLine && (
        <Section title={allText ? "Text colour" : "Fill"} data="fill">
          <ColorField doc={doc} value={sh((n) => fillColor(n) ?? null).mixed ? undefined : (fillColor(nodes[0]) ?? null)} onCommit={(v) => set({ fill: v }, allText ? "text colour" : "fill")} allowNone={!allText} data="fill" />
        </Section>
      )}

      {!allText && !allGroup && <StrokeSection doc={doc} nodes={nodes} set={set} line={allLine} />}

      {every((n) => n.type === "frame" || n.type === "rect" || n.type === "image" || n.type === "component" || n.type === "instance") && <Radius nodes={nodes} set={set} />}

      <Section title="Appearance" data="appearance">
        <NumField label="%" value={num(sh((n) => Math.round((n.opacity ?? 1) * 100)))} min={0} max={100} suffix="" onCommit={(v) => set({ opacity: v === 100 ? null : v / 100 }, "opacity")} title="Opacity" data="opacity" />
      </Section>

      {!allGroup && <ShadowSection doc={doc} nodes={nodes} set={set} />}

      {allText && <TextSection doc={doc} nodes={nodes} set={set} />}

      {every((n) => n.type === "image") && (
        <Section title="Picture">
          <Select value={sh((n) => n.fit ?? "cover").mixed ? undefined : (nodes[0].fit ?? "cover")} options={[{ value: "cover", label: "Fill the box (crop)" }, { value: "contain", label: "Fit inside" }, { value: "stretch", label: "Stretch" }]} onChange={(v) => set({ fit: v }, "picture fit")} data="fit" />
          {single?.src && <div className="truncate font-mono text-[10.5px] text-faint" title={single.src}>{single.src}</div>}
        </Section>
      )}

      <ComponentSection actions={actions} doc={doc} nodes={nodes} ids={ids} />
      <div className="h-6 shrink-0" />
    </div>
  );
}

const SIZING = [
  { value: "fixed", label: "Fixed" },
  { value: "hug", label: "Hug content" },
  { value: "fill", label: "Fill space" },
] as { value: "fixed" | "hug" | "fill"; label: string }[];

function AutoLayout({ nodes, set }: { nodes: DNode[]; set: (p: Record<string, unknown>, what: string) => void }) {
  const has = nodes.every((n) => !!n.layout);
  const some = nodes.some((n) => !!n.layout);
  const base: Layout = nodes[0].layout ?? { dir: "column", gap: 8, padding: [16, 16, 16, 16], align: "start", justify: "start" };
  const lay = (f: (n: DNode) => unknown) => shared(nodes.filter((n) => n.layout).map(f));
  const pad = (i: number, v: number) => {
    const p = [...base.padding] as Layout["padding"];
    p[i] = v;
    set({ layout: { padding: p } }, "padding");
  };
  return (
    <Section
      title="Auto-layout"
      data="layout"
      action={
        has ? (
          <MiniButton title="Remove auto-layout (layers keep where they are)" onClick={() => set({ layout: null }, "auto-layout")} data="layout-remove">
            <span className="text-[14px] leading-none">−</span>
          </MiniButton>
        ) : (
          <AddButton title="Add auto-layout: stacks the children and spaces them evenly" onClick={() => set({ layout: { dir: "column", gap: 8, padding: [16, 16, 16, 16] } }, "auto-layout")} />
        )
      }
    >
      {!some && <div className="text-[11px] leading-snug text-faint">Stacks the children in a row or a column with even gaps and padding. Shift A adds it.</div>}
      {some && (
        <>
          <SegRow
            value={lay((n) => n.layout!.dir).mixed ? undefined : base.dir}
            options={[{ value: "column", label: "Column", title: "Stack downward" }, { value: "row", label: "Row", title: "Stack sideways" }]}
            onChange={(v) => set({ layout: { dir: v } }, "auto-layout direction")}
          />
          <div className="grid grid-cols-2 gap-1.5">
            <NumField label="G" title="Gap between children" value={lay((n) => n.layout!.gap).mixed ? undefined : base.gap} min={0} onCommit={(v) => set({ layout: { gap: v } }, "gap")} data="gap" />
          </div>
          <div className="grid grid-cols-4 gap-1.5">
            {(["T", "R", "B", "L"] as const).map((l, i) => (
              <NumField key={l} label={l} title={`Padding ${["top", "right", "bottom", "left"][i]}`} value={base.padding[i]} min={0} onCommit={(v) => pad(i, v)} className="[&_input]:pl-[18px] [&_span]:w-[18px]" data={`pad-${l.toLowerCase()}`} />
            ))}
          </div>
          <div className="grid grid-cols-2 gap-1.5">
            <Select
              value={lay((n) => n.layout!.align).mixed ? undefined : base.align}
              options={[{ value: "start", label: "Align start" }, { value: "center", label: "Align centre" }, { value: "end", label: "Align end" }, { value: "stretch", label: "Stretch" }]}
              onChange={(v) => set({ layout: { align: v } }, "alignment")}
              title="Alignment across the stack"
              data="layout-align"
            />
            <Select
              value={lay((n) => n.layout!.justify).mixed ? undefined : base.justify}
              options={[{ value: "start", label: "Pack start" }, { value: "center", label: "Pack centre" }, { value: "end", label: "Pack end" }, { value: "between", label: "Space between" }]}
              onChange={(v) => set({ layout: { justify: v } }, "distribution")}
              title="Distribution along the stack"
              data="layout-justify"
            />
          </div>
        </>
      )}
    </Section>
  );
}

function StrokeSection({ doc, nodes, set, line }: { doc: Doc; nodes: DNode[]; set: (p: Record<string, unknown>, what: string) => void; line: boolean }) {
  const has = nodes.every((n) => !!firstStroke(n));
  const first = firstStroke(nodes[0]);
  return (
    <Section
      title={line ? "Line" : "Stroke"}
      data="stroke"
      action={
        has ? (
          <MiniButton title="Remove the stroke" onClick={() => set({ stroke: null }, "stroke")}>
            <span className="text-[14px] leading-none">−</span>
          </MiniButton>
        ) : (
          <AddButton title="Add a stroke" onClick={() => set({ stroke: { color: "#000000", width: 1 } }, "stroke")} />
        )
      }
    >
      {has && first && (
        <>
          <ColorField doc={doc} value={shared(nodes.map((n) => firstStroke(n)!.color)).mixed ? undefined : first.color ?? "#000000"} allowNone={false} onCommit={(v) => v && set({ stroke: { ...first, color: v } }, "stroke colour")} data="stroke" />
          <div className="grid grid-cols-2 gap-1.5">
            <NumField label="W" title="Stroke width (drawn inside)" value={num(shared(nodes.map((n) => firstStroke(n)!.width)))} min={0} step={0.5} onCommit={(v) => set({ stroke: { ...first, width: v } }, "stroke width")} data="stroke-w" />
          </div>
        </>
      )}
    </Section>
  );
}

function Radius({ nodes, set }: { nodes: DNode[]; set: (p: Record<string, unknown>, what: string) => void }) {
  const arr = nodes.every((n) => Array.isArray(n.radius));
  const r = shared(nodes.map((n) => (Array.isArray(n.radius) ? n.radius : (n.radius ?? 0))));
  const cur = nodes[0].radius;
  return (
    <Section
      title="Corner radius"
      data="radius"
      action={
        <MiniButton title={arr ? "Same radius on every corner" : "Set each corner on its own"} active={arr} onClick={() => (arr ? set({ radius: Array.isArray(cur) ? cur[0] : 0 }, "radius") : set({ radius: [typeof cur === "number" ? cur : 0, typeof cur === "number" ? cur : 0, typeof cur === "number" ? cur : 0, typeof cur === "number" ? cur : 0] }, "radius"))}>
          <span className="text-[10px] font-semibold">4</span>
        </MiniButton>
      }
    >
      {arr && Array.isArray(cur) ? (
        <div className="grid grid-cols-4 gap-1.5">
          {(["TL", "TR", "BR", "BL"] as const).map((l, i) => (
            <NumField
              key={l}
              label={l}
              title={`Radius ${l}`}
              value={cur[i]}
              min={0}
              onCommit={(v) => {
                const n = [...cur] as [number, number, number, number];
                n[i] = v;
                set({ radius: n }, "radius");
              }}
              className="[&_input]:pl-[24px] [&_span]:w-[24px] [&_span]:text-[9px]"
            />
          ))}
        </div>
      ) : (
        <NumField label="R" value={r.mixed || Array.isArray(r.value) ? undefined : (r.value as number)} min={0} onCommit={(v) => set({ radius: v === 0 ? null : v }, "radius")} data="radius" />
      )}
    </Section>
  );
}

function ShadowSection({ doc, nodes, set }: { doc: Doc; nodes: DNode[]; set: (p: Record<string, unknown>, what: string) => void }) {
  const has = nodes.every((n) => !!dropShadow(n));
  const s = dropShadow(nodes[0]);
  return (
    <Section
      title="Shadow"
      data="shadow"
      action={
        has ? (
          <MiniButton title="Remove the shadow" onClick={() => set({ shadow: null }, "shadow")}>
            <span className="text-[14px] leading-none">−</span>
          </MiniButton>
        ) : (
          <AddButton title="Add a shadow" onClick={() => set({ shadow: { x: 0, y: 4, blur: 12, color: "#00000040" } }, "shadow")} />
        )
      }
    >
      {has && s && (
        <>
          <div className="grid grid-cols-3 gap-1.5">
            <NumField label="X" value={num(shared(nodes.map((n) => dropShadow(n)!.x)))} onCommit={(v) => set({ shadow: { ...s, x: v } }, "shadow")} data="shadow-x" />
            <NumField label="Y" value={num(shared(nodes.map((n) => dropShadow(n)!.y)))} onCommit={(v) => set({ shadow: { ...s, y: v } }, "shadow")} data="shadow-y" />
            <NumField label="B" title="Blur" value={num(shared(nodes.map((n) => dropShadow(n)!.blur)))} min={0} onCommit={(v) => set({ shadow: { ...s, blur: v } }, "shadow")} data="shadow-blur" />
          </div>
          <ColorField doc={doc} value={shared(nodes.map((n) => dropShadow(n)!.color)).mixed ? undefined : s.color} allowNone={false} onCommit={(v) => v && set({ shadow: { ...s, color: v } }, "shadow colour")} data="shadow" />
        </>
      )}
    </Section>
  );
}

function TextSection({ doc, nodes, set }: { doc: Doc; nodes: DNode[]; set: (p: Record<string, unknown>, what: string) => void }) {
  const fonts = nodes.map((n) => fontOfNode(doc, n));
  const f = <T,>(g: (x: ReturnType<typeof fontOfNode>) => T) => shared(fonts.map(g));
  const styles = doc.styles.text ?? [];
  const ts = shared(nodes.map((n) => n.textStyle ?? ""));
  const mode = shared(nodes.map((n) => n.textSize ?? "auto-width"));
  const first = fonts[0];
  return (
    <Section title="Text" data="text">
      {styles.length > 0 && (
        <Select
          value={ts.mixed ? undefined : (ts.value ?? "")}
          options={[{ value: "", label: "No text style" }, ...styles.map((s) => ({ value: s.id, label: s.name }))]}
          onChange={(v) => set({ textStyle: v || null }, "text style")}
          title="A text style sets the font for every layer that uses it"
          data="text-style"
        />
      )}
      <TextField value={f((x) => x.family).mixed ? undefined : first.family} placeholder="Font family" onCommit={(t) => t.trim() && set({ font: { family: t.trim() } }, "font")} data="font-family" />
      <div className="grid grid-cols-2 gap-1.5">
        <NumField label="Sz" title="Size" value={num(f((x) => x.size))} min={1} max={2000} onCommit={(v) => set({ font: { size: v } }, "text size")} data="font-size" />
        <Select value={f((x) => String(x.weight)).mixed ? undefined : String(first.weight)} options={WEIGHTS} onChange={(v) => set({ font: { weight: Number(v) } }, "weight")} title="Weight" data="font-weight" />
        <NumField label="LH" title="Line height (px)" value={num(f((x) => x.lineHeight))} min={1} onCommit={(v) => set({ font: { lineHeight: v } }, "line height")} data="font-lh" />
        <NumField label="LS" title="Letter spacing (px)" value={num(f((x) => x.letterSpacing))} step={0.1} onCommit={(v) => set({ font: { letterSpacing: v } }, "letter spacing")} data="font-ls" />
      </div>
      <SegRow
        value={f((x) => x.align).mixed ? undefined : (first.align as "left" | "center" | "right")}
        options={[{ value: "left", label: "Left", title: "Align left" }, { value: "center", label: "Centre", title: "Align centre" }, { value: "right", label: "Right", title: "Align right" }]}
        onChange={(v) => set({ font: { align: v } }, "text alignment")}
      />
      <Select
        value={mode.mixed ? undefined : (mode.value as "auto-width" | "auto-height" | "fixed")}
        options={[{ value: "auto-width", label: "Grows with the text" }, { value: "auto-height", label: "Wraps at its width" }, { value: "fixed", label: "Fixed size" }]}
        onChange={(v) => set({ textSize: v }, "text sizing")}
        title="How the box follows the text"
        data="text-size"
      />
    </Section>
  );
}

function ComponentSection({ actions, doc, nodes, ids }: { actions: Actions; doc: Doc; nodes: DNode[]; ids: string[] }) {
  const single = nodes.length === 1 ? nodes[0] : null;
  const id = ids[0];
  if (single?.type === "instance") {
    const comp = single.component ? doc.nodes[single.component] : null;
    const overridden: { id: string; name: string; props: string[] }[] = [];
    const walk = (cid: string) => {
      for (const k of doc.nodes[cid]?.children ?? []) {
        const c = doc.nodes[k];
        if (!c) continue;
        if (c.overrides?.length) overridden.push({ id: k, name: c.name || c.type, props: c.overrides });
        walk(k);
      }
    };
    walk(id);
    const own = single.overrides?.length ? [{ id, name: single.name || "Instance", props: single.overrides }] : [];
    const list = [...own, ...overridden];
    return (
      <Section title="Component" data="component">
        <button type="button" disabled={!comp} onClick={() => comp && actions.select([single.component!])} className="flex h-7 items-center gap-2 rounded-[7px] px-2 text-left text-[12px] text-fg hover:bg-hover disabled:opacity-60" title="Select the main component">
          <IComponent size={14} className="shrink-0 text-[var(--presence-1)]" />
          <span className="min-w-0 flex-1 truncate">{comp?.name ?? "Component not found"}</span>
        </button>
        {list.length > 0 ? (
          <div className="flex flex-col gap-0.5" data-design-overrides={list.length}>
            <div className="text-[11px] text-faint">Changed from the component</div>
            {list.map((o) => (
              <div key={o.id} className="flex items-baseline gap-2 px-2 text-[11.5px]">
                <span className="min-w-0 truncate text-dim">{o.name}</span>
                <span className="min-w-0 flex-1 truncate text-faint">{o.props.join(", ")}</span>
              </div>
            ))}
          </div>
        ) : (
          <div className="text-[11px] leading-snug text-faint">Same as the component. Changes you make here become overrides of this instance only.</div>
        )}
        <div className="flex gap-1.5">
          <Button variant="outline" className="!h-[28px] flex-1 !px-2 !text-[12px]" disabled={list.length === 0} onClick={() => void actions.send([{ op: "reset", ids: [id] }], `Reset overrides of ${single.name || "instance"}`)} data-design-reset>
            Reset overrides
          </Button>
          <Button variant="outline" className="!h-[28px] flex-1 !px-2 !text-[12px]" title="Turn this instance into a plain frame" onClick={() => void actions.send([{ op: "detach", ids: [id] }], `Detach ${single.name || "instance"}`)} data-design-detach>
            Detach
          </Button>
        </div>
      </Section>
    );
  }
  if (single?.master) {
    return (
      <Section title="Component" data="component">
        <div className="text-[11px] leading-snug text-faint">Part of an instance: what you change here is kept as an override of this instance.</div>
        {single.overrides?.length ? (
          <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" onClick={() => void actions.send([{ op: "reset", ids: [id] }], `Reset overrides of ${single.name || "layer"}`)}>
            Reset overrides
          </Button>
        ) : null}
      </Section>
    );
  }
  if (single?.type === "component") {
    return (
      <Section title="Component" data="component">
        <div className="text-[11px] leading-snug text-faint">The main component: every instance follows it.</div>
        <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" onClick={() => {
          const p = doc.nodes[single.parent] ? { x: single.x, y: single.y + single.h + 40 } : { x: single.x + single.w + 40, y: single.y };
          const iid = `instance-${Math.floor(Math.random() * 36 ** 5).toString(36).padStart(5, "0")}`;
          void actions.send([{ op: "instance", component: id, parent: single.parent, x: p.x, y: p.y, id: iid }], `Add an instance of ${single.name || "component"}`, [iid]);
        }}>
          Create an instance
        </Button>
      </Section>
    );
  }
  if (nodes.every((n) => n.type === "frame" || n.type === "group") && nodes.every((n) => !n.master)) {
    return (
      <Section title="Component" data="component">
        <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" title="Turn into a component other frames can reuse (⌥⌘K)" onClick={actions.makeComponent} data-design-make-component>
          <IComponent size={14} /> Make component
        </Button>
        <div className="text-[11px] leading-snug text-faint">Reuse it as instances; change the component and every instance follows.</div>
      </Section>
    );
  }
  return null;
}

// ---------- nothing selected: styles and components ----------

function DocInspector({ panelKey, actions, doc }: { panelKey: string; actions: Actions; doc: Doc }) {
  const colors = doc.styles.colors ?? [];
  const texts = doc.styles.text ?? [];
  const comps = Object.entries(doc.nodes).filter(([, n]) => n.type === "component" && !n.master);
  const uniq = (prefix: string, taken: string[]) => {
    for (let i = taken.length + 1; ; i++) if (!taken.includes(`${prefix}-${i}`)) return { id: `${prefix}-${i}`, n: i };
  };
  const send = (ops: Record<string, unknown>[], label: string) => void actions.send(ops.map((o) => ({ op: "style", ...o })), label);
  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto" data-design-inspector-body="document">
      <Section
        title="Colour styles"
        data="color-styles"
        action={<AddButton title="Add a colour style" onClick={() => { const u = uniq("colour", colors.map((c) => c.id)); send([{ kind: "color", id: u.id, name: `Colour ${u.n}`, value: "#2F6BFF" }], "Add a colour style"); }} />}
      >
        {colors.length === 0 && <EmptyNote text="Colour styles name a colour once and use it anywhere: change the style and everything using it follows." action="Add a colour style" onAction={() => send([{ kind: "color", id: "primary", name: "Primary", value: "#2F6BFF" }], "Add a colour style")} />}
        {colors.map((c) => (
          <ColorStyleRow key={c.id} c={c} doc={doc} onSend={send} />
        ))}
      </Section>
      <Section
        title="Text styles"
        data="text-styles"
        action={<AddButton title="Add a text style" onClick={() => { const u = uniq("text", texts.map((c) => c.id)); send([{ kind: "text", id: u.id, name: `Text ${u.n}`, font: { family: "system-ui", size: 16, weight: 400 } }], "Add a text style"); }} />}
      >
        {texts.length === 0 && <EmptyNote text="Text styles keep font, size and weight together. Select a text layer to apply one." action="Add a text style" onAction={() => send([{ kind: "text", id: "body", name: "Body", font: { family: "system-ui", size: 16, weight: 400 } }], "Add a text style")} />}
        {texts.map((t) => (
          <TextStyleRow key={t.id} t={t} onSend={send} />
        ))}
      </Section>
      <Section title="Components" data="components">
        {comps.length === 0 ? (
          <div className="text-[11px] leading-snug text-faint">None yet. Select a frame and press ⌥⌘K to make it a component you can reuse.</div>
        ) : (
          comps.map(([id, n]) => (
            <button
              key={id}
              type="button"
              data-design-component={id}
              onClick={() => {
                const pg = pageOfNode(doc, id);
                if (pg) setUi(panelKey, { page: pg, selection: [id] });
                requestAnimationFrame(() => actions.fit([id]));
              }}
              className="flex h-7 items-center gap-2 rounded-[7px] px-2 text-left text-[12px] text-dim hover:bg-hover hover:text-fg"
            >
              <IComponent size={14} className="shrink-0 text-[var(--presence-1)]" />
              <span className="min-w-0 flex-1 truncate">{n.name || id}</span>
            </button>
          ))
        )}
      </Section>
      <div className="px-3 pb-4 pt-1 text-[11px] leading-snug text-faint">Select a layer to edit it here.</div>
    </div>
  );
}

function EmptyNote({ text, action, onAction }: { text: string; action: string; onAction: () => void }) {
  return (
    <div className="flex flex-col items-start gap-1.5">
      <div className="text-[11px] leading-snug text-faint">{text}</div>
      <button type="button" onClick={onAction} className="inline-flex h-6 items-center gap-1 rounded-[6px] px-1.5 text-[11.5px] font-medium text-dim hover:bg-hover hover:text-fg">
        <IPlus size={12} /> {action}
      </button>
    </div>
  );
}

function ColorStyleRow({ c, doc, onSend }: { c: ColorStyle; doc: Doc; onSend: (ops: Record<string, unknown>[], label: string) => void }) {
  return (
    <div className="group flex flex-col gap-1" data-design-color-style={c.id}>
      <div className="flex items-center gap-1">
        <TextField value={c.name} onCommit={(t) => t.trim() && onSend([{ kind: "color", id: c.id, name: t.trim() }], `Rename ${c.name}`)} className="!bg-transparent px-1 font-medium" />
        <MiniButton title={`Delete ${c.name}: layers using it keep its colour`} onClick={() => onSend([{ kind: "color", id: c.id, delete: true }], `Delete ${c.name}`)}>
          <ITrash size={13} />
        </MiniButton>
      </div>
      <ColorField doc={doc} value={c.value} allowNone={false} allowStyles={false} onCommit={(v) => v && onSend([{ kind: "color", id: c.id, value: v }], `Change ${c.name}`)} />
    </div>
  );
}

function TextStyleRow({ t, onSend }: { t: TextStyle; onSend: (ops: Record<string, unknown>[], label: string) => void }) {
  const font = t.font;
  const put = (patch: Record<string, unknown>) => onSend([{ kind: "text", id: t.id, font: { ...font, ...patch } }], `Change ${t.name}`);
  return (
    <div className="flex flex-col gap-1" data-design-text-style={t.id}>
      <div className="flex items-center gap-1">
        <TextField value={t.name} onCommit={(n) => n.trim() && onSend([{ kind: "text", id: t.id, name: n.trim(), font }], `Rename ${t.name}`)} className="!bg-transparent px-1 font-medium" />
        <MiniButton title={`Delete ${t.name}: texts using it keep its font`} onClick={() => onSend([{ kind: "text", id: t.id, delete: true }], `Delete ${t.name}`)}>
          <ITrash size={13} />
        </MiniButton>
      </div>
      <div className="grid grid-cols-2 gap-1.5">
        <NumField label="Sz" title="Size" value={font.size ?? 16} min={1} onCommit={(v) => put({ size: v })} />
        <Select value={String(font.weight ?? 400)} options={WEIGHTS} onChange={(v) => put({ weight: Number(v) })} title="Weight" />
      </div>
    </div>
  );
}

export function InspectorShell({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cx("flex h-full min-h-0 w-full flex-col", className)}>{children}</div>;
}
