// 4. Layer: opacity, blend mode (grouped menu) and visibility.

import { BLEND_GROUPS } from "../../../lib/design/inspectorRules";
import type { BlendMode } from "../../../lib/design/types";
import { IEye, IEyeOff } from "../../icons";
import { MiniButton, Menu, NumField, Section } from "../ui";
import { val, type Ctx } from "./shared";

export function LayerSection({ c }: { c: Ctx }) {
  const visible = val(c, (n) => n.visible !== false);
  return (
    <Section title="Layer" data="appearance">
      <div className="flex items-center gap-1.5">
        <NumField label="%" value={val(c, (n) => Math.round((n.opacity ?? 1) * 100))} min={0} max={100} className="w-[84px] shrink-0" onCommit={(v) => c.set({ opacity: v === 100 ? null : v / 100 }, "opacity")} title="Opacity" data="opacity" />
        <Menu<BlendMode>
          value={val(c, (n) => n.blend ?? "normal")}
          groups={BLEND_GROUPS.map((g) => ({ label: g.label, items: g.modes }))}
          onChange={(v) => c.set({ blend: v === "normal" ? null : v }, "blend mode")}
          className="min-w-0 flex-1"
          title="Blend mode"
          data="blend"
        />
        <MiniButton title={visible === false ? "Show the layer" : "Hide the layer"} onClick={() => c.set({ visible: visible === false ? null : false }, "visibility")} data="visible">
          {visible === false ? <IEyeOff size={14} /> : <IEye size={14} />}
        </MiniButton>
      </div>
    </Section>
  );
}
