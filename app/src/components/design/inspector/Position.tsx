// Position: alignment (two strips of three) when there is something to align to (several layers, or a layer inside a
// frame), X / Y (with the reason and a way out when auto-layout places the layer), and rotation only when a layer is
// turned or the person asks for it from ⋯ (Rotate 90° and distribute live there too).

import { IAlignBottom, IAlignHCenter, IAlignLeft, IAlignRight, IAlignTop, IAlignVCenter, IDistH, IDistV, IMore } from "../../icons";
import { normaliseAngle } from "../../../lib/design/rotate";
import { GAngle, GRotate } from "../glyphs";
import { useState } from "react";
import { IconMenu, MenuRow, NumField, Section, Strip } from "../ui";
import { every, val, type Ctx } from "./shared";

export function PositionSection({ c }: { c: Ctx }) {
  const { nodes, actions, set, single } = c;
  const parentLayout = every(c, (n) => !!c.doc.nodes[n.parent]?.layout);
  const placed = !parentLayout || every(c, (n) => !!n.absolute);
  const inFrame = (s: string) => (single ? `${s} in its frame` : s);
  const why = placed ? "Position in its parent" : "Auto-layout places this layer: choose Ignore auto-layout under Layout ⋯ to place it by hand";
  const turned = nodes.some((n) => (n.rotation ?? 0) !== 0);
  const [rotOpen, setRotOpen] = useState(false);
  const showRot = turned || rotOpen;
  // Aligning one top-level layer has nothing to line up with.
  const alignable = nodes.length > 1 || nodes.some((n) => !!c.doc.nodes[n.parent]);
  const rotate90 = () => void c.send(nodes.map((n, i) => ({ op: "update", ids: [c.ids[i]], rotation: normaliseAngle((n.rotation ?? 0) + 90) })), `Rotate ${nodes.length === 1 ? (nodes[0].name || "layer") : `${nodes.length} layers`}`);
  return (
    <Section
      title="Position"
      data="position"
      action={
        <IconMenu title="Distribute and rotate" icon={<IMore size={16} />} data="distribute">
          {(close) => (
            <div className="p-1">
              <MenuRow disabled={nodes.length < 3} onClick={() => (close(), actions.distribute("h"))} hint={nodes.length < 3 ? "3+ layers" : undefined}>
                <span className="inline-flex items-center gap-2"><IDistH size={14} /> Space evenly across</span>
              </MenuRow>
              <MenuRow disabled={nodes.length < 3} onClick={() => (close(), actions.distribute("v"))} hint={nodes.length < 3 ? "3+ layers" : undefined}>
                <span className="inline-flex items-center gap-2"><IDistV size={14} /> Space evenly down</span>
              </MenuRow>
              <div className="my-1 h-px bg-hairline" />
              <MenuRow onClick={() => (close(), rotate90())} data="rotate90-menu">
                <span className="inline-flex items-center gap-2"><GRotate size={14} /> Rotate 90° clockwise</span>
              </MenuRow>
              <MenuRow checked={showRot} disabled={turned} onClick={() => (close(), setRotOpen((v) => !v))} data="rotation-show">
                <span className="inline-flex items-center gap-2"><GAngle size={14} /> Rotation</span>
              </MenuRow>
            </div>
          )}
        </IconMenu>
      }
    >
      {alignable && (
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
      )}
      <div className="grid grid-cols-2 gap-2">
        <NumField label="X" value={val(c, (n) => n.x)} disabled={!placed} onCommit={(v) => set({ x: v }, "position")} data="x" title={why} />
        <NumField label="Y" value={val(c, (n) => n.y)} disabled={!placed} onCommit={(v) => set({ y: v }, "position")} data="y" title={why} />
      </div>
      {!placed && (
        <div className="-mt-0.5 flex items-center justify-between gap-2 text-[11px] text-faint" data-design-auto-placed>
          <span className="min-w-0 truncate">Auto-layout places {nodes.length === 1 ? "this layer" : "these layers"}</span>
          <button type="button" tabIndex={-1} className="shrink-0 rounded-[5px] px-1 text-dim hover:bg-hover hover:text-fg" title="Ignore auto-layout: place it by hand" onClick={() => set({ absolute: true }, "layout")} data-design-place-by-hand>
            Place by hand
          </button>
        </div>
      )}
      {showRot && (
      <div className="grid grid-cols-2 gap-2" data-design-rotation>
        <NumField label={<GAngle size={14} aria-label="Rotation" />} suffix="°" value={val(c, (n) => n.rotation ?? 0)} step={1} onCommit={(v) => set({ rotation: normaliseAngle(v) }, "rotation")} data="rotation" title="Rotation in degrees, clockwise, about the layer's centre" />
        <Strip data="rotate" items={[{ key: "r90", title: "Rotate 90° clockwise", icon: <GRotate size={16} />, onClick: rotate90, data: "rotate90" }]} />
      </div>
      )}
    </Section>
  );
}
