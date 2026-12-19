// 4. Appearance: opacity and corner radius side by side; the eye (visibility) and the blend droplet in the header;
// independent corners and corner smoothing behind the corners button.

import { BLEND_GROUPS } from "../../../lib/design/inspectorRules";
import type { BlendMode } from "../../../lib/design/types";
import { IEye, IEyeOff } from "../../icons";
import { GCorners, GDrop, GOpacity, GRadius } from "../glyphs";
import { IconMenu, MenuRow, MiniButton, NumField, Section, SubLabel } from "../ui";
import { val, type Ctx } from "./shared";

const SMOOTHING: { v: number; label: string; hint?: string }[] = [
  { v: 0, label: "No smoothing" },
  { v: 0.6, label: "iOS", hint: "60%" },
  { v: 1, label: "Full", hint: "100%" },
];

export function AppearanceSection({ c, roundable }: { c: Ctx; roundable: boolean }) {
  const visible = val(c, (n) => n.visible !== false);
  const blend = val(c, (n) => n.blend ?? "normal");
  const arr = c.nodes.every((n) => Array.isArray(n.radius));
  const cur = c.nodes[0].radius;
  const one = (n: { radius?: number | number[] }) => (Array.isArray(n.radius) ? n.radius : (n.radius ?? 0));
  const r = val(c, one);
  const four = (n: number): [number, number, number, number] => [n, n, n, n];
  const smooth = val(c, (n) => n.smoothing ?? 0);
  return (
    <Section
      title="Appearance"
      data="appearance"
      action={
        <>
          <MiniButton title={visible === false ? "Show the layer" : "Hide the layer"} onClick={() => c.set({ visible: visible === false ? null : false }, "visibility")} data="visible">
            {visible === false ? <IEyeOff size={16} /> : <IEye size={16} />}
          </MiniButton>
          <IconMenu title={`Blend mode: ${blend ?? "Mixed"}`} icon={<GDrop size={16} />} active={!!blend && blend !== "normal"} data="blend" width={200}>
            {(close) => (
              <div className="max-h-[340px] overflow-auto p-1" role="menu">
                {BLEND_GROUPS.map((g, gi) => (
                  <div key={gi} className={gi > 0 ? "mt-1 border-t border-hairline pt-1" : undefined}>
                    {g.modes.map((m) => (
                      <MenuRow key={m.value} checked={m.value === blend} onClick={() => (close(), c.set({ blend: m.value === "normal" ? null : (m.value as BlendMode) }, "blend mode"))} data={`blend-${m.value}`}>
                        {m.label}
                      </MenuRow>
                    ))}
                  </div>
                ))}
              </div>
            )}
          </IconMenu>
        </>
      }
    >
      <div className={roundable ? "grid grid-cols-[1fr_1fr_28px] items-end gap-2" : "grid grid-cols-2 gap-2"}>
        <div className="flex min-w-0 flex-col gap-2">
          <SubLabel>Opacity</SubLabel>
          <NumField label={<GOpacity size={14} />} suffix="%" value={val(c, (n) => Math.round((n.opacity ?? 1) * 100))} min={0} max={100} onCommit={(v) => c.set({ opacity: v === 100 ? null : v / 100 }, "opacity")} title="Opacity" data="opacity" />
        </div>
        {roundable && (
          <>
            <div className="flex min-w-0 flex-col gap-2">
              <SubLabel>Corner radius</SubLabel>
              <NumField label={<GRadius size={14} />} title={arr ? "Corners differ: set each below" : "Corner radius"} value={arr ? undefined : (r as number | undefined)} placeholder={arr ? "Mixed" : undefined} min={0} onCommit={(v) => c.set({ radius: v === 0 ? null : v }, "radius")} data="radius" />
            </div>
            <IconMenu title="Corners: each on its own, smoothing" icon={<GCorners size={16} />} active={arr || (smooth ?? 0) > 0} data="radius-expand" width={200}>
              {(close) => (
                <div className="p-1" role="menu">
                  <MenuRow checked={arr} onClick={() => (close(), c.set({ radius: arr ? (Array.isArray(cur) ? cur[0] : 0) : four(typeof cur === "number" ? cur : 0) }, "radius"))} data="radius-independent">
                    Independent corners
                  </MenuRow>
                  <div className="my-1 h-px bg-hairline" />
                  <div className="px-2 pb-0.5 pt-1 text-[10.5px] font-medium text-faint" title="0% is a plain circle arc, 60% is the continuous curve of iOS icons">Corner smoothing</div>
                  {SMOOTHING.map((s) => (
                    <MenuRow key={s.v} checked={smooth === s.v} hint={s.hint} onClick={() => (close(), c.set({ smoothing: s.v === 0 ? null : s.v }, "corner smoothing"))} data={`smoothing-${s.v}`}>
                      {s.label}
                    </MenuRow>
                  ))}
                </div>
              )}
            </IconMenu>
          </>
        )}
      </div>
      {roundable && arr && Array.isArray(cur) && (
        <div className="grid grid-cols-2 gap-2" data-design-corners>
          {(["TL", "TR", "BL", "BR"] as const).map((l) => {
            const i = { TL: 0, TR: 1, BR: 2, BL: 3 }[l];
            return (
              <NumField
                key={l}
                label={l}
                title={`Radius ${l}`}
                value={(Array.isArray(r) ? r[i] : undefined) ?? undefined}
                min={0}
                onCommit={(v) => {
                  const n = [...cur] as [number, number, number, number];
                  n[i] = v;
                  c.set({ radius: n }, "radius");
                }}
                data={`radius-${l.toLowerCase()}`}
              />
            );
          })}
        </div>
      )}
    </Section>
  );
}
