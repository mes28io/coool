// Design mode's toolbar (44 px): the rail toggle, file and page pickers at the left; the tools in the middle; undo,
// redo, zoom, Present, Export and the inspector toggle at the right.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { nameOf, relOf } from "../../lib/design/doc";
import { zoomLabel } from "../../lib/design/panelRules";
import { setUi, useCams } from "../../lib/design/store";
import { toggleMinimap, togglePixelGrid, toggleRulers, usePixelGridOff, useView } from "../../lib/design/viewPrefs";
import type { DocEntry, PanelUi, Tool } from "../../lib/design/store";
import { PRESETS } from "../../lib/design/types";
import type { DesignFile } from "../../lib/design/types";
import { IArrowDown, ICaret, ICaretSmall, ICheck, IComment, IEllipse, IFile, IFit, IFrame, IHand, IImage, ILine, IPen, IPencil, IPin, IPlus, IPointerSolid, IPresent, IRect, IRedo, IScale, ISidebar, ISliders, ISlice, IText, IUndo, IZoomIn, IZoomOut } from "../icons";
import { cx, IconButton, Kbd, Popover } from "../primitives";
import type { Actions } from "./actions";
import { pageOf } from "./actions";
import { fieldBox } from "./ui";

/** The active tool: a persistent accent-tinted surface and an accent glyph (theme tokens, so dark works too). */
const ACTIVE_TOOL = "bg-[color-mix(in_oklab,var(--status-running)_14%,transparent)] text-[var(--status-running-text)]";

type ToolDef = { tool: Tool; title: string; key: string; icon: typeof IRect };
const T: Record<string, ToolDef> = {
  move: { tool: "move", title: "Move", key: "V", icon: IPointerSolid },
  hand: { tool: "hand", title: "Hand", key: "H", icon: IHand },
  scale: { tool: "scale", title: "Scale", key: "K", icon: IScale },
  frame: { tool: "frame", title: "Frame", key: "F", icon: IFrame },
  slice: { tool: "slice", title: "Slice", key: "S", icon: ISlice },
  rect: { tool: "rect", title: "Rectangle", key: "R", icon: IRect },
  ellipse: { tool: "ellipse", title: "Ellipse", key: "O", icon: IEllipse },
  line: { tool: "line", title: "Line", key: "L", icon: ILine },
  pen: { tool: "pen", title: "Pen", key: "P", icon: IPen },
  pencil: { tool: "pencil", title: "Pencil", key: "⇧P", icon: IPencil },
  text: { tool: "text", title: "Text", key: "T", icon: IText },
  image: { tool: "image", title: "Picture", key: "⇧⌘K", icon: IImage },
  pin: { tool: "pin", title: "Pin a note for your agent", key: "I", icon: IPin },
  comment: { tool: "comment", title: "Comment", key: "C", icon: IComment },
};
/**
 * The essentials, as one segmented strip: each slot shows its group's current tool, and the less used ones (hand,
 * scale, slice, ellipse, line, pencil, comment) sit in the slot's small menu. `gap` starts a new cluster.
 */
const SLOTS: { id: string; tools: ToolDef[]; gap?: boolean }[] = [
  { id: "move", tools: [T.move, T.hand, T.scale] },
  { id: "frame", tools: [T.frame, T.slice], gap: true },
  { id: "shape", tools: [T.rect, T.ellipse, T.line] },
  { id: "pen", tools: [T.pen, T.pencil] },
  { id: "text", tools: [T.text] },
  { id: "image", tools: [T.image] },
  { id: "pin", tools: [T.pin, T.comment], gap: true },
];

export function MenuItem({ children, onClick, checked, hint, disabled, data, icon }: { children: ReactNode; onClick: () => void; checked?: boolean; hint?: string; disabled?: boolean; data?: Record<string, string>; icon?: ReactNode }) {
  const attrs: Record<string, string> = {};
  for (const [k, v] of Object.entries(data ?? {})) attrs[k] = v;
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      {...attrs}
      className="flex h-[30px] w-full items-center gap-2 rounded-[8px] px-2 text-left text-small text-fg transition-colors duration-100 hover:bg-hover disabled:opacity-40 disabled:hover:bg-transparent"
    >
      <span className="inline-flex size-4 shrink-0 items-center justify-center text-dim">{icon ?? (checked && <ICheck size={13} />)}</span>
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {icon && checked && <ICheck size={13} className="shrink-0 text-dim" />}
      {hint && <span className="shrink-0 text-micro text-faint tnum">{hint}</span>}
    </button>
  );
}

