// 10. Component: an instance's properties (variants as menus, booleans as switches, text as fields, instance-swap as a
// component picker), Go to main, Swap, Reset overrides, Detach; a component's or variant set's property definitions and
// members; and "Bind to property" for a layer inside a component.

import { useState } from "react";
import { pageOf as pageOfNode } from "../../../lib/design/doc";
import { addVariantProp, bindableProps, componentOf, freeVariantName, instanceProps, propDefs, renameVariantProp, setVariantValue, variantOptions } from "../../../lib/design/inspectorRules";
import type { DNode, PropDef } from "../../../lib/design/types";
import { setUi } from "../../../lib/design/store";
import { IComponent } from "../../icons";
import { Button } from "../../primitives";
import { AddButton, FieldRow, Help, MinusButton, PopButton, Section, Select, Switch, TextField } from "../ui";
import type { Ctx } from "./shared";

const comps = (c: Ctx) => Object.entries(c.doc.nodes).filter(([, n]) => n.type === "component" && !n.master);

export function ComponentSection({ c }: { c: Ctx }) {
  const { doc, single } = c;
  const id = c.ids[0];
  if (single?.type === "instance" && !single.master) return <InstanceBlock c={c} id={id} n={single} />;
  if (single?.master) {
    return (
      <Section title="Component" data="component">
        <Help>Part of an instance: what you change here is kept as an override of this instance.</Help>
        {single.overrides?.length ? (
          <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" onClick={() => void c.send([{ op: "reset", ids: [id] }], `Reset overrides of ${single.name || "layer"}`)}>
            Reset overrides
          </Button>
        ) : null}
      </Section>
    );
  }
  if (single && (single.type === "component" || single.type === "variants")) return <DefinitionBlock c={c} id={id} n={single} />;
  const bind = single && componentOf(doc, id) && single.type !== "component" ? <BindBlock c={c} id={id} n={single} /> : null;
  if (bind) return bind;
  if (c.nodes.every((n) => (n.type === "frame" || n.type === "group") && !n.master)) {
    return (
      <Section title="Component" data="component">
        <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" title="Turn into a component other frames can reuse (⌥⌘K)" onClick={c.actions.makeComponent} data-design-make-component>
          <IComponent size={14} /> Make component
        </Button>
        <Help>Reuse it as instances; change the component and every instance follows.</Help>
      </Section>
    );
  }
  return null;
}

