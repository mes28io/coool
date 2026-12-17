// The Design panel's top bar: layers toggle, the file picker, the page picker, the tools, zoom, export, undo and redo,
// the inspector toggle and close. Below 760 px the tools drop to a second row.

import { useEffect, useRef, useState, type ReactNode } from "react";
import { nameOf, relOf } from "../../lib/design/doc";
import { zoomLabel } from "../../lib/design/panelRules";
import { setUi, useCams } from "../../lib/design/store";
import type { DocEntry, PanelUi, Tool } from "../../lib/design/store";
import { PRESETS } from "../../lib/design/types";
import type { DesignFile } from "../../lib/design/types";
import { IArrowDown, ICaret, ICheck, IClose, IEllipse, IExport, IFile, IFit, IFrame, IImage, ILayers, ILine, IPin, IPlus, IPointer, IRect, IRedo, ISliders, IText, IUndo, IZoomIn, IZoomOut } from "../icons";
import { cx, IconButton, Kbd, Popover } from "../primitives";
import type { Actions } from "./actions";
import { pageOf } from "./actions";
import { fieldBox } from "./ui";

const TOOLS: { tool: Tool; title: string; key: string; icon: typeof IRect }[] = [
  { tool: "move", title: "Move", key: "V", icon: IPointer },
  { tool: "frame", title: "Frame", key: "F", icon: IFrame },
  { tool: "rect", title: "Rectangle", key: "R", icon: IRect },
  { tool: "ellipse", title: "Ellipse", key: "O", icon: IEllipse },
  { tool: "line", title: "Line", key: "L", icon: ILine },
  { tool: "text", title: "Text", key: "T", icon: IText },
  { tool: "image", title: "Picture", key: "", icon: IImage },
  { tool: "pin", title: "Pin a note for your agent", key: "P", icon: IPin },
];

export function MenuItem({ children, onClick, checked, hint, disabled, data }: { children: ReactNode; onClick: () => void; checked?: boolean; hint?: string; disabled?: boolean; data?: Record<string, string> }) {
  const attrs: Record<string, string> = {};
  for (const [k, v] of Object.entries(data ?? {})) attrs[k] = v;
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      {...attrs}
      className="flex h-7 w-full items-center gap-2 rounded-[7px] px-2 text-left text-[12px] text-fg hover:bg-hover disabled:opacity-40 disabled:hover:bg-transparent"
    >
      <span className="inline-flex size-3.5 shrink-0 items-center justify-center text-dim">{checked && <ICheck size={13} />}</span>
      <span className="min-w-0 flex-1 truncate">{children}</span>
      {hint && <span className="shrink-0 font-mono text-[10.5px] text-faint">{hint}</span>}
    </button>
  );
}

