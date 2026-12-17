// The Design panel (APP_SPEC "Design panel"): a design canvas beside the chat where the person and the chat's agents
// design together. This file is the frame: it opens the chat's design file, owns the keyboard, tells the backend what
// the person is looking at (`design_sync`), and lays out the top bar, layers, canvas and inspector
// (components/design/). Rust owns the document; the panel sends ops.

import { useEffect, useMemo, useRef, useState } from "react";
import { api } from "../lib/backend";
import { childrenOf } from "../lib/design/doc";
import { escapeSelection, visibleRect } from "../lib/design/panelRules";
import { clearUnseen, DEFAULT_UI, loadDoc, panelCwds, setUi, useCams, useDesign } from "../lib/design/store";
import type { DesignFile } from "../lib/design/types";
import { useStore } from "../store";
import { makeActions, canvasSizes, pageOf } from "./design/actions";
import { DesignCanvas, type CanvasInput } from "./design/Canvas";
import { Inspector } from "./design/Inspector";
import { Layers } from "./design/Layers";
import { TopBar } from "./design/TopBar";
import { IDesign } from "./icons";
import { Button, IconButton } from "./primitives";
import { Spinner } from "./DevicePanel";
import { IClose } from "./icons";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

export function DesignPanel({ panelKey, chat, cwd, active, onClose }: { panelKey: string; chat: number | null; cwd: string; active: boolean; onClose: () => void }) {
  const ui = useDesign((s) => s.ui[panelKey] ?? DEFAULT_UI);
  const entry = useDesign((s) => (ui.rel ? (s.docs[s.byRel[`${cwd}\n${ui.rel}`]] ?? null) : null));
  const [files, setFiles] = useState<DesignFile[] | null>(null);
  const [openErr, setOpenErr] = useState<string | null>(null);
  const root = useRef<HTMLDivElement>(null);
  const input = useRef<CanvasInput>({ space: false, edit: null });
  const actions = useMemo(() => makeActions(panelKey, cwd), [panelKey, cwd]);
  const [w, setW] = useState(760);
  panelCwds.set(panelKey, cwd);

  // The panel's width decides what shows by default: layers from 860, the inspector from 640, tools on the first row from 760.
  useEffect(() => {
    const el = root.current;
    if (!el) return;
    const ro = new ResizeObserver(() => setW(Math.round(el.getBoundingClientRect().width)));
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  const compact = w < 760;
  const layersShown = ui.layersOpen ?? w >= 860;
  const inspectorShown = ui.inspectorOpen ?? w >= 640;

  // The project's design files; the newest opens when the panel has none yet.
  const refresh = () =>
    api()
      .designList(cwd)
      .then(setFiles)
      .catch((e) => {
        setFiles([]);
        setOpenErr(msg(e));
      });
  useEffect(() => {
    if (!cwd || !active) return;
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cwd, active, entry?.rel]);
  useEffect(() => {
    if (ui.rel || !files?.length) return;
    setUi(panelKey, { rel: files[0].rel });
  }, [files, ui.rel, panelKey]);

  // Open the chosen file's document.
  useEffect(() => {
    if (!ui.rel || entry || !cwd) return;
    let live = true;
    setOpenErr(null);
    loadDoc(cwd, ui.rel).catch((e) => live && setOpenErr(msg(e)));
    return () => {
      live = false;
    };
  }, [ui.rel, entry, cwd]);

  // An agent changed a design while this panel was closed: the dot on the header button has done its job.
  useEffect(() => {
    if (active && chat !== null) clearUnseen(chat);
  }, [active, chat, entry?.version]);

  const doc = entry?.doc ?? null;
  const page = doc ? pageOf(doc, ui.page) : "";
  const selection = useMemo(() => (doc ? ui.selection.filter((i) => doc.nodes[i]) : []), [doc, ui.selection]);

  // ---- tell the backend what the person sees (the agent's design_context) ----
  const sync = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef({ chat, cwd, rel: entry?.rel ?? null, page, selection, pins: ui.pins });
  latest.current = { chat, cwd, rel: entry?.rel ?? null, page, selection, pins: ui.pins };
  const schedule = useRef(() => {});
  schedule.current = () => {
    clearTimeout(sync.current);
    sync.current = setTimeout(() => {
      const l = latest.current;
      if (l.chat === null || !l.rel) return;
      const cam = useCams.getState().cams[`${panelKey}|${l.rel}#${l.page}`] ?? { x: 0, y: 0, zoom: 1 };
      const size = canvasSizes.get(panelKey) ?? { w: 0, h: 0 };
      const v = visibleRect(cam, size);
      void api().designSync({ chat: l.chat, cwd: l.cwd, rel: l.rel, page: l.page, selection: l.selection, pins: l.pins, viewport: { ...v, zoom: cam.zoom } }).catch(() => {});
    }, 150);
  };
  useEffect(() => {
    if (active) schedule.current();
  }, [active, entry?.rel, page, selection, ui.pins]);
  useEffect(() => {
    if (!active) return;
    return useCams.subscribe((s, p) => {
      const k = `${panelKey}|${latest.current.rel}#${latest.current.page}`;
      if (s.cams[k] !== p.cams[k]) schedule.current();
    });
  }, [active, panelKey]);
  useEffect(() => {
    if (!active || chat === null) return;
    return () => {
      clearTimeout(sync.current);
      void api().designUnsync(chat).catch(() => {});
    };
  }, [active, chat]);

  // ---- keyboard: only while focus is inside the panel and not in a field ----
  const onKeyDown = (e: React.KeyboardEvent) => {
    const t = e.target as HTMLElement;
    if (t.closest("input, textarea, select, [contenteditable='true']")) return;
    if (!entry || !doc) return;
    const mod = e.metaKey || e.ctrlKey;
    const k = e.key;
    const stop = () => {
      e.preventDefault();
      e.stopPropagation();
    };
    if (e.code === "Space" && !mod) {
      input.current.space = true;
      return stop();
    }
    if (mod) {
      if (e.altKey && e.code === "KeyK") return actions.makeComponent(), stop();
      const lk = k.toLowerCase();
      if (lk === "z") return (e.shiftKey ? void actions.redo() : void actions.undo()), stop();
      if (lk === "c") return actions.copy(), stop();
      if (lk === "v") return actions.paste(), stop();
      if (lk === "d") return actions.duplicate(), stop();
      if (lk === "g") return (e.shiftKey ? actions.ungroup() : actions.group()), stop();
      if (lk === "a") return actions.select(childrenOf(doc, page)), stop();
      if (k === "]") return actions.stack(1), stop();
      if (k === "[") return actions.stack(-1), stop();
      if (k === "0") return actions.fit(), stop();
      if (k === "1") return actions.zoom100(), stop();
      if (k === "=" || k === "+") return actions.zoomBy(1), stop();
      if (k === "-" || k === "_") return actions.zoomBy(-1), stop();
      return;
    }
    if (e.altKey) return;
    if (e.shiftKey && (k === "1" || k === "!")) return actions.fit(), stop();
    if (e.shiftKey && k.toLowerCase() === "a") return actions.addAutoLayout(), stop();
    if (k === "Backspace" || k === "Delete") return selection.length ? (actions.del(), stop()) : undefined;
    if (k.startsWith("Arrow") && selection.length) {
      const step = e.shiftKey ? 10 : 1;
      actions.nudge(k === "ArrowLeft" ? -step : k === "ArrowRight" ? step : 0, k === "ArrowUp" ? -step : k === "ArrowDown" ? step : 0);
      return stop();
    }
    if (k === "Enter" && selection.length === 1 && doc.nodes[selection[0]]?.type === "text") return input.current.edit?.(selection[0]), stop();
    if (k === "Escape") {
      if (selection.length) {
        actions.select(escapeSelection(doc, selection));
        return stop();
      }
      if (ui.tool !== "move") {
        actions.setTool("move");
        return stop();
      }
      return; // nothing selected: Escape is the app's
    }
    const tool = ({ v: "move", f: "frame", r: "rect", o: "ellipse", l: "line", t: "text", p: "pin" } as const)[k.toLowerCase() as "v"];
    if (tool && !e.shiftKey) return actions.setTool(tool), stop();
  };
  const onKeyUp = (e: React.KeyboardEvent) => {
    if (e.code === "Space") input.current.space = false;
  };

  const createFile = async (name: string) => {
    const ok = await actions.createFile(name);
    if (ok) void refresh();
    return ok;
  };
  const exportName = doc ? (() => {
    const id = selection[0] ?? childrenOf(doc, page).find((i) => doc.nodes[i]?.type === "frame" || doc.nodes[i]?.type === "component");
    return id ? (doc.nodes[id]?.name || id) : null;
  })() : null;

  return (
    <div
      ref={root}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      onKeyUp={onKeyUp}
      onBlur={() => (input.current.space = false)}
      className="flex h-full min-w-0 flex-col outline-none"
      data-design-panel
      data-design-key={panelKey}
      data-design-rel={entry?.rel ?? ""}
      data-design-version={entry?.version ?? ""}
      data-design-selection={selection.join(",")}
      data-design-tool-now={ui.tool}
    >
      <TopBar
        panelKey={panelKey}
        actions={actions}
        entry={entry}
        ui={ui}
        files={files ?? []}
        compact={compact}
        layersShown={layersShown && !!entry}
        inspectorShown={inspectorShown && !!entry}
        onClose={onClose}
        onCreateFile={createFile}
        onPickFile={(rel) => setUi(panelKey, { rel, page: null, selection: [] })}
        exportName={exportName}
      />
      {entry && doc ? (
        <div className="flex min-h-0 flex-1">
          {layersShown && (
            <aside className="w-[200px] shrink-0 border-r border-hairline bg-panel">
              <Layers panelKey={panelKey} actions={actions} doc={doc} page={page} selection={selection} collapsed={ui.collapsed} onAddFrame={() => actions.addFrame(ui.preset === "custom" ? "iphone" : ui.preset)} />
            </aside>
          )}
          <DesignCanvas panelKey={panelKey} cwd={cwd} actions={actions} entry={entry} ui={ui} input={input} onAddFrame={() => actions.addFrame(ui.preset === "custom" ? "iphone" : ui.preset)} />
          {inspectorShown && (
            <aside className="w-[240px] shrink-0 border-l border-hairline bg-panel" data-design-inspector>
              <Inspector panelKey={panelKey} actions={actions} doc={doc} selection={selection} />
            </aside>
          )}
        </div>
      ) : openErr ? (
        <Message
          title="This design file didn't open"
          text={openErr}
          action={
            <div className="flex gap-2">
              <Button variant="primary" onClick={() => { setOpenErr(null); if (ui.rel) void loadDoc(cwd, ui.rel).catch((e) => setOpenErr(msg(e))); else void refresh(); }}>
                Try again
              </Button>
              {ui.rel && files && files.length > 1 && (
                <Button variant="outline" onClick={() => setUi(panelKey, { rel: files.find((f) => f.rel !== ui.rel)?.rel ?? null })}>
                  Open another file
                </Button>
              )}
            </div>
          }
        />
      ) : files === null || ui.rel ? (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-3 text-center" data-design-loading>
          <Spinner />
          <div className="text-small text-dim">{ui.rel ? `Opening ${ui.rel}…` : "Looking for design files…"}</div>
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 px-8 text-center" data-design-empty>
          <IDesign size={30} className="mb-1 text-faint" />
          <div className="text-base font-semibold text-fg">Design with your agent</div>
          <div className="max-w-[340px] text-small text-dim">Draw screens on a canvas beside the chat, or ask your agent to design one and watch it appear.</div>
          <div className="max-w-[340px] text-[11.5px] leading-snug text-faint">Saved in this project as design/&lt;name&gt;.coool-design.json, so it diffs in git.</div>
          <div className="mt-2">
            <Button variant="primary" onClick={() => void createFile("main")} data-design-create>
              Create a design file
            </Button>
          </div>
        </div>
      )}
    </div>
  );
}

function Message({ title, text, action }: { title: string; text: string; action?: React.ReactNode }) {
  return (
    <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 px-8 text-center" data-design-error>
      <IDesign size={28} className="mb-1 text-faint" />
      <div className="text-base font-semibold text-fg">{title}</div>
      <div className="selectable max-w-[360px] text-small text-dim">{text}</div>
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

void IconButton;
void IClose;
void useStore;