export function TopBar({
  panelKey, actions, entry, ui, files, railShown, railWidth = 0, inspectorWidth = 0, inspectorShown, onRail, onPresent, onCreateFile, onPickFile, exportName, onShortcuts,
}: {
  panelKey: string;
  actions: Actions;
  entry: DocEntry | null;
  ui: PanelUi;
  files: DesignFile[];
  railShown: boolean;
  /** The left panel's and the inspector's widths (0 when hidden): the tools centre over what is left between them. */
  railWidth?: number;
  inspectorWidth?: number;
  inspectorShown: boolean;
  onRail: () => void;
  onPresent: () => void;
  onCreateFile: (name: string) => Promise<boolean>;
  onPickFile: (rel: string) => void;
  exportName: string | null;
  onShortcuts?: () => void;
}) {
  const [menu, setMenu] = useState<null | string>(null);
  const close = () => setMenu(null);
  const toggle = (m: string) => setMenu((c) => (c === m ? null : m));
  const doc = entry?.doc;
  const page = doc ? pageOf(doc, ui.page) : "";
  const pageName = doc?.pages.find((p) => p.id === page)?.name ?? "";
  const camKey = entry ? `${panelKey}|${entry.rel}#${page}` : "";
  const zoom = useCams((s) => s.cams[camKey]?.zoom ?? 1);
  const view = useView();
  const gridOff = usePixelGridOff((s) => !!entry && !!s[entry.path]);

  const [last, setLast] = useState<Record<string, Tool>>({});
  const pick = (t: ToolDef) => (t.tool === "image" ? void actions.addImage() : actions.setTool(t.tool));
  const tools = (
    <div className="flex items-center gap-1" role="toolbar" aria-label="Design tools" data-design-tools>
      {SLOTS.map((slot) => {
        const on = slot.tools.find((t) => t.tool === ui.tool);
        const shown = on ?? slot.tools.find((t) => t.tool === last[slot.id]) ?? slot.tools[0];
        const more = slot.tools.length > 1 || slot.id === "frame";
        const menuId = `tools-${slot.id}` as const;
        return (
          <span key={slot.id} className={cx("relative inline-flex items-center", slot.gap && "ml-1 before:absolute before:-left-[4px] before:top-1/2 before:h-4 before:w-px before:-translate-y-1/2 before:bg-hairline")}>
            <span className={cx("group/slot relative inline-flex h-8 items-center rounded-[8px] transition-colors duration-150", on ? ACTIVE_TOOL : "text-fg/85")}>
              <button
                type="button"
                title={`${shown.title}${shown.key ? ` (${shown.key})` : ""}`}
                aria-label={shown.title}
                aria-pressed={!!on}
                disabled={!entry}
                data-design-tool={shown.tool}
                onClick={() => pick(shown)}
                className={cx("inline-flex size-8 shrink-0 items-center justify-center rounded-[8px] outline-none transition-colors duration-150 focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] disabled:opacity-40", !on && "hover:bg-hover hover:text-fg active:bg-press", more && "rounded-r-none")}
              >
                <shown.icon size={16} />
              </button>
              {more && (
                <button
                  type="button"
                  data-pop-anchor
                  {...(slot.id === "frame" ? { "data-design-preset-menu": "" } : {})}
                  data-design-tool-menu={slot.id}
                  title={slot.id === "frame" ? "Frame sizes, and Slice" : `More: ${slot.tools.slice(1).map((t) => t.title).join(", ")}`}
                  aria-label={`${slot.tools[0].title} tools`}
                  disabled={!entry}
                  onClick={() => toggle(menuId)}
                  className={cx("inline-flex h-8 w-4 shrink-0 items-center justify-center rounded-r-[8px] outline-none transition-colors duration-150 hover:text-fg disabled:opacity-40", on ? "text-[var(--status-running-text)]" : "text-fg/60 hover:bg-hover")}
                >
                  <ICaretSmall />
                </button>
              )}
            </span>
            {more && (
              <Popover open={menu === menuId} onClose={close} width={slot.id === "frame" ? 230 : 200}>
                <div className="p-1" {...(slot.id === "frame" ? { "data-design-presets": "" } : {})}>
                  {slot.tools.map((t) => (
                    <MenuItem key={t.tool} icon={<t.icon size={16} />} checked={ui.tool === t.tool && !(t.tool === "frame" && slot.id === "frame")} hint={t.key} data={{ "data-design-tool": t.tool }} onClick={() => { setLast((l) => ({ ...l, [slot.id]: t.tool })); pick(t); close(); }}>
                      {t.title}
                    </MenuItem>
                  ))}
                  {slot.id === "frame" && (
                    <>
                      <div className="mx-2 my-1 h-px bg-hairline" />
                      {PRESETS.map((p) => (
                        <MenuItem key={p.id} checked={ui.preset === p.id} hint={`${p.w} × ${p.h}`} data={{ "data-design-preset": p.id }} onClick={() => { setUi(panelKey, { preset: p.id, tool: "frame" }); close(); }}>
                          {p.label}
                        </MenuItem>
                      ))}
                      <MenuItem checked={ui.preset === "custom"} hint="drag" data={{ "data-design-preset": "custom" }} onClick={() => { setUi(panelKey, { preset: "custom", tool: "frame" }); close(); }}>
                        Custom size
                      </MenuItem>
                    </>
                  )}
                </div>
              </Popover>
            )}
          </span>
        );
      })}
    </div>
  );

  const btn = "inline-flex h-7 items-center gap-1.5 rounded-[8px] px-2 text-small outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press disabled:opacity-40 disabled:hover:bg-transparent";

  return (
    <div className="relative shrink-0 border-b border-hairline" data-design-topbar>
      <div className="grid h-[44px] grid-cols-[minmax(0,1fr)_auto_minmax(0,1fr)] items-center gap-2 pl-2 pr-2">
        <div className="flex min-w-0 items-center gap-1 justify-self-start">
        <IconButton title={railShown ? "Hide the left panel (⌘\\)" : "Show the left panel (⌘\\)"} active={railShown} onClick={onRail}>
          <ISidebar size={16} />
        </IconButton>

        <div className="relative min-w-0">
          <button type="button" data-pop-anchor data-design-file-menu onClick={() => toggle("file")} title={entry ? `${entry.rel}: switch design file` : "Design files in this project"} className={cx(btn, "max-w-[190px] font-medium text-fg")}>
            <IFile size={14} className="shrink-0 text-dim" />
            <span className="min-w-0 truncate">{entry ? nameOf(entry.rel) : "No design file"}</span>
            <ICaret size={12} className="shrink-0 text-faint" />
          </button>
          <Popover open={menu === "file"} onClose={close} width={260}>
            <FileMenu files={files} current={entry?.rel ?? null} onPick={(r) => { close(); onPickFile(r); }} onCreate={async (n) => { const ok = await onCreateFile(n); if (ok) close(); return ok; }} />
          </Popover>
        </div>

        {entry && doc && (
          <div className="relative min-w-0">
            <button type="button" data-pop-anchor data-design-page-menu onClick={() => toggle("page")} title="Pages in this design" className={cx(btn, "max-w-[140px] text-dim")}>
              <span className="min-w-0 truncate">{pageName}</span>
              <ICaret size={12} className="shrink-0 text-faint" />
            </button>
            <Popover open={menu === "page"} onClose={close} width={220}>
              <PageMenu entry={entry} page={page} actions={actions} panelKey={panelKey} onDone={close} />
            </Popover>
          </div>
        )}

        </div>

        {/* The tools sit over the canvas (the bar's middle, shifted by how much wider the left panel is than the inspector), whatever the sides hold; they scroll sideways in a very narrow window. */}
        <div className="flex min-w-0 max-w-full justify-center overflow-x-auto" style={{ transform: `translateX(${Math.round((railWidth - inspectorWidth) / 2)}px)` }}>{tools}</div>

        <div className="flex min-w-0 items-center gap-1 justify-self-end">

        <IconButton title="Undo (⌘Z)" disabled={!entry?.canUndo} onClick={() => void actions.undo()}>
          <span className="contents" data-design-undo={entry?.canUndo ? "on" : "off"}>
            <IUndo size={16} />
          </span>
        </IconButton>
        <IconButton title="Redo (⇧⌘Z)" disabled={!entry?.canRedo} onClick={() => void actions.redo()}>
          <span className="contents" data-design-redo={entry?.canRedo ? "on" : "off"}>
            <IRedo size={16} />
          </span>
        </IconButton>

        <div className="relative">
          <button type="button" data-pop-anchor data-design-zoom-menu disabled={!entry} onClick={() => toggle("zoom")} title="Zoom" className={cx(btn, "gap-1 px-2 text-dim tnum")}>
            <span data-design-zoom-label>{zoomLabel(zoom)}</span>
            <ICaret size={11} className="text-faint" />
          </button>
          <Popover open={menu === "zoom"} onClose={close} width={210} align="end">
            <div className="p-1">
              <MenuItem hint="⇧1" icon={<IFit size={14} />} onClick={() => { actions.fit(); close(); }}>Zoom to fit</MenuItem>
              <MenuItem hint="⇧2" icon={<span />} onClick={() => { actions.zoomSelection(); close(); }}>Zoom to selection</MenuItem>
              <MenuItem hint="⇧0" icon={<span />} onClick={() => { actions.zoom100(); close(); }}>Zoom to 100%</MenuItem>
              <MenuItem hint="⌘=" icon={<IZoomIn size={14} />} onClick={() => actions.zoomBy(1)}>Zoom in</MenuItem>
              <MenuItem hint="⌘-" icon={<IZoomOut size={14} />} onClick={() => actions.zoomBy(-1)}>Zoom out</MenuItem>
              <div className="mx-2 my-1 h-px bg-hairline" />
              <MenuItem hint="⇧R" checked={view.rulers} data={{ "data-design-toggle-rulers": "" }} onClick={() => { toggleRulers(); close(); }}>Rulers and guides</MenuItem>
              <MenuItem hint="⌘'" checked={!!entry && !gridOff} data={{ "data-design-toggle-pixel-grid": "" }} onClick={() => { if (entry) togglePixelGrid(entry.path); close(); }}>Pixel grid</MenuItem>
              <MenuItem hint="⌥M" checked={view.minimap} data={{ "data-design-toggle-minimap": "" }} onClick={() => { toggleMinimap(); close(); }}>Minimap</MenuItem>
              <div className="mx-2 my-1 h-px bg-hairline" />
              <MenuItem hint="?" icon={<span />} data={{ "data-design-shortcuts-open": "" }} onClick={() => { onShortcuts?.(); close(); }}>Keyboard shortcuts</MenuItem>
            </div>
          </Popover>
        </div>

        <button type="button" disabled={!entry} onClick={onPresent} title="Present (⌘↩)" aria-label="Present" data-design-present className={cx(btn, "w-7 justify-center px-0 text-dim")}>
          <IPresent size={16} />
        </button>

        <div className="relative">
          <button type="button" data-pop-anchor data-design-export-menu disabled={!entry} onClick={() => toggle("export")} title="Export the selected layer, or the first frame" className="ml-1 inline-flex h-7 items-center rounded-[8px] border border-line bg-transparent px-3 text-small font-medium text-fg outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press disabled:opacity-40">
            <span>Export</span>
          </button>
          <Popover open={menu === "export"} onClose={close} width={250} align="end">
            <div className="p-1" data-design-export-list>
              <div className="truncate px-2 pb-1 pt-1.5 text-micro text-faint" title="Saved into design/exports/ in this project">{exportName ? <>Export <span className="text-dim">{exportName}</span></> : "Add a frame to export"}</div>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "png" }} hint="2×" onClick={() => { close(); void actions.exportAs("png"); }}>PNG image</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "jpg" }} hint="2×" onClick={() => { close(); void actions.exportAs("jpg"); }}>JPG image</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "pdf" }} onClick={() => { close(); void actions.exportAs("pdf"); }}>PDF document</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "svg" }} onClick={() => { close(); void actions.exportAs("svg"); }}>SVG drawing</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "react" }} hint=".tsx" onClick={() => { close(); void actions.exportAs("react"); }}>React component</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "swiftui" }} hint=".swift" onClick={() => { close(); void actions.exportAs("swiftui"); }}>SwiftUI view</MenuItem>
            </div>
          </Popover>
        </div>

        <IconButton title={inspectorShown ? "Hide the inspector" : "Show the inspector"} active={inspectorShown} onClick={() => setUi(panelKey, { inspectorOpen: !inspectorShown })}>
          <ISliders size={16} />
        </IconButton>
        </div>
      </div>
    </div>
  );
}

