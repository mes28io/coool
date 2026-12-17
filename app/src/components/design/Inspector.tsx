// The inspector's Design tab (right of the canvas): the selection's fields in sections (position, auto layout, grids,
// layer, fill, stroke, effects, corners, text, component, variable modes, export), or the document's styles, variables
// and components when nothing is selected. Every field sends one `update` op (one undo step); mixed values show
// "Mixed" and an edit sets every selected layer. The sections live in inspector/*.tsx.

import type { ReactNode } from "react";
import { isFramelike } from "../../lib/design/doc";
import { namesOf, stepLabel } from "../../lib/design/panelRules";
import type { Doc, Op } from "../../lib/design/types";
import { cx } from "../primitives";
import type { Actions } from "./actions";
import { KIND_ICON } from "./Layers";
import { TextField } from "./ui";
import { AutoLayoutSection, ConstraintsSection } from "./inspector/AutoLayout";
import { ComponentSection } from "./inspector/Component";
import { DocInspector } from "./inspector/DocInspector";
import { CornersSection, EffectsSection } from "./inspector/Effects";
import { GridsSection } from "./inspector/Grids";
import { LayerSection } from "./inspector/Layer";
import { FillsSection, StrokesSection } from "./inspector/Paints";
import { PositionSection } from "./inspector/Position";
import { every, val, type Ctx } from "./inspector/shared";
import { TextSection } from "./inspector/TextSection";
import { ExportSection, ModesSection } from "./inspector/Variables";
import { Section, Select } from "./ui";

export function Inspector({ panelKey, actions, doc, selection }: { panelKey: string; actions: Actions; doc: Doc; selection: string[] }) {
  const ids = selection.filter((i) => doc.nodes[i]);
  if (!ids.length) return <DocInspector panelKey={panelKey} actions={actions} doc={doc} />;
  return <NodeInspector panelKey={panelKey} actions={actions} doc={doc} ids={ids} />;
}

function NodeInspector({ panelKey, actions, doc, ids }: { panelKey: string; actions: Actions; doc: Doc; ids: string[] }) {
  const nodes = ids.map((i) => doc.nodes[i]);
  const names = namesOf(doc, ids);
  const single = nodes.length === 1 ? nodes[0] : null;
  const c: Ctx = {
    panelKey,
    actions,
    doc,
    ids,
    nodes,
    single,
    cwd: actions.ctx()?.cwd ?? "",
    set: (props, what) => void actions.update(ids, props, stepLabel(`Change ${what} of`, names)),
    send: (ops: Op[], label: string) => actions.send(ops, label),
  };
  const allText = every(c, (n) => n.type === "text");
  const allGroup = every(c, (n) => n.type === "group");
  const allLine = every(c, (n) => n.type === "line");
  const framelike = every(c, (n) => isFramelike(n));
  const Icon = single ? KIND_ICON[single.type] : null;
  const roundable = every(c, (n) => n.type === "frame" || n.type === "rect" || n.type === "image" || n.type === "component" || n.type === "instance");
  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto overflow-x-hidden" data-design-inspector-body="selection">
      <div className="flex h-11 shrink-0 items-center gap-2 px-3">
        {Icon && <Icon size={15} className="shrink-0 text-faint" />}
        {single ? (
          <TextField value={single.name ?? ""} placeholder="Name" onCommit={(t) => actions.rename(ids[0], t)} className="!bg-transparent px-1 font-medium hover:!bg-[color-mix(in_oklab,var(--text)_6%,transparent)]" data="name" />
        ) : (
          <span className="text-[12px] font-medium text-fg">{nodes.length} layers</span>
        )}
      </div>
      <PositionSection c={c} />
      <AutoLayoutSection c={c} />
      <ConstraintsSection c={c} />
      {framelike && <GridsSection c={c} />}
      <LayerSection c={c} />
      {!allGroup && !allLine && <FillsSection c={c} />}
      {!allText && !allGroup && <StrokesSection c={c} line={allLine} />}
      {!allGroup && <EffectsSection c={c} />}
      {roundable && <CornersSection c={c} />}
      {allText && <TextSection c={c} />}
      {every(c, (n) => n.type === "image") && (
        <Section title="Picture" data="picture">
          <Select value={val(c, (n) => n.fit ?? "cover")} options={[{ value: "cover", label: "Fill the box (crop)" }, { value: "contain", label: "Fit inside" }, { value: "stretch", label: "Stretch" }]} onChange={(v) => c.set({ fit: v }, "picture fit")} data="fit" />
          {single?.src && <div className="truncate font-mono text-[10.5px] text-faint" title={single.src}>{single.src}</div>}
        </Section>
      )}
      <ComponentSection c={c} />
      <ModesSection c={c} />
      <ExportSection c={c} />
      <div className="h-6 shrink-0" />
    </div>
  );
}

export function InspectorShell({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cx("flex h-full min-h-0 w-full flex-col", className)}>{children}</div>;
}
