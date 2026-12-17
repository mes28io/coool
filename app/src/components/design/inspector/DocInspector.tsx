// Nothing selected: the document's colour, text, effect and grid styles, its variables (collections with modes as
// columns and variables as rows), and its components.

import { css, pageOf as pageOfNode } from "../../../lib/design/doc";
import { uniqueId, WEIGHT_NAMES } from "../../../lib/design/inspectorRules";
import { setUi } from "../../../lib/design/store";
import type { Collection, ColorStyle, Doc, TextStyle, Var } from "../../../lib/design/types";
import { IComponent, IPlus, ITrash } from "../../icons";
import { cx } from "../../primitives";
import type { Actions } from "../actions";
import { ColorBody, ColorField, Swatch } from "../ColorPicker";
import { AddButton, Help, MiniButton, NumField, PopButton, Section, Select, Switch, TextField } from "../ui";

type Send = (ops: Record<string, unknown>[], label: string) => void;

export function DocInspector({ panelKey, actions, doc }: { panelKey: string; actions: Actions; doc: Doc }) {
  const colors = doc.styles.colors ?? [];
  const texts = doc.styles.text ?? [];
  const fx = doc.styles.effects ?? [];
  const grids = doc.styles.grids ?? [];
  const comps = Object.entries(doc.nodes).filter(([, n]) => n.type === "component" && !n.master);
  const send: Send = (ops, label) => void actions.send(ops.map((o) => ({ op: "style", ...o })) as never, label);
  return (
    <div className="flex h-full min-h-0 flex-col overflow-y-auto" data-design-inspector-body="document">
      <Section title="Colour styles" data="color-styles" count={colors.length} action={<AddButton title="Add a colour style" onClick={() => { const u = uniqueId("colour", colors.map((c) => c.id)); send([{ kind: "color", id: u.id, name: `Colour ${u.n}`, value: "#2F6BFF" }], "Add a colour style"); }} />}>
        {colors.length === 0 ? <EmptyNote text="Colour styles name a colour once and use it anywhere: change the style and everything using it follows." action="Add a colour style" onAction={() => send([{ kind: "color", id: "primary", name: "Primary", value: "#2F6BFF" }], "Add a colour style")} /> : colors.map((c) => <ColorStyleRow key={c.id} c={c} doc={doc} onSend={send} />)}
      </Section>
      <Section title="Text styles" data="text-styles" count={texts.length} action={<AddButton title="Add a text style" onClick={() => { const u = uniqueId("text", texts.map((c) => c.id)); send([{ kind: "text", id: u.id, name: `Text ${u.n}`, font: { family: "system-ui", size: 16, weight: 400 } }], "Add a text style"); }} />}>
        {texts.length === 0 ? <EmptyNote text="Text styles keep font, size and weight together. Select a text layer to create one from it." action="Add a text style" onAction={() => send([{ kind: "text", id: "body", name: "Body", font: { family: "system-ui", size: 16, weight: 400 } }], "Add a text style")} /> : texts.map((t) => <TextStyleRow key={t.id} t={t} onSend={send} />)}
      </Section>
      {(fx.length > 0 || grids.length > 0) && (
        <Section title="Effect and grid styles" data="shared-styles" count={fx.length + grids.length}>
          {fx.map((s) => (
            <StyleName key={`e${s.id}`} kind="effect" id={s.id} name={s.name} note={`${s.effects.length} effect${s.effects.length === 1 ? "" : "s"}`} onSend={send} />
          ))}
          {grids.map((s) => (
            <StyleName key={`g${s.id}`} kind="grid" id={s.id} name={s.name} note={`${s.grids.length} grid${s.grids.length === 1 ? "" : "s"}`} onSend={send} />
          ))}
          <Help>Select a layer and use "Create style" in Effects or Layout grid to add more.</Help>
        </Section>
      )}
      <VariablesSection doc={doc} actions={actions} />
      <Section title="Components" data="components" count={comps.length}>
        {comps.length === 0 ? (
          <Help>None yet. Select a frame and press ⌥⌘K to make it a component you can reuse.</Help>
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
              className="flex h-7 items-center gap-2 rounded-[7px] px-1.5 text-left text-[12px] text-dim hover:bg-hover hover:text-fg"
            >
              <IComponent size={14} className="shrink-0 text-[var(--presence-1)]" />
              <span className="min-w-0 flex-1 truncate">{n.name || id}</span>
            </button>
          ))
        )}
      </Section>
      <div className="px-3 pb-4 pt-2 text-[11px] leading-snug text-faint">Select a layer to edit it here.</div>
    </div>
  );
}

function EmptyNote({ text, action, onAction }: { text: string; action: string; onAction: () => void }) {
  return (
    <div className="flex flex-col items-start gap-1.5">
      <Help>{text}</Help>
      <button type="button" onClick={onAction} className="-ml-1 inline-flex h-7 items-center gap-1 rounded-[6px] px-1.5 text-[11.5px] font-medium text-dim hover:bg-hover hover:text-fg">
        <IPlus size={12} /> {action}
      </button>
    </div>
  );
}

