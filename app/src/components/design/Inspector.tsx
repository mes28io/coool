// The inspector (right of the canvas): design properties only. A header row names the layer type with quick actions
// (create component, combine, resize to fit) on its right, then only the sections that apply to the selection:
// Position, Layout, Constraints, Appearance, Text, Image, Fill, Stroke, Effects, Layout grid, Component, Variable
// modes, Export. With nothing selected: the page's background and Export (DocInspector). Every field sends one
// `update` op (one undo step); mixed values show "Mixed" and an edit sets every selected layer. The sections live in
// inspector/*.tsx.

import type { ReactNode } from "react";
import { isFramelike } from "../../lib/design/doc";
import { namesOf, stepLabel } from "../../lib/design/panelRules";
import type { DNode, Doc, Kind, Op } from "../../lib/design/types";
import { IComponent } from "../icons";
import { cx } from "../primitives";
import type { Actions } from "./actions";
import { GBoolean, GFitFrame } from "./glyphs";
import { IconMenu, MenuRow, MiniButton, Section, Select } from "./ui";
import { ConstraintsSection, LayoutSection } from "./inspector/AutoLayout";
import { ComponentSection } from "./inspector/Component";
import { DocInspector } from "./inspector/DocInspector";
import { EffectsSection } from "./inspector/Effects";
import { GridsSection } from "./inspector/Grids";
import { AppearanceSection } from "./inspector/Layer";
import { FillsSection, StrokesSection } from "./inspector/Paints";
import { PositionSection } from "./inspector/Position";
import { every, val, type Ctx } from "./inspector/shared";
import { TextSection } from "./inspector/TextSection";
import { ExportSection, ModesSection } from "./inspector/Variables";

const KIND_NAME: Record<Kind, string> = {
  frame: "Frame",
  group: "Group",
  rect: "Rectangle",
  ellipse: "Ellipse",
  line: "Line",
  text: "Text",
  image: "Image",
  component: "Component",
  instance: "Instance",
  vector: "Vector",
  boolean: "Boolean",
  slice: "Slice",
  variants: "Variant set",
};

export function Inspector({ panelKey, actions, doc, selection }: { panelKey: string; actions: Actions; doc: Doc; selection: string[] }) {
  const ids = selection.filter((i) => doc.nodes[i]);
  if (!ids.length) return <DocInspector panelKey={panelKey} actions={actions} doc={doc} />;
  return <NodeInspector panelKey={panelKey} actions={actions} doc={doc} ids={ids} />;
}

/** A frame's box shrunk (or grown) to its children's, the children kept where they are on the page. */
export function fitToChildrenOps(doc: Doc, id: string): Op[] | null {
  const f = doc.nodes[id];
  const all = (f?.children ?? []).map((k) => [k, doc.nodes[k]] as const).filter((e): e is readonly [string, DNode] => !!e[1]);
  const kids = all.filter(([, n]) => n.visible !== false);
  if (!f || !kids.length) return null;
  const x0 = Math.min(...kids.map(([, n]) => n.x));
  const y0 = Math.min(...kids.map(([, n]) => n.y));
  const x1 = Math.max(...kids.map(([, n]) => n.x + n.w));
  const y1 = Math.max(...kids.map(([, n]) => n.y + n.h));
  const w = Math.max(1, x1 - x0), h = Math.max(1, y1 - y0);
  if (x0 === 0 && y0 === 0 && w === f.w && h === f.h) return null;
  return [
    ...(x0 !== 0 || y0 !== 0 ? all.map(([k, n]) => ({ op: "update", ids: [k], x: n.x - x0, y: n.y - y0 })) : []),
    { op: "update", ids: [id], x: f.x + x0, y: f.y + y0, w, h, sizing: { w: "fixed", h: "fixed" } },
  ];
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
  const allImage = every(c, (n) => n.type === "image");
  const framelike = every(c, (n) => isFramelike(n));
  const roundable = every(c, (n) => n.type === "frame" || n.type === "rect" || n.type === "image" || n.type === "component" || n.type === "instance");
  const sameType = nodes.every((n) => n.type === nodes[0].type);
  const title = sameType ? `${KIND_NAME[nodes[0].type] ?? "Layer"}${nodes.length > 1 ? ` · ${nodes.length}` : ""}` : `${nodes.length} layers`;
  const hasGrids = framelike && nodes.some((n) => (n.grids?.length ?? 0) > 0 || !!n.gridStyle);
  return (
    <div className="scroll flex h-full min-h-0 flex-col !overflow-x-hidden" data-design-inspector-body="selection">
      <Header c={c} title={title} tip={single ? single.name || undefined : names.join(", ")} />
      <PositionSection c={c} />
      <LayoutSection c={c} />
      {/* Text first among the looks for text layers: it is what a text is selected for. */}
      {allText && <TextSection c={c} />}
      {!allText && <ConstraintsSection c={c} />}
      <AppearanceSection c={c} roundable={roundable} />
      {allImage && (
        <Section title="Image" data="picture">
          <Select value={val(c, (n) => n.fit ?? "cover")} options={[{ value: "cover", label: "Fill the box (crop)" }, { value: "contain", label: "Fit inside" }, { value: "stretch", label: "Stretch" }]} onChange={(v) => c.set({ fit: v }, "picture fit")} data="fit" title={single?.src} />
        </Section>
      )}
      {!allGroup && !allLine && <FillsSection c={c} />}
      {allText && <ConstraintsSection c={c} />}
      {!allText && !allGroup && <StrokesSection c={c} line={allLine} />}
      {!allGroup && <EffectsSection c={c} />}
      {hasGrids && <GridsSection c={c} />}
      <ComponentSection c={c} />
      <ModesSection c={c} />
      <ExportSection c={c} />
      <div className="h-6 shrink-0" />
    </div>
  );
}