function FileMenu({ files, current, onPick, onCreate }: { files: DesignFile[]; current: string | null; onPick: (rel: string) => void; onCreate: (name: string) => Promise<boolean> }) {
  const [adding, setAdding] = useState(false);
  const [name, setName] = useState("");
  const [err, setErr] = useState<string | null>(null);
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (adding) input.current?.focus();
  }, [adding]);
  const submit = async () => {
    const n = name.trim();
    if (!n) return setErr("Give the file a name, like onboarding.");
    const rel = relOf(n);
    if (files.some((f) => f.rel === rel)) return setErr(`${rel} already exists: pick it from the list.`);
    const ok = await onCreate(n);
    if (!ok) setErr("Couldn't create it. The message is in the notification.");
  };
  return (
    <div className="p-1" data-design-files>
      <div className="max-h-[240px] overflow-auto">
        {files.length === 0 && <div className="px-2 py-2 text-[11.5px] leading-snug text-faint">No design files in this project yet.</div>}
        {files.map((f) => (
          <MenuItem key={f.rel} checked={f.rel === current} hint={undefined} data={{ "data-design-file": f.rel }} onClick={() => onPick(f.rel)}>
            {f.name}
          </MenuItem>
        ))}
      </div>
      <div className="my-1 h-px bg-hairline" />
      {adding ? (
        <div className="p-1">
          <input
            ref={input}
            value={name}
            placeholder="File name, like onboarding"
            data-design-new-file
            onChange={(e) => { setName(e.target.value); setErr(null); }}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter") void submit();
              else if (e.key === "Escape") setAdding(false);
            }}
            className={cx(fieldBox, "w-full", err && "ring-[var(--error)]")}
          />
          {err ? <div className="mt-1 text-[11px] leading-snug text-[var(--error-text)]">{err}</div> : <div className="mt-1 text-[11px] leading-snug text-faint">Saved as design/{relOf(name || "name").slice(7)}. Enter to create.</div>}
        </div>
      ) : (
        <MenuItem data={{ "data-design-new-file-item": "" }} onClick={() => setAdding(true)}>
          <span className="inline-flex items-center gap-2"><IPlus size={13} /> New design file…</span>
        </MenuItem>
      )}
    </div>
  );
}