function StyleName({ kind, id, name, note, onSend }: { kind: "effect" | "grid"; id: string; name: string; note: string; onSend: Send }) {
  return (
    <div className="flex items-center gap-1" data-design-style-row={`${kind}-${id}`}>
      <TextField value={name} onCommit={(t) => t.trim() && onSend([{ kind, id, name: t.trim() }], `Rename ${name}`)} className="!bg-transparent px-1 font-medium" />
      <span className="shrink-0 text-[10.5px] text-faint">{note}</span>
      <MiniButton title={`Delete ${name}: layers using it keep a copy`} onClick={() => onSend([{ kind, id, delete: true }], `Delete ${name}`)}>
        <ITrash size={13} />
      </MiniButton>
    </div>
  );
}

function ColorStyleRow({ c, doc, onSend }: { c: ColorStyle; doc: Doc; onSend: Send }) {
  return (
    <div className="flex flex-col gap-1" data-design-color-style={c.id}>
      <div className="flex items-center gap-1">
        <TextField value={c.name} onCommit={(t) => t.trim() && onSend([{ kind: "color", id: c.id, name: t.trim() }], `Rename ${c.name}`)} className="!bg-transparent px-1 font-medium" />
        <MiniButton title={`Delete ${c.name}: layers using it keep its colour`} onClick={() => onSend([{ kind: "color", id: c.id, delete: true }], `Delete ${c.name}`)}>
          <ITrash size={13} />
        </MiniButton>
      </div>
      <ColorFieldPlain doc={doc} value={c.value} onCommit={(v) => onSend([{ kind: "color", id: c.id, value: v }], `Change ${c.name}`)} />
    </div>
  );
}

/** A colour style's own value: no styles or variables inside a style. */
function ColorFieldPlain({ doc, value, onCommit }: { doc: Doc; value: string; onCommit: (v: string) => void }) {
  return <ColorField doc={doc} value={value} allowNone={false} opacity onCommit={(v) => v && onCommit(v)} />;
}

function TextStyleRow({ t, onSend }: { t: TextStyle; onSend: Send }) {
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
        <Select value={String(font.weight ?? 400)} options={Object.entries(WEIGHT_NAMES).map(([w, l]) => ({ value: w, label: l }))} onChange={(v) => put({ weight: Number(v) })} title="Weight" />
      </div>
    </div>
  );
}

// ---------- variables ----------

const slug = (s: string) => s.trim().toLowerCase().replace(/[^a-z0-9_-]+/g, "-").replace(/^-+|-+$/g, "") || "mode";
const TYPES = [{ value: "color", label: "Colour" }, { value: "number", label: "Number" }, { value: "string", label: "Text" }, { value: "boolean", label: "Boolean" }] as { value: Var["type"]; label: string }[];
const blank = (t: Var["type"]): unknown => (t === "color" ? "#808080" : t === "number" ? 0 : t === "boolean" ? false : "");

function VariablesSection({ doc, actions }: { doc: Doc; actions: Actions }) {
  const cols = doc.variables ?? [];
  const send = (ops: Record<string, unknown>[], label: string) => void actions.send(ops.map((o) => ({ op: "variable", ...o })) as never, label);
  const allVars = cols.flatMap((c) => c.vars.map((v) => v.id));
  return (
    <Section
      title="Variables"
      data="variables"
      count={cols.length}
      action={<AddButton title="Add a variable collection" data="collection-add" onClick={() => { const u = uniqueId("collection", cols.map((c) => c.id)); send([{ collection: u.id, name: `Collection ${u.n}` }], `Add variable collection Collection ${u.n}`); }} />}
    >
      {cols.length === 0 && <EmptyNote text="Variables hold colours, numbers and text that change by mode (light and dark, a brand, a language). Layers use them like colour styles." action="Add a collection" onAction={() => send([{ collection: "theme", name: "Theme", modes: [{ id: "light", name: "Light" }, { id: "dark", name: "Dark" }] }], "Add variable collection Theme")} />}
      {cols.map((col) => (
        <Collection key={col.id} doc={doc} col={col} send={send} allVars={allVars} />
      ))}
    </Section>
  );
}