/** The header: the layer type in medium weight, quick actions on the right. */
function Header({ c, title, tip }: { c: Ctx; title: string; tip?: string }) {
  const { nodes, actions, single } = c;
  const componentable = nodes.every((n) => (n.type === "frame" || n.type === "group") && !n.master);
  const combinable = nodes.filter((n) => !n.master && n.type !== "frame" && n.type !== "group" && n.type !== "text" && n.type !== "component" && n.type !== "instance" && n.type !== "variants" && n.type !== "slice").length;
  const fit = single && single.type === "frame" && !single.master && !single.layout && (single.children?.length ?? 0) > 0 ? fitToChildrenOps(c.doc, c.ids[0]) : null;
  return (
    <div className="flex h-[48px] shrink-0 items-center justify-between gap-2 pl-4 pr-3" data-design-inspector-header>
      <span className={cx("min-w-0 truncate text-[13px] font-medium text-fg")} title={tip}>
        {title}
      </span>
      <div className="flex shrink-0 items-center gap-0.5">
        {componentable && (
          <MiniButton title="Create component (⌥⌘K)" onClick={actions.makeComponent} data="make-component">
            <IComponent size={16} />
          </MiniButton>
        )}
        {combinable >= 2 && nodes.length === combinable && (
          <IconMenu title="Combine shapes" icon={<GBoolean size={16} />} data="combine" width={210}>
            {(close) => (
              <div className="p-1" role="menu">
                <MenuRow hint="⌥⇧U" onClick={() => (close(), actions.combine("union"))} data="union">Union</MenuRow>
                <MenuRow hint="⌥⇧S" onClick={() => (close(), actions.combine("subtract"))} data="subtract">Subtract</MenuRow>
                <MenuRow hint="⌥⇧I" onClick={() => (close(), actions.combine("intersect"))} data="intersect">Intersect</MenuRow>
                <MenuRow hint="⌥⇧X" onClick={() => (close(), actions.combine("exclude"))} data="exclude">Exclude</MenuRow>
                <div className="my-1 h-px bg-hairline" />
                <MenuRow hint="⌘E" onClick={() => (close(), actions.flatten())} data="flatten">Flatten</MenuRow>
              </div>
            )}
          </IconMenu>
        )}
        {fit && (
          <MiniButton title="Resize to fit its contents" onClick={() => void c.send(fit, `Resize ${single?.name || "frame"} to fit`)} data="resize-fit">
            <GFitFrame size={16} />
          </MiniButton>
        )}
      </div>
    </div>
  );
}

export function InspectorShell({ children, className }: { children: ReactNode; className?: string }) {
  return <div className={cx("flex h-full min-h-0 w-full flex-col", className)}>{children}</div>;
}
