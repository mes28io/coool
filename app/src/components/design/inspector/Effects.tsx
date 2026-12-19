// 7. Effects: drop shadow, inner shadow, layer blur, background blur; the effect style picker (when the file has effect
// styles) and "Create effect style" behind ⋯.

import { effectsOf } from "../../../lib/design/doc";
import { reorder, uniqueId } from "../../../lib/design/inspectorRules";
import type { Effect, EffectType } from "../../../lib/design/types";
import { ColorField } from "../ColorPicker";
import { AddButton, IconMenu, MenuRow, MinusButton, NumField, Section, Select } from "../ui";
import { IMore } from "../../icons";
import { EyeButton, Grip, listOf, MixedList, rowDrop, useReorder, type Ctx } from "./shared";

const TYPES: { value: EffectType; label: string }[] = [
  { value: "drop-shadow", label: "Drop shadow" },
  { value: "inner-shadow", label: "Inner shadow" },
  { value: "layer-blur", label: "Layer blur" },
  { value: "background-blur", label: "Background blur" },
];
const isBlur = (t: EffectType) => t === "layer-blur" || t === "background-blur";

export function EffectsSection({ c }: { c: Ctx }) {
  const { doc } = c;
  const { list, mixed } = listOf(c, (n) => effectsOf(doc, n));
  const style = c.nodes.every((n) => n.effectStyle === c.nodes[0].effectStyle) ? c.nodes[0].effectStyle : undefined;
  const styles = doc.styles.effects ?? [];
  // Editing an effect takes it off its style: the layer keeps its own copy.
  const write = (next: Effect[], what: string) => c.set({ effects: next.length ? next : null, effectStyle: null }, what);
  const edit = (i: number, p: Partial<Effect>) => write(list.map((e, k) => (k === i ? { ...e, ...p } : e)), "effect");
  const rp = useReorder(list.length, (from, to) => write(reorder(list, from, to), "effect order"));
  const createStyle = () => {
    const u = uniqueId("effect", styles.map((s) => s.id));
    void c.send([{ op: "style", kind: "effect", id: u.id, name: `Effect ${u.n}`, effects: list }, { op: "update", ids: c.ids, effectStyle: u.id, effects: null }], `Create effect style Effect ${u.n}`);
  };
  return (
    <Section
      title="Effects"
      data="effects"
      action={
        <>
          {list.length > 0 && !mixed && (
            <IconMenu title="More effect options" icon={<IMore size={16} />} data="effects-more">
              {(close) => (
                <div className="p-1">
                  <MenuRow onClick={() => (close(), createStyle())} data="create-effect-style">Create effect style</MenuRow>
                </div>
              )}
            </IconMenu>
          )}
          <AddButton title="Add an effect (a drop shadow)" onClick={() => write([...list, { type: "drop-shadow", x: 0, y: 4, blur: 12, spread: 0, color: "#00000040" }], "effect")} data="effect-add" />
        </>
      }
    >
      {mixed && <MixedList onUnify={() => write(list, "effect")} />}
      {!mixed &&
        list.map((e, i) => {
          const r = rp(i);
          return (
            <div key={i} className={rowDrop(r.over)} {...r.row} data-design-effect={i}>
              <div className="flex items-center gap-1">
                <Grip show={list.length > 1} {...r.handle} />
                <Select<EffectType> value={e.type} className="min-w-0 flex-1" options={TYPES} onChange={(v) => edit(i, isBlur(v) ? { type: v, x: undefined, y: undefined, spread: undefined, color: undefined } : { type: v, x: e.x ?? 0, y: e.y ?? 4, color: e.color ?? "#00000040" })} data="effect-type" />
                <EyeButton visible={e.visible !== false} what="effect" onChange={(v) => edit(i, { visible: v ? undefined : false })} />
                <MinusButton title="Remove this effect" onClick={() => write(list.filter((_, k) => k !== i), "effect")} />
              </div>
              {isBlur(e.type) ? (
                <NumField label="Blur" title="Blur radius" value={e.blur ?? 0} min={0} onCommit={(v) => edit(i, { blur: v })} data="effect-blur" className="[&_input]:!pl-[38px]" />
              ) : (
                <>
                  <div className="grid grid-cols-2 gap-2">
                    <NumField label="X" value={e.x ?? 0} onCommit={(v) => edit(i, { x: v })} data="effect-x" />
                    <NumField label="Y" value={e.y ?? 0} onCommit={(v) => edit(i, { y: v })} data="effect-y" />
                    <NumField label="B" title="Blur" value={e.blur ?? 0} min={0} onCommit={(v) => edit(i, { blur: v })} data="effect-blur" />
                    <NumField label="S" title="Spread" value={e.spread ?? 0} onCommit={(v) => edit(i, { spread: v })} data="effect-spread" />
                  </div>
                  <ColorField doc={doc} value={e.color ?? "#00000040"} allowNone={false} opacity onCommit={(v) => v && edit(i, { color: v })} data="effect-color" />
                </>
              )}
            </div>
          );
        })}
      {styles.length > 0 && (
        <div className="flex items-center gap-1.5" data-design-effect-style>
          <Select
            className="min-w-0 flex-1"
            value={mixed && !style ? undefined : (style ?? "")}
            options={[{ value: "", label: "No effect style" }, ...styles.map((s) => ({ value: s.id, label: s.name }))]}
            onChange={(v) => c.set({ effectStyle: v || null, effects: null }, "effect style")}
            title="An effect style is shared: change it once and every layer using it follows"
            data="effect-style"
          />
        </div>
      )}
    </Section>
  );
}