function Collection({ doc, col, send, allVars }: { doc: Doc; col: Collection; send: (ops: Record<string, unknown>[], label: string) => void; allVars: string[] }) {
  const setModes = (modes: { id: string; name: string }[], label: string) => send([{ collection: col.id, modes }], label);
  const addMode = () => {
    const base = `Mode ${col.modes.length + 1}`;
    let id = slug(base);
    while (col.modes.some((m) => m.id === id)) id += "-2";
    setModes([...col.modes, { id, name: base }], `Add mode ${base} to ${col.name}`);
  };
  const cell = 64;
  const template = `minmax(76px,1fr) repeat(${col.modes.length}, ${cell}px) 20px`;
  const addVar = (type: Var["type"]) => {
    const u = uniqueId("var", allVars);
    send([{ collection: col.id, var: { id: u.id, name: `Variable ${u.n}`, type, values: Object.fromEntries(col.modes.map((m) => [m.id, blank(type)])) } }], `Add variable Variable ${u.n}`);
  };
  return (
    <div className="flex flex-col gap-1.5 rounded-[8px] border border-hairline p-1.5" data-design-collection={col.id}>
      <div className="flex items-center gap-1">
        <TextField value={col.name} onCommit={(t) => t.trim() && send([{ collection: col.id, name: t.trim() }], `Rename ${col.name}`)} className="!bg-transparent px-1 font-medium" />
        <MiniButton title="Add a mode (a column)" onClick={addMode} data="mode-add">
          <IPlus size={13} />
        </MiniButton>
        <MiniButton title={`Delete ${col.name}: layers using its variables keep their current values`} onClick={() => send([{ collection: col.id, delete: true }], `Delete ${col.name}`)}>
          <ITrash size={13} />
        </MiniButton>
      </div>
      <div className="overflow-x-auto" data-design-var-table>
        <div className="grid items-center gap-x-1 gap-y-1" style={{ gridTemplateColumns: template, minWidth: 76 + col.modes.length * (cell + 4) + 24 }}>
          <span className="text-[10.5px] text-faint">Variable</span>
          {col.modes.map((m) => (
            <div key={m.id} className="group/mode relative min-w-0">
              <TextField value={m.name} onCommit={(t) => t.trim() && setModes(col.modes.map((x) => (x.id === m.id ? { ...x, name: t.trim() } : x)), `Rename mode ${m.name}`)} className="!h-[22px] !bg-transparent !px-1 text-[10.5px] text-faint" />
              {col.modes.length > 1 && (
                <button type="button" title={`Remove mode ${m.name}`} onClick={() => setModes(col.modes.filter((x) => x.id !== m.id), `Remove mode ${m.name}`)} className="absolute right-0 top-0 hidden size-[22px] items-center justify-center rounded text-faint hover:bg-hover hover:text-fg group-hover/mode:flex">
                  ×
                </button>
              )}
            </div>
          ))}
          <span />
          {col.vars.map((v) => (
            <VarRow key={v.id} doc={doc} col={col} v={v} send={send} />
          ))}
        </div>
      </div>
      <PopButton
        width={150}
        title="Add a variable"
        data="var-add"
        triggerClassName="inline-flex h-7 items-center gap-1 self-start rounded-[6px] px-1.5 text-[11.5px] font-medium text-dim hover:bg-hover hover:text-fg"
        trigger={<><IPlus size={12} /> Add variable</>}
      >
        {(close) => (
          <div className="p-1">
            {TYPES.map((t) => (
              <button key={t.value} type="button" onClick={() => (close(), addVar(t.value))} className="flex h-7 w-full items-center rounded-[7px] px-2 text-left text-[12px] hover:bg-hover">
                {t.label}
              </button>
            ))}
          </div>
        )}
      </PopButton>
    </div>
  );
}

function VarRow({ doc, col, v, send }: { doc: Doc; col: Collection; v: Var; send: (ops: Record<string, unknown>[], label: string) => void }) {
  const put = (mode: string, value: unknown) => send([{ collection: col.id, var: { id: v.id, values: { [mode]: value } } }], `Change ${v.name}`);
  return (
    <>
      <TextField value={v.name} onCommit={(t) => t.trim() && send([{ collection: col.id, var: { id: v.id, name: t.trim() } }], `Rename ${v.name}`)} className="!h-[24px] !bg-transparent !px-1" title={`${v.type} variable · use it as $${v.id}`} />
      {col.modes.map((m) => {
        const val = v.values[m.id];
        return (
          <div key={m.id} className="flex min-w-0 items-center">
            {v.type === "color" && (
              <PopButton
                width={252}
                side="left"
                title={`${v.name} in ${m.name}: ${typeof val === "string" ? val : ""}`}
                data="var-color"
                triggerClassName="flex h-[24px] w-full items-center gap-1 rounded-[6px] px-1 hover:bg-hover"
                trigger={<><Swatch bg={css(doc, typeof val === "string" ? val : null)} size={16} round={4} /><span className="min-w-0 flex-1 truncate font-mono text-[10px] text-faint">{typeof val === "string" ? val.replace(/^#/, "") : ""}</span></>}
              >
                {() => <ColorBody doc={doc} value={typeof val === "string" ? val : "#808080"} onCommit={(c) => put(m.id, c)} />}
              </PopButton>
            )}
            {v.type === "number" && <NumField value={typeof val === "number" ? val : 0} step={1} onCommit={(n) => put(m.id, n)} className="w-full [&_input]:!h-[24px]" />}
            {v.type === "string" && <TextField value={typeof val === "string" ? val : ""} onCommit={(t) => put(m.id, t)} className="!h-[24px]" />}
            {v.type === "boolean" && <Switch checked={val === true} onChange={(b) => put(m.id, b)} />}
          </div>
        );
      })}
      <MiniButton title={`Delete ${v.name}: layers using it keep its current value`} onClick={() => send([{ collection: col.id, var: { id: v.id, delete: true } }], `Delete ${v.name}`)} className={cx("!size-5 opacity-60 hover:opacity-100")}>
        <ITrash size={12} />
      </MiniButton>
    </>
  );
}
