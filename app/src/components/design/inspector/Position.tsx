// Position: alignment (two strips of three, distribute behind ⋯), X / Y, and rotation with Rotate 90°.

import { IAlignBottom, IAlignHCenter, IAlignLeft, IAlignRight, IAlignTop, IAlignVCenter, IDistH, IDistV, IMore } from "../../icons";
import { normaliseAngle } from "../../../lib/design/rotate";
import { GAngle, GRotate } from "../glyphs";
import { IconMenu, MenuRow, NumField, Section, Strip, SubLabel } from "../ui";
import { every, val, type Ctx } from "./shared";

export function PositionSection({ c }: { c: Ctx }) {
  const { nodes, actions, set, single } = c;
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  const placed = !parentLayout || every(c, (n) => !!n.absolute);
  const inFrame = (s: string) => (single ? `${s} in its frame` : s);
  const why = placed ? "Position in its parent" : "Auto-layout places this layer: choose Ignore auto-layout under Layout ⋯ to place it by hand";
  const rotate90 = () => void c.send(nodes.map((n, i) => ({ op: "update", ids: [c.ids[i]], rotation: normaliseAngle((n.rotation ?? 0) + 90) })), `Rotate ${nodes.length === 1 ? (nodes[0].name || "layer") : `${nodes.length} layers`}`);
  return (
    <Section
      title="Position"
      data="position"
      action={
        <IconMenu title="Distribute" icon={<IMore size={16} />} data="distribute">
          {(close) => (
            <div className="p-1">
              <MenuRow disabled={nodes.length < 3} onClick={() => (close(), actions.distribute("h"))} hint={nodes.length < 3 ? "3+ layers" : undefined}>
                <span className="inline-flex items-center gap-2"><IDistH size={14} /> Space evenly across</span>
              </MenuRow>
              <MenuRow disabled={nodes.length < 3} onClick={() => (close(), actions.distribute("v"))} hint={nodes.length < 3 ? "3+ layers" : undefined}>
                <span className="inline-flex items-center gap-2"><IDistV size={14} /> Space evenly down</span>
              </MenuRow>
            </div>
          )}
        </IconMenu>
      }
    >
      <SubLabel>Alignment</SubLabel>
      <div className="grid grid-cols-2 gap-2" data-design-align>
        <Strip
          data="align-h"
          items={[
            { key: "l", title: inFrame("Align left"), icon: <IAlignLeft size={16} />, onClick: () => actions.align("left") },
            { key: "c", title: inFrame("Align centre horizontally"), icon: <IAlignHCenter size={16} />, onClick: () => actions.align("hcenter") },
            { key: "r", title: inFrame("Align right"), icon: <IAlignRight size={16} />, onClick: () => actions.align("right") },
          ]}
        />
        <Strip
          data="align-v"
          items={[
            { key: "t", title: inFrame("Align top"), icon: <IAlignTop size={16} />, onClick: () => actions.align("top") },
            { key: "m", title: inFrame("Align centre vertically"), icon: <IAlignVCenter size={16} />, onClick: () => actions.align("vcenter") },
            { key: "b", title: inFrame("Align bottom"), icon: <IAlignBottom size={16} />, onClick: () => actions.align("bottom") },
          ]}
        />
      </div>
      <SubLabel className="mt-1">Position</SubLabel>
      <div className="grid grid-cols-2 gap-2">
        <NumField label="X" value={val(c, (n) => n.x)} disabled={!placed} onCommit={(v) => set({ x: v }, "position")} data="x" title={why} />
        <NumField label="Y" value={val(c, (n) => n.y)} disabled={!placed} onCommit={(v) => set({ y: v }, "position")} data="y" title={why} />
      </div>
      <SubLabel className="mt-1">Rotation</SubLabel>
      <div className="grid grid-cols-2 gap-2" data-design-rotation>
        <NumField label={<GAngle size={14} aria-label="Rotation" />} suffix="°" value={val(c, (n) => n.rotation ?? 0)} step={1} onCommit={(v) => set({ rotation: normaliseAngle(v) }, "rotation")} data="rotation" title="Rotation in degrees, clockwise, about the layer's centre" />
        <Strip data="rotate" items={[{ key: "r90", title: "Rotate 90° clockwise", icon: <GRotate size={16} />, onClick: rotate90, data: "rotate90" }]} />
      </div>
    </Section>
  );
}