export function TopBar({
  panelKey, actions, entry, ui, files, compact, layersShown, inspectorShown, onClose, onCreateFile, onPickFile, exportName,
}: {
  panelKey: string;
  actions: Actions;
  entry: DocEntry | null;
  ui: PanelUi;
  files: DesignFile[];
  compact: boolean;
  layersShown: boolean;
  inspectorShown: boolean;
  onClose: () => void;
  onCreateFile: (name: string) => Promise<boolean>;
  onPickFile: (rel: string) => void;
  exportName: string | null;
}) {
  const [menu, setMenu] = useState<null | "file" | "page" | "preset" | "zoom" | "export">(null);
  const close = () => setMenu(null);
  const toggle = (m: NonNullable<typeof menu>) => setMenu((c) => (c === m ? null : m));
  const doc = entry?.doc;
  const page = doc ? pageOf(doc, ui.page) : "";
  const pageName = doc?.pages.find((p) => p.id === page)?.name ?? "";
  const camKey = entry ? `${panelKey}|${entry.rel}#${page}` : "";
  const zoom = useCams((s) => s.cams[camKey]?.zoom ?? 1);

  const tools = (
    <div className="flex items-center gap-0.5" role="toolbar" aria-label="Design tools">
      {TOOLS.map((t) => (
        <span key={t.tool} className="relative inline-flex items-center">
          <button
            type="button"
            title={`${t.title}${t.key ? ` (${t.key})` : ""}`}
            aria-label={t.title}
            aria-pressed={ui.tool === t.tool}
            disabled={!entry}
            data-design-tool={t.tool}
            onClick={() => (t.tool === "image" ? void actions.addImage() : actions.setTool(t.tool))}
            className={cx("inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] text-dim transition-[background-color,color] duration-150 hover:bg-hover hover:text-fg active:bg-press disabled:opacity-40 disabled:hover:bg-transparent", ui.tool === t.tool && "bg-[color-mix(in_oklab,var(--status-running)_18%,transparent)] text-[var(--status-running)] hover:bg-[color-mix(in_oklab,var(--status-running)_22%,transparent)] hover:text-[var(--status-running)]")}
          >
            <t.icon size={16} />
          </button>
          {t.tool === "frame" && (
            <span className="relative">
              <button
                type="button"
                data-pop-anchor
                data-design-preset-menu
                title="Frame sizes: phone, tablet, desktop, watch"
                aria-label="Frame sizes"
                disabled={!entry}
                onClick={() => toggle("preset")}
                className="-ml-0.5 inline-flex h-7 w-4 items-center justify-center rounded-[6px] text-faint hover:bg-hover hover:text-fg disabled:opacity-40"
              >
                <ICaret size={11} />
              </button>
              <Popover open={menu === "preset"} onClose={close} width={210}>
                <div className="p-1" data-design-presets>
                  {PRESETS.map((p) => (
                    <MenuItem key={p.id} checked={ui.preset === p.id} hint={`${p.w} × ${p.h}`} data={{ "data-design-preset": p.id }} onClick={() => { setUi(panelKey, { preset: p.id, tool: "frame" }); close(); }}>
                      {p.label}
                    </MenuItem>
                  ))}
                  <div className="my-1 h-px bg-hairline" />
                  <MenuItem checked={ui.preset === "custom"} hint="drag it out" data={{ "data-design-preset": "custom" }} onClick={() => { setUi(panelKey, { preset: "custom", tool: "frame" }); close(); }}>
                    Custom size
                  </MenuItem>
                </div>
              </Popover>
            </span>
          )}
        </span>
      ))}
    </div>
  );

  return (
    <div className="shrink-0 border-b border-hairline" data-design-topbar>
      <div className="flex h-[40px] items-center gap-1 pl-2 pr-1.5">
        <IconButton title={layersShown ? "Hide the layers" : "Show the layers"} active={layersShown} onClick={() => setUi(panelKey, { layersOpen: !layersShown })}>
          <ILayers size={16} />
        </IconButton>

        <div className="relative min-w-0">
          <button
            type="button"
            data-pop-anchor
            data-design-file-menu
            onClick={() => toggle("file")}
            title={entry ? `${entry.rel}: switch design file` : "Design files in this project"}
            className="inline-flex h-7 max-w-[170px] items-center gap-1.5 rounded-[8px] px-2 text-small font-medium text-fg hover:bg-hover"
          >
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
            <button type="button" data-pop-anchor data-design-page-menu onClick={() => toggle("page")} title="Pages in this design" className="inline-flex h-7 max-w-[130px] items-center gap-1.5 rounded-[8px] px-2 text-small text-dim hover:bg-hover hover:text-fg">
              <span className="min-w-0 truncate">{pageName}</span>
              <ICaret size={12} className="shrink-0 text-faint" />
            </button>
            <Popover open={menu === "page"} onClose={close} width={220}>
              <PageMenu entry={entry} page={page} actions={actions} panelKey={panelKey} onDone={close} />
            </Popover>
          </div>
        )}

        {!compact && (
          <>
            <span className="mx-1 h-4 w-px shrink-0 bg-hairline" />
            {tools}
          </>
        )}
        <span className="min-w-0 flex-1" />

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
          <button type="button" data-pop-anchor data-design-zoom-menu disabled={!entry} onClick={() => toggle("zoom")} title="Zoom" className="inline-flex h-7 items-center gap-1 rounded-[8px] px-2 font-mono text-[11.5px] text-dim tnum hover:bg-hover hover:text-fg disabled:opacity-40">
            <span data-design-zoom-label>{zoomLabel(zoom)}</span>
            <ICaret size={11} className="text-faint" />
          </button>
          <Popover open={menu === "zoom"} onClose={close} width={210} align="end">
            <div className="p-1">
              <MenuItem hint="⌘0" onClick={() => { actions.fit(); close(); }}>
                <span className="inline-flex items-center gap-2"><IFit size={13} /> Fit everything</span>
              </MenuItem>
              <MenuItem hint="⌘1" onClick={() => { actions.zoom100(); close(); }}>Zoom to 100%</MenuItem>
              <MenuItem hint="⌘=" onClick={() => actions.zoomBy(1)}>
                <span className="inline-flex items-center gap-2"><IZoomIn size={13} /> Zoom in</span>
              </MenuItem>
              <MenuItem hint="⌘-" onClick={() => actions.zoomBy(-1)}>
                <span className="inline-flex items-center gap-2"><IZoomOut size={13} /> Zoom out</span>
              </MenuItem>
            </div>
          </Popover>
        </div>

        <div className="relative">
          <button type="button" data-pop-anchor data-design-export-menu disabled={!entry} onClick={() => toggle("export")} title="Export the selected layer, or the first frame" className="inline-flex h-7 items-center gap-1.5 rounded-[8px] px-2 text-small font-medium text-dim hover:bg-hover hover:text-fg disabled:opacity-40">
            <IExport size={14} />
            {!compact && <span>Export</span>}
          </button>
          <Popover open={menu === "export"} onClose={close} width={250} align="end">
            <div className="p-1" data-design-export-list>
              <div className="px-2 pb-1 pt-1.5 text-[11px] leading-snug text-faint">{exportName ? <>Exports <span className="text-dim">{exportName}</span> into design/exports/ in this project.</> : "Add a frame to export."}</div>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "png" }} hint="2×" onClick={() => { close(); void actions.exportAs("png"); }}>PNG image</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "svg" }} onClick={() => { close(); void actions.exportAs("svg"); }}>SVG drawing</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "react" }} hint=".tsx .css" onClick={() => { close(); void actions.exportAs("react"); }}>React component</MenuItem>
              <MenuItem disabled={!exportName} data={{ "data-design-export": "swiftui" }} hint=".swift" onClick={() => { close(); void actions.exportAs("swiftui"); }}>SwiftUI view</MenuItem>
              <div className="px-2 pb-1.5 pt-1 text-[11px] leading-snug text-faint">Code exports are a starting point, not a finished component.</div>
            </div>
          </Popover>
        </div>

        <IconButton title={inspectorShown ? "Hide the inspector" : "Show the inspector"} active={inspectorShown} onClick={() => setUi(panelKey, { inspectorOpen: !inspectorShown })}>
          <ISliders size={16} />
        </IconButton>
        <IconButton title="Close the Design panel" onClick={onClose}>
          <IClose size={14} />
        </IconButton>
      </div>
      {compact && <div className="flex h-9 items-center justify-center border-t border-hairline px-2">{tools}</div>}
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