function InstanceBlock({ c, id, n }: { c: Ctx; id: string; n: DNode }) {
  const { doc } = c;
  const comp = n.component ? doc.nodes[n.component] : null;
  const rows = instanceProps(doc, n);
  const overridden: { id: string; name: string; props: string[] }[] = [];
  const walk = (cid: string) => {
    for (const k of doc.nodes[cid]?.children ?? []) {
      const ch = doc.nodes[k];
      if (!ch) continue;
      if (ch.overrides?.length) overridden.push({ id: k, name: ch.name || ch.type, props: ch.overrides });
      walk(k);
    }
  };
  walk(id);
  const own = n.overrides?.length ? [{ id, name: n.name || "Instance", props: n.overrides }] : [];
  const list = [...own, ...overridden];
  const goMain = () => {
    if (!comp || !n.component) return;
    const pg = pageOfNode(doc, n.component);
    if (pg) setUi(c.panelKey, { page: pg, selection: [n.component] });
    else c.actions.select([n.component]);
    requestAnimationFrame(() => c.actions.fit([n.component!]));
  };
  const swapTo = (to: string) => void c.send([{ op: "swap", ids: [id], component: to }], `Swap ${n.name || "instance"} to ${doc.nodes[to]?.name ?? "component"}`);
  return (
    <Section title="Component" data="component">
      <button type="button" disabled={!comp} onClick={goMain} className="flex h-7 items-center gap-2 rounded-[7px] px-1.5 text-left text-[12px] text-fg hover:bg-hover disabled:opacity-60" title="Go to the main component" data-design-go-main>
        <IComponent size={14} className="shrink-0 text-[var(--presence-1)]" />
        <span className="min-w-0 flex-1 truncate">{comp?.name ?? "Component not found"}</span>
        <span className="text-[10.5px] text-faint">Go to main</span>
      </button>
      {rows.length > 0 && (
        <div className="flex flex-col gap-1.5" data-design-props>
          {rows.map((r) => (
            <FieldRow key={r.name} label={r.name} title={r.isDefault ? `${r.name}: the component's default` : `${r.name}: changed on this instance`}>
              {r.type === "variant" && <Select className="w-full" value={String(r.value ?? "")} options={(r.options ?? []).map((o) => ({ value: o, label: o }))} onChange={(v) => c.set({ props: { [r.name]: v } }, `property ${r.name}`)} data={`prop-${r.name}`} />}
              {r.type === "boolean" && <Switch checked={r.value === true} onChange={(v) => c.set({ props: { [r.name]: v } }, `property ${r.name}`)} data={`prop-${r.name}`} />}
              {r.type === "text" && <TextField value={typeof r.value === "string" ? r.value : ""} onCommit={(t) => c.set({ props: { [r.name]: t } }, `property ${r.name}`)} data={`prop-${r.name}`} />}
              {r.type === "instance" && (
                <Select
                  className="w-full"
                  value={typeof r.value === "string" ? r.value : ""}
                  options={[{ value: "", label: "None" }, ...comps(c).map(([k, x]) => ({ value: k, label: x.name || k }))]}
                  onChange={(v) => c.set({ props: { [r.name]: v || null } }, `property ${r.name}`)}
                  data={`prop-${r.name}`}
                />
              )}
              {!r.isDefault && <button type="button" title="Back to the component's value" className="h-5 shrink-0 rounded px-1 text-[10.5px] text-faint hover:bg-hover hover:text-fg" onClick={() => c.set({ props: { [r.name]: null } }, `property ${r.name}`)}>Reset</button>}
            </FieldRow>
          ))}
        </div>
      )}
      {list.length > 0 ? (
        <div className="flex flex-col gap-0.5" data-design-overrides={list.length}>
          <div className="text-[11px] text-faint">Changed from the component</div>
          {list.map((o) => (
            <div key={o.id} className="flex items-baseline gap-2 px-1 text-[11.5px]">
              <span className="min-w-0 truncate text-dim">{o.name}</span>
              <span className="min-w-0 flex-1 truncate text-faint">{o.props.join(", ")}</span>
            </div>
          ))}
        </div>
      ) : (
        <Help>Same as the component. Changes you make here become overrides of this instance only.</Help>
      )}
      <div className="grid grid-cols-3 gap-1.5">
        <PopButton
          width={208}
          title="Swap this instance for another component"
          data="swap"
          triggerClassName="inline-flex h-7 w-full items-center justify-center rounded-[8px] border border-line px-2 text-[12px] font-medium text-fg hover:bg-hover"
          trigger={<span>Swap</span>}
        >
          {(close) => (
            <div className="max-h-[260px] overflow-auto p-1" data-design-swap-list>
              {comps(c).length === 0 && <div className="px-2 py-3 text-[11.5px] text-faint">No components in this design yet.</div>}
              {comps(c).map(([k, x]) => (
                <button key={k} type="button" onClick={() => (close(), swapTo(k))} className="flex h-7 w-full items-center gap-2 rounded-[7px] px-2 text-left text-[12px] hover:bg-hover">
                  <IComponent size={13} className="shrink-0 text-[var(--presence-1)]" />
                  <span className="min-w-0 flex-1 truncate">{x.name || k}</span>
                  {k === n.component && <span className="text-[10.5px] text-faint">Current</span>}
                </button>
              ))}
            </div>
          )}
        </PopButton>
        <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" disabled={list.length === 0} onClick={() => void c.send([{ op: "reset", ids: [id] }], `Reset overrides of ${n.name || "instance"}`)} data-design-reset>
          Reset
        </Button>
        <Button variant="outline" className="!h-[28px] !px-2 !text-[12px]" title="Turn this instance into a plain frame" onClick={() => void c.send([{ op: "detach", ids: [id] }], `Detach ${n.name || "instance"}`)} data-design-detach>
          Detach
        </Button>
      </div>
    </Section>
  );
}

const TYPE_OPTS = [{ value: "boolean", label: "Boolean" }, { value: "text", label: "Text" }, { value: "instance", label: "Instance swap" }] as { value: PropDef["type"]; label: string }[];

