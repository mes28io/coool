// Nothing selected: the page (its background) and Export. The library editors (colour, text, effect and grid styles,
// variable collections) live here too and are used by the rail's Assets tab under "Library".

import { css } from "../../../lib/design/doc";
import { pageBackgroundValue, uniqueId, WEIGHT_NAMES } from "../../../lib/design/inspectorRules";
import { useDesign } from "../../../lib/design/store";
import { pageOf } from "../actions";
import type { Collection, ColorStyle, Doc, TextStyle, Var } from "../../../lib/design/types";
import { IPlus, ITrash } from "../../icons";
import { cx } from "../../primitives";
import type { Actions } from "../actions";
import { ColorBody, ColorField, Swatch } from "../ColorPicker";
import { MenuRow, MiniButton, NumField, PopButton, Section, Select, Switch, TextField } from "../ui";

export type Send = (ops: Record<string, unknown>[], label: string) => void;

export function DocInspector({ panelKey, actions, doc }: { panelKey: string; actions: Actions; doc: Doc }) {
  const want = useDesign((st) => st.ui[panelKey]?.page ?? null);
  const page = pageOf(doc, want);
  const pg = doc.pages.find((p) => p.id === page);
  const target = actions.ctx() ? childrenOfPage(doc, page) : null;
  const pageLabel = pg?.name ?? "Page";
  const setBackground = (v: string | null) => {
    const bg = pageBackgroundValue(doc, v);
    if (bg !== undefined) void actions.send([{ op: "page", id: page, background: bg }], v ? `Change the background of ${pageLabel}` : `Reset the background of ${pageLabel}`);
  };
  return (
    <div className="scroll flex h-full min-h-0 flex-col !overflow-x-hidden" data-design-inspector-body="document">
      <div className="flex h-10 shrink-0 items-center pl-4 pr-3" data-design-inspector-header>
        <span className="min-w-0 truncate text-[13px] font-semibold leading-[18px] text-fg" title={pageLabel}>
          {pageLabel}
        </span>
      </div>
      <Section title="Background" data="page" hint="The canvas colour behind this page's frames; the default follows the app's theme">
        {pg?.background ? (
          <ColorField doc={doc} value={pg.background} allowNone data="page-background" onCommit={setBackground} />
        ) : (
          <div data-design-color="page-background">
            <PopButton
              width={252}
              side="left"
              title="Pick a background colour"
              data="color"
              className="w-full"
              triggerClassName="d-secondary flex h-8 w-full items-center gap-2 rounded-[8px] px-2 text-left text-fg outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
              trigger={
                <>
                  <Swatch bg={null} size={16} round={4} />
                  <span className="min-w-0 flex-1 truncate">Use canvas default</span>
                </>
              }
            >
              {() => <ColorBody doc={doc} value={null} onCommit={(c) => setBackground(c)} />}
            </PopButton>
          </div>
        )}
      </Section>
      <Section title="Export" data="export" hint={target ? `Exports ${target} into design/exports/` : "Add a frame to export"}>
        <PopButton
          width={220}
          side="left"
          title={target ? `Export ${target} into design/exports/` : "Add a frame to export"}
          data="page-export"
          className="w-full"
          triggerClassName="d-primary inline-flex h-7 w-full items-center justify-center rounded-[8px] border border-line px-3 text-fg outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)] active:bg-press"
          trigger="Export frame…"
        >
          {(close) => (
            <div className="p-1" role="menu">
              <div className="truncate px-2 pb-1 pt-1.5 text-[11px] font-medium text-faint" title="Saved into design/exports/ in this project">
                {target ? <>Export <span className="text-dim">{target}</span></> : "Add a frame to export"}
              </div>
              {(["png", "jpg", "pdf", "svg"] as const).map((f) => (
                <MenuRow key={f} disabled={!target} hint={f === "png" || f === "jpg" ? "2×" : undefined} onClick={() => (close(), void actions.exportAs(f))} data={`export-${f}`}>
                  {{ png: "PNG image", jpg: "JPG image", pdf: "PDF document", svg: "SVG drawing" }[f]}
                </MenuRow>
              ))}
            </div>
          )}
        </PopButton>
      </Section>
      <p className="d-secondary px-4 pt-3" data-design-inspector-hint>
        Select a layer to edit its properties.
      </p>
    </div>
  );
}

/** The name of the frame an export with nothing selected takes (the page's first frame), or null. */
function childrenOfPage(doc: Doc, page: string): string | null {
  const p = doc.pages.find((x) => x.id === page);
  const id = p?.children.find((i) => doc.nodes[i]?.type === "frame" || doc.nodes[i]?.type === "component");
  return id ? doc.nodes[id].name || id : null;
}

/** An effect or grid style in the Library: its name (rename in place) and delete. */
export function StyleName({ kind, id, name, note, onSend }: { kind: "effect" | "grid"; id: string; name: string; note: string; onSend: Send }) {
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

/** A colour style in the Library: name, delete, its colour. */
export function ColorStyleRow({ c, doc, onSend }: { c: ColorStyle; doc: Doc; onSend: Send }) {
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

/** A text style in the Library: name, delete, size and weight. */
export function TextStyleRow({ t, onSend }: { t: TextStyle; onSend: Send }) {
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

/** A variable collection in the Library: modes as columns, variables as rows. */
export function Collection({ doc, col, send, allVars }: { doc: Doc; col: Collection; send: (ops: Record<string, unknown>[], label: string) => void; allVars: string[] }) {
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