function PageMenu({ entry, page, actions, panelKey, onDone }: { entry: DocEntry; page: string; actions: Actions; panelKey: string; onDone: () => void }) {
  const doc = entry.doc;
  const [mode, setMode] = useState<null | "rename">(null);
  const [name, setName] = useState("");
  const [confirm, setConfirm] = useState(false);
  const cur = doc.pages.find((p) => p.id === page);
  const count = (id: string) => doc.pages.find((p) => p.id === id)?.children.length ?? 0;
  const newPage = () => {
    let n = doc.pages.length + 1;
    while (doc.pages.some((p) => p.id === `page-${n}`)) n++;
    const id = `page-${n}`;
    void actions.send([{ op: "page", id, name: `Page ${n}` }], `Add Page ${n}`).then((ok) => ok && setUi(panelKey, { page: id, selection: [] }));
    onDone();
  };
  return (
    <div className="p-1" data-design-pages>
      {doc.pages.map((p) => (
        <MenuItem key={p.id} checked={p.id === page} hint={String(count(p.id))} data={{ "data-design-page": p.id }} onClick={() => { setUi(panelKey, { page: p.id, selection: [] }); onDone(); }}>
          {p.name}
        </MenuItem>
      ))}
      <div className="my-1 h-px bg-hairline" />
      <MenuItem onClick={newPage}><span className="inline-flex items-center gap-2"><IPlus size={13} /> New page</span></MenuItem>
      {mode === "rename" ? (
        <div className="p-1">
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter" && name.trim()) {
                void actions.send([{ op: "page", id: page, name: name.trim() }], `Rename page ${cur?.name ?? ""}`.trim());
                onDone();
              } else if (e.key === "Escape") setMode(null);
            }}
            className={cx(fieldBox, "w-full")}
          />
        </div>
      ) : (
        <MenuItem onClick={() => { setName(cur?.name ?? ""); setMode("rename"); }}>Rename this page…</MenuItem>
      )}
      <MenuItem
        disabled={doc.pages.length < 2}
        onClick={() => {
          if (!confirm) return setConfirm(true);
          void actions.send([{ op: "page", id: page, delete: true }], `Delete page ${cur?.name ?? ""}`.trim()).then((ok) => ok && setUi(panelKey, { page: null, selection: [] }));
          onDone();
        }}
      >
        <span className={cx(confirm && "text-[var(--error-text)]")}>{confirm ? `Delete ${count(page)} layers and this page?` : "Delete this page"}</span>
      </MenuItem>
      {doc.pages.length < 2 && <div className="px-2 pb-1 text-[11px] text-faint">A design keeps at least one page.</div>}
    </div>
  );
}

export { Kbd, IArrowDown };