function DefinitionBlock({ c, id, n }: { c: Ctx; id: string; n: DNode }) {
  const { doc } = c;
  const defs = propDefs(n).filter(([, d]) => d.type !== "variant");
  const setNode = n.type === "variants" ? n : doc.nodes[n.parent]?.type === "variants" ? doc.nodes[n.parent] : null;
  const setId = n.type === "variants" ? id : n.type === "component" && setNode ? n.parent : null;
  const opts = setId ? variantOptions(doc, setId) : {};
  const members = setNode ? (setNode.children ?? []).map((k) => ({ id: k, n: doc.nodes[k] })).filter((m) => m.n) : [];
  const add = () => {
    let k = 1;
    while (n.props && `Property ${k}` in n.props) k++;
    c.set({ props: { [`Property ${k}`]: { type: "boolean", default: false } } }, "property");
  };
  const edit = (name: string, def: PropDef, newName = name) => c.set({ props: { ...(newName !== name ? { [name]: null } : {}), [newName]: def } }, `property ${newName}`);
  return (
    <Section title={n.type === "variants" ? "Variant set" : "Component"} data="component" count={defs.length} action={<AddButton title="Add a property" onClick={add} data="prop-add" />}>
      <Help>{n.type === "variants" ? "A set of variants: instances pick one by its property values." : "The main component: every instance follows it."}</Help>
      {setId && <VariantEditor c={c} setId={setId} memberId={n.type === "component" ? id : null} opts={opts} />}
      {members.length > 0 && (
        <div className="flex flex-col gap-0.5" data-design-variants>
          {members.map((m) => (
            <button key={m.id} type="button" onClick={() => c.actions.select([m.id])} className="flex h-6 items-center gap-2 rounded-[6px] px-1 text-left text-[11.5px] text-dim hover:bg-hover hover:text-fg" title={`Select ${m.n.name || m.id}`}>
              <IComponent size={12} className="shrink-0 text-[var(--presence-1)]" />
              <span className="min-w-0 flex-1 truncate">{Object.entries(m.n.variant ?? {}).map(([k, v]) => `${k}=${v}`).join(", ") || m.n.name || m.id}</span>
            </button>
          ))}
        </div>
      )}
      {defs.map(([name, d]) => (
        <div key={name} className="flex flex-col gap-1.5 rounded-[7px] border border-hairline p-1.5" data-design-propdef={name}>
          <div className="flex items-center gap-1.5">
            <TextField value={name} onCommit={(t) => t.trim() && t.trim() !== name && edit(name, d, t.trim())} className="min-w-0 flex-1" />
            <Select<PropDef["type"]> value={d.type} options={TYPE_OPTS} onChange={(t) => edit(name, { type: t, default: t === "boolean" ? false : t === "text" ? "" : undefined })} className="w-[104px] shrink-0" />
            <MinusButton title="Remove this property" onClick={() => c.set({ props: { [name]: null } }, "property")} />
          </div>
          <FieldRow label="Default">
            {d.type === "boolean" && <Switch checked={d.default === true} onChange={(v) => edit(name, { ...d, default: v })} />}
            {d.type === "text" && <TextField value={typeof d.default === "string" ? d.default : ""} onCommit={(t) => edit(name, { ...d, default: t })} />}
            {d.type === "instance" && (
              <Select className="w-full" value={typeof d.default === "string" ? d.default : ""} options={[{ value: "", label: "None" }, ...comps(c).map(([k, x]) => ({ value: k, label: x.name || k }))]} onChange={(v) => edit(name, { type: "instance", ...(v ? { default: v } : {}) })} />
            )}
          </FieldRow>
        </div>
      ))}
      {defs.length === 0 && <Help>Add a property (a switch, text or a swappable component) and bind layers inside to it.</Help>}
      {n.type === "component" && (
        <Button
          variant="outline"
          className="!h-[28px] !px-2 !text-[12px]"
          onClick={() => {
            const p = doc.nodes[n.parent] ? { x: n.x, y: n.y + n.h + 40 } : { x: n.x + n.w + 40, y: n.y };
            const iid = `instance-${Math.floor(Math.random() * 36 ** 5).toString(36).padStart(5, "0")}`;
            void c.send([{ op: "instance", component: id, parent: n.parent, x: p.x, y: p.y, id: iid }], `Add an instance of ${n.name || "component"}`).then((ok) => ok && c.actions.select([iid]));
          }}
        >
          Create an instance
        </Button>
      )}
    </Section>
  );
}

const NEW_VALUE = "__new-value__";

/** The variant properties of a set: rename or add a property across the set, and (with a member selected) edit its values. */
function VariantEditor({ c, setId, memberId, opts }: { c: Ctx; setId: string; memberId: string | null; opts: Record<string, string[]> }) {
  const [err, setErr] = useState<string | null>(null);
  const [fresh, setFresh] = useState<string | null>(null);
  const member = memberId ? c.doc.nodes[memberId] : null;
  const run = (r: ReturnType<typeof setVariantValue>, label: string) => {
    if (!r.ok) return setErr(r.error);
    setErr(null);
    setFresh(null);
    if (r.ops.length) void c.send(r.ops as never, label);
  };
  const add = () => run(addVariantProp(c.doc, setId, freeVariantName(c.doc, setId), "Default"), "Add a variant property");
  return (
    <div className="flex flex-col gap-1.5" data-variant-edit={memberId ?? setId}>
      <div className="flex items-center justify-between">
        <div className="text-[11px] text-faint">Variant properties</div>
        <AddButton title="Add a variant property to every member" onClick={add} data="variant-add" />
      </div>
      {Object.entries(opts).map(([k, values]) => {
        const cur = member?.variant?.[k] ?? "";
        const adding = fresh === k;
        return (
          <div key={k} className="flex items-center gap-1.5" data-variant-prop={k}>
            <TextField className="w-[84px] shrink-0" value={k} data={`variant-name-${k}`} title="Rename this property on every member" onCommit={(t) => t.trim() !== k && run(renameVariantProp(c.doc, setId, k, t), `Rename variant property ${k}`)} />
            {member &&
              (adding ? (
                <TextField className="min-w-0 flex-1" value="" placeholder="New value" data={`variant-new-${k}`} onCommit={(t) => (t.trim() ? run(setVariantValue(c.doc, memberId!, k, t), `Variant ${k} of ${member.name || "component"}`) : setFresh(null))} />
              ) : (
                <Select
                  className="min-w-0 flex-1"
                  value={cur}
                  options={[...values.map((v) => ({ value: v, label: v })), { value: NEW_VALUE, label: "New value…" }]}
                  data={`variant-value-${k}`}
                  onChange={(v) => (v === NEW_VALUE ? (setErr(null), setFresh(k)) : run(setVariantValue(c.doc, memberId!, k, v), `Variant ${k} of ${member.name || "component"}`))}
                />
              ))}
            {!member && <span className="min-w-0 flex-1 truncate px-1 text-[11.5px] text-fg">{values.join(", ")}</span>}
          </div>
        );
      })}
      {err && <div className="text-[11px] text-[var(--status-error,#ff453a)]" role="alert" data-variant-error>{err}</div>}
    </div>
  );
}

function BindBlock({ c, id, n }: { c: Ctx; id: string; n: DNode }) {
  const kinds: ("text" | "visible" | "component")[] = [...(n.type === "text" ? (["text"] as const) : []), "visible", ...(n.type === "instance" ? (["component"] as const) : [])];
  const label = { text: "Text", visible: "Visible", component: "Component" };
  return (
    <Section title="Bind to property" data="component-bind" hint={null}>
      {kinds.map((k) => {
        const names = bindableProps(c.doc, id, k);
        const cur = n.bind?.[k];
        return (
          <FieldRow key={k} label={label[k]}>
            <Select
              className="w-full"
              value={cur ?? ""}
              options={[{ value: "", label: names.length ? "Not bound" : "No matching property" }, ...names.map((x) => ({ value: x, label: x })), ...(cur && !names.includes(cur) ? [{ value: cur, label: `${cur} (missing)` }] : [])]}
              onChange={(v) => c.set({ bind: { [k]: v || null } }, `binding of ${label[k].toLowerCase()}`)}
              data={`bind-${k}`}
              title={`Drive this layer's ${label[k].toLowerCase()} from a component property`}
            />
          </FieldRow>
        );
      })}
      <Help>Instances set the property; this layer follows it.</Help>
    </Section>
  );
}
