// Design mode (APP_SPEC "Design mode"): the whole work area as a design canvas on the focused pane's chat. This file
// resolves which chat that is, then DesignSpace lays out the toolbar, the left rail (Layers with its pages, Assets),
// the full-bleed canvas with the floating chat over it, and the inspector. It also opens the chat's design file,
// tells the backend what the person sees (`design_sync`) and owns the keyboard (keys.ts). Rust owns the document.

import { AnimatePresence } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { useShallow } from "zustand/react/shallow";
import { api } from "../../lib/backend";
import { claimMenuUndo } from "../../lib/menuUndo";
import { useChats } from "../../lib/chat";
import { absOf, childrenOf } from "../../lib/design/doc";
import { topFrames } from "../../lib/design/protoRules";
import { designLeaf, RAIL_DEFAULT } from "../../lib/design/modeRules";
import { fitCamera, visibleRect } from "../../lib/design/panelRules";
import { camStoreKey, clearUnseen, DEFAULT_UI, getUi, loadDoc, panelCwds, setUi, useCams, useDesign, watchDesignFile } from "../../lib/design/store";
import { useDesignShell } from "../../lib/design/shell";
import type { DesignFile } from "../../lib/design/types";
import { recentProjects } from "../../lib/folderRules";
import { baseName } from "../../lib/folderRules";
import { homeShort } from "../../lib/format";
import { sessionKey } from "../../lib/types";
import { leaves, resolveTarget, useStore } from "../../store";
import { Spinner } from "../DevicePanel";
import { IDesign, IFolder, IPlus } from "../icons";
import { Button, cx } from "../primitives";
import { goneText, NOTE_TEXT } from "../../lib/design/outside";
import { Assets } from "./Assets";
import { AgentCursors, Sketches, useSketchesOf } from "./AgentCursors";
import { AgentStrip } from "./AgentStrip";
import { camOf } from "./camPlace";
import { EdgeGlow } from "../EdgeGlow";
import { canvasFamily } from "../../lib/design/agents";
import { useCanvasFamily, useDesignAgents } from "../../lib/design/liveAgents";
import { boxCentre, nodeBoxes } from "../../lib/design/presence";
import { newestFile, shownFile } from "../../lib/design/sketches";
import { union } from "../../lib/design/geometry";
import { useView } from "../../lib/design/viewPrefs";
import { RULER } from "./Rulers";
import { CommentsLayer } from "./CommentsLayer";
import { PresentView } from "./PresentView";
import { canvasSizes, makeActions, pageOf, sketchedAt, userMoved } from "./actions";
import { DesignCanvas, type CanvasInput } from "./Canvas";
import { FloatingChat } from "./FloatingChat";
import { Inspector } from "./Inspector";
import { handleDesignKey, handleDesignKeyUp } from "./keys";
import { Layers } from "./Layers";
import { Pages } from "./Pages";
import { SHORTCUTS_EVENT } from "./menus";
import { ShortcutSheet } from "./ShortcutSheet";
import { TopBar } from "./TopBar";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));
const INSPECTOR_W = 264;

interface Target {
  leaf: string;
  chat: number;
  cwd: string;
  panelKey: string;
}

/** The chat Design mode works on (modeRules.designLeaf) with its project folder and the key its view is stored under. */
function useTarget(): Target | null {
  return useStore(
    useShallow((st) => {
      const tab = st.tabs.find((t) => t.id === st.activeTab);
      if (!tab) return null;
      const ls = leaves(tab.root);
      const rs = new Map(ls.map((l) => [l.id, resolveTarget(l.target, st)]));
      const pick = designLeaf(ls.map((l) => ({ id: l.id, chat: rs.get(l.id)?.chat ?? null })), tab.focus);
      if (!pick) return null;
      const r = rs.get(pick.leaf)!;
      const cwd = r.session?.cwd ?? useChats.getState().chats[pick.chat]?.cwd ?? st.chatInfos[pick.chat]?.cwd ?? r.startingChat?.cwd ?? r.starting?.cwd ?? "";
      // The same key the session's other panels use (SessionView's panelKey), so a view survives switching modes.
      return { leaf: pick.leaf, chat: pick.chat, cwd, panelKey: r.session ? sessionKey(r.session) : `chat:${pick.chat}` };
    }),
  );
}

export function DesignMode({ active }: { active: boolean }) {
  const target = useTarget();
  if (!target || !target.cwd) return <NoChat />;
  return <DesignSpace key={target.panelKey} target={target} active={active} />;
}

function DesignSpace({ target, active }: { target: Target; active: boolean }) {
  const { panelKey, chat, cwd } = target;
  const ui = useDesign((s) => s.ui[panelKey] ?? DEFAULT_UI);
  const entry = useDesign((s) => (ui.rel ? (s.docs[s.byRel[`${cwd}\n${ui.rel}`]] ?? null) : null));
  const shell = useDesignShell();
  const [files, setFiles] = useState<DesignFile[] | null>(null);
  const [openErr, setOpenErr] = useState<string | null>(null);
  const [presenting, setPresenting] = useState(false);
  const [sizing, setSizing] = useState(false);
  const [shortcuts, setShortcuts] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  /** The other files offered in a toast (once each). */
  const offered = useRef(new Set<string>());
  const input = useRef<CanvasInput>({ space: false, edit: null });
  const actions = useMemo(() => makeActions(panelKey, cwd), [panelKey, cwd]);
  panelCwds.set(panelKey, cwd);

  // The project's design files; the newest opens when the view has none yet.
  const refresh = () =>
    api()
      .designList(cwd)
      .then(setFiles)
      .catch((e) => {
        setFiles([]);
        setOpenErr(msg(e));
      });
  useEffect(() => {
    if (!active) return;
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cwd, active, entry?.rel]);
  useEffect(() => {
    if (ui.rel || !files?.length) return;
    setUi(panelKey, { rel: files[0].rel });
  }, [files, ui.rel, panelKey]);
  useEffect(() => {
    if (!ui.rel || entry) return;
    let live = true;
    setOpenErr(null);
    const rel = ui.rel;
    loadDoc(cwd, rel).catch(async (e) => {
      // A file remembered from before a restart may be gone by now: the newest one instead, or the start.
      const list = await api().designList(cwd).catch(() => null);
      if (!live) return;
      if (!list || list.some((f) => f.rel === rel)) return setOpenErr(msg(e));
      setFiles(list);
      setUi(panelKey, { rel: list[0]?.rel ?? null, page: null, selection: [] });
    });
    return () => {
      live = false;
    };
  }, [ui.rel, entry, cwd, panelKey]);

  // An agent here made or opened a design file: the project's first one opens by itself; another one than the one on
  // screen is offered, never swapped in under the person.
  useEffect(() => {
    if (!active) return;
    const offs = [
      api().onDesignChanged((e) => {
        if (e.author?.kind !== "agent" || e.kind === "measure" || !canvasFamily(chat, useStore.getState().chatInfos).includes(e.author.chat ?? -1)) return;
        const rel = getUi(panelKey).rel;
        if (!rel) return void refresh();
        if (offered.current.has(e.path) || e.path.endsWith(`/${rel}`)) return;
        offered.current.add(e.path);
        void api().designList(cwd).then((list) => {
          const f = list.find((x) => e.path.endsWith(`/${x.rel}`));
          // (A chat of the same folder may work in a folder of its own.)
          if (!f || getUi(panelKey).rel === f.rel) return;
          useStore.getState().toast(`Your agent works in ${baseName(f.rel).replace(".coool-design.json", "")}`, "info", { action: { label: "Open it", run: () => setUi(panelKey, { rel: f.rel, page: null, selection: [] }) }, ms: 8000 });
        }, () => {});
      }),
    ];
    return () => offs.forEach((f) => f());
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [active, panelKey, chat, cwd]);

  // The agent's changes are in front of the person now: the header button's dot has done its job.
  useEffect(() => {
    if (active) clearUnseen(chat);
  }, [active, chat, entry?.version]);
  // The keyboard works as soon as the mode opens.
  useEffect(() => {
    if (active && (!document.activeElement || document.activeElement === document.body)) root.current?.focus({ preventScroll: true });
  }, [active]);

  // ⌘Z / ⇧⌘Z are the Edit menu's (lib/menuUndo.ts): while the mode shows, they are this file's undo and redo, except
  // in a text field (its own undo) or under a dialog.
  const hasDoc = !!entry;
  useEffect(() => {
    if (!active || !hasDoc) return;
    return claimMenuUndo((redo) => {
      const el = document.activeElement as HTMLElement | null;
      if (!document.hasFocus() || el?.closest?.("input, textarea, [contenteditable='true'], [role='dialog']")) return false;
      void (redo ? actions.redo() : actions.undo());
      return true;
    });
  }, [active, hasDoc, actions]);

  useEffect(() => {
    const on = () => active && setShortcuts(true);
    window.addEventListener(SHORTCUTS_EVENT, on);
    return () => window.removeEventListener(SHORTCUTS_EVENT, on);
  }, [active]);

  // The open file is watched while this panel shows it: an outside edit reloads it live.
  const watchRel = entry?.rel;
  useEffect(() => (active && watchRel && cwd ? watchDesignFile(cwd, watchRel) : undefined), [active, watchRel, cwd]);
  const outsideNote = useDesign((s) => (entry ? !!s.outside[entry.path] : false));
  const fileGone = useDesign((s) => (entry ? !!s.gone[entry.path] : false));
  const doc = entry?.doc ?? null;
  const page = doc ? pageOf(doc, ui.page) : "";
  const selection = useMemo(() => (doc ? ui.selection.filter((i) => doc.nodes[i]) : []), [doc, ui.selection]);

  // Agents at work here (APP_SPEC "Agents at work on the canvas"): this chat's, its helpers' and sub-agents'.
  const agents = useDesignAgents(chat, active);
  const family = useCanvasFamily(chat);
  const lit = agents.some((a) => a.busy && a.draws);
  const rulers = useView((s) => s.rulers);
  // Before the project has a design file, the agent's first step is sketched on the empty stage.
  const first = !entry && !ui.rel;
  const sketches = useSketchesOf(cwd, entry?.rel ?? null, family);
  const camKey = first ? `sketch:${panelKey}` : camStoreKey(panelKey, entry?.rel ?? "", page);
  const stage = useRef<HTMLDivElement>(null);
  const stageSize = () => canvasSizes.get(panelKey) ?? { w: stage.current?.clientWidth ?? 800, h: stage.current?.clientHeight ?? 600 };
  useEffect(() => {
    if (!active || !entry) return;
    shownFile.set(chat, { cwd, rel: entry.rel, page });
    return () => void shownFile.delete(chat);
  }, [active, chat, cwd, entry?.rel, page]); // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (files?.length) newestFile.set(cwd, files[0].rel);
  }, [cwd, files]);
  /** Where an agent that has touched nothing yet waits: by the selection, else in the middle of the view. */
  const agentHome = (i: number) => {
    const cam = camOf(camKey);
    const size = stageSize();
    const at = (doc && boxCentre(nodeBoxes(doc, selection))) ?? { x: cam.x + size.w / 2 / cam.zoom, y: cam.y + size.h / 2 / cam.zoom };
    return { x: at.x + (i * 90) / cam.zoom, y: at.y + (i * 36) / cam.zoom };
  };
  const goTo = (at: { x: number; y: number }, to: string) => {
    if (to !== page) setUi(panelKey, { page: to, selection: [] });
    const { zoom } = actions.camera();
    const size = stageSize();
    actions.cameraTo({ x: at.x - size.w / 2 / zoom, y: at.y - size.h / 2 / zoom, zoom }, 320);
  };
  // What is being sketched comes into view while the person hasn't moved the canvas themselves.
  const sketchTop = sketches.filter((d) => !d.landed && (first || d.page === page)).flatMap((d) => d.boxes.filter((b) => !d.boxes.some((x) => x.id === b.parent)));
  const sketchKey = sketchTop.map((b) => [b.id, ...[b.x, b.y, b.w, b.h].map((v) => Math.round(v / 80))].join(":")).join(" ");
  useLayoutEffect(() => {
    if (sketchTop.length) sketchedAt.set(camKey, sketchTop);
    return () => void sketchedAt.delete(camKey);
  }, [sketchKey, camKey]); // eslint-disable-line react-hooks/exhaustive-deps
  // Once it is over (it landed, or came to nothing) the page's own content is what the view follows again.
  const wasSketching = useRef("");
  useEffect(() => {
    const over = !sketchKey && wasSketching.current === camKey;
    wasSketching.current = sketchKey ? camKey : "";
    if ((!sketchKey && !over) || userMoved.has(camKey)) return;
    const box = union([...sketchTop, ...(doc ? nodeBoxes(doc, childrenOf(doc, page).filter((i) => doc.nodes[i]?.visible !== false)) : [])]);
    const size = stageSize();
    const next = box ? fitCamera(box, size, 56, 1) : { x: -size.w / 2, y: -size.h / 2, zoom: 1 };
    useCams.setState((s) => ({ cams: { ...s.cams, [camKey]: next } }));
  }, [sketchKey, camKey]); // eslint-disable-line react-hooks/exhaustive-deps
  // The selection on screen (canvas px), which the floating chat's default spot keeps clear of.
  const cam = useCams((s) => (entry ? s.cams[camStoreKey(panelKey, entry.rel, page)] : undefined));
  const chatAvoid = useMemo(() => {
    if (!doc || !cam || selection.length === 0) return null;
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    for (const id of selection) {
      const n = doc.nodes[id];
      const a = absOf(doc, id);
      x0 = Math.min(x0, a.x);
      y0 = Math.min(y0, a.y);
      x1 = Math.max(x1, a.x + n.w);
      y1 = Math.max(y1, a.y + n.h);
    }
    // Room for the frame name above and the W × H pill below, which belong to the selection too.
    return { x: (x0 - cam.x) * cam.zoom, y: (y0 - cam.y) * cam.zoom - 20, w: (x1 - x0) * cam.zoom, h: (y1 - y0) * cam.zoom + 50 };
  }, [doc, cam, selection]);

  // ---- tell the backend what the person sees (the agent's design_context) ----
  const sync = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const latest = useRef({ chat, cwd, rel: entry?.rel ?? null, page, selection, pins: ui.pins });
  latest.current = { chat, cwd, rel: entry?.rel ?? null, page, selection, pins: ui.pins };
  const schedule = useRef(() => {});
  schedule.current = () => {
    clearTimeout(sync.current);
    sync.current = setTimeout(() => {
      const l = latest.current;
      if (!l.rel) return;
      const cam = useCams.getState().cams[camStoreKey(panelKey, l.rel, l.page)] ?? { x: 0, y: 0, zoom: 1 };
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
      const k = camStoreKey(panelKey, latest.current.rel ?? "", latest.current.page);
      if (s.cams[k] !== p.cams[k]) schedule.current();
    });
  }, [active, panelKey]);
  useEffect(() => {
    if (!active) return;
    return () => {
      clearTimeout(sync.current);
      void api().designUnsync(chat).catch(() => {});
    };
  }, [active, chat]);

  // ---- keyboard: only while focus is inside the mode and not in a field (keys.ts) ----
  const present = () => {
    if (!doc || !entry) return;
    const pg = doc.pages.find((p) => p.id === page);
    if (!pg || !topFrames(doc, pg).length) return useStore.getState().toast("Add a frame to present. Prototypes play top-level frames.", "info");
    setPresenting(true);
  };
  const onKeyDown = (e: React.KeyboardEvent) => {
    if (!entry || !doc) return;
    // ⌘↩ presents (not from a text field, where it sends).
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey) && !(e.target as HTMLElement).closest?.("input, textarea, select, [contenteditable='true']")) {
      e.preventDefault();
      e.stopPropagation();
      return present();
    }
    handleDesignKey(e, { actions, doc, page, selection, tool: ui.tool, input, file: entry?.path, shortcuts: () => setShortcuts((v) => !v), collapseAll: () => setUi(panelKey, { collapsed: Object.keys(doc.nodes).filter((id) => doc.nodes[id]?.children?.length) }) });
  };

  // Focus that fell to the page (a closed menu, a removed field) still drives the canvas: keys typed at <body> go to
  // the same handler, so V, R, T and ⌫ never silently stop working.
  const keyRef = useRef(onKeyDown);
  keyRef.current = onKeyDown;
  useEffect(() => {
    if (!active) return;
    const on = (e: KeyboardEvent) => {
      if (e.defaultPrevented || (document.activeElement && document.activeElement !== document.body)) return;
      if (document.querySelector("[role='dialog'][aria-modal='true']")) return;
      root.current?.focus({ preventScroll: true });
      keyRef.current(e as unknown as React.KeyboardEvent);
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, [active]);

  const createFile = async (name: string) => {
    const ok = await actions.createFile(name);
    if (ok) void refresh();
    return ok;
  };
  const exportName = doc ? (() => {
    const id = selection[0] ?? childrenOf(doc, page).find((i) => doc.nodes[i]?.type === "frame" || doc.nodes[i]?.type === "component");
    return id ? (doc.nodes[id]?.name || id) : null;
  })() : null;
  const addFrame = () => actions.addFrame(ui.preset === "custom" ? "iphone" : ui.preset);

  // ---- the rail's edge: drag to resize (200-360), double-click for the default ----
  const resize = (e: React.PointerEvent) => {
    e.preventDefault();
    const x0 = e.clientX;
    const w0 = shell.railWidth;
    setSizing(true);
    const move = (m: PointerEvent) => shell.setRailWidth(w0 + m.clientX - x0, false);
    const up = (m: PointerEvent) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      shell.setRailWidth(w0 + m.clientX - x0);
      setSizing(false);
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const railShown = shell.railOpen && !!entry;
  const inspectorShown = ui.inspectorOpen !== false && !!entry;

  return (
    <div
      ref={root}
      tabIndex={-1}
      onKeyDown={onKeyDown}
      onKeyUp={(e) => handleDesignKeyUp(e, { input })}
      onBlur={() => (input.current.space = false)}
      className="flex h-full min-w-0 flex-col bg-bg outline-none"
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
        railShown={railShown}
        railWidth={railShown ? shell.railWidth : 0}
        inspectorWidth={inspectorShown ? INSPECTOR_W : 0}
        inspectorShown={inspectorShown}
        onRail={() => shell.setRailOpen(!shell.railOpen)}
        onPresent={present}
        onCreateFile={createFile}
        onPickFile={(rel) => setUi(panelKey, { rel, page: null, selection: [] })}
        exportName={exportName}
        onShortcuts={() => setShortcuts(true)}
      />
      <div className="flex min-h-0 flex-1">
        {/* The rail keeps its inner width while the outer one animates, so nothing reflows mid-slide. */}
        <aside
          className={cx("relative shrink-0 overflow-hidden border-hairline bg-panel", railShown && "border-r", !sizing && "transition-[width] duration-[180ms] ease-out")}
          style={{ width: railShown ? shell.railWidth : 0 }}
          inert={!railShown}
          aria-hidden={!railShown}
          data-design-rail
        >
          {entry && doc && (
            <div className="flex h-full flex-col" style={{ width: shell.railWidth }}>
              {/* The sidebar's own tabs (Recent / Projects): quiet words, the current one on a soft grey pill. */}
              <div role="tablist" aria-label="Left panel" className="flex h-9 shrink-0 items-center gap-1 px-4" data-design-rail-tabs>
                {(["layers", "assets"] as const).map((v) => (
                  <button
                    key={v}
                    type="button"
                    role="tab"
                    aria-selected={shell.railTab === v}
                    onClick={() => shell.setRailTab(v)}
                    data-design-rail-tab={v}
                    className={cx("d-primary h-7 rounded-[6px] px-2 capitalize transition-colors duration-150", shell.railTab === v ? "bg-hover text-fg" : "text-dim hover:bg-hover hover:text-fg")}
                  >
                    {v}
                  </button>
                ))}
              </div>
              <div className="min-h-0 flex-1">
                {shell.railTab === "layers" ? (
                  <div className="flex h-full min-h-0 flex-col">
                    <Pages panelKey={panelKey} actions={actions} doc={doc} page={page} />
                    <div className="min-h-0 flex-1">
                      <Layers panelKey={panelKey} actions={actions} doc={doc} page={page} selection={selection} collapsed={ui.collapsed} onAddFrame={addFrame} />
                    </div>
                  </div>
                ) : (
                  <Assets panelKey={panelKey} actions={actions} doc={doc} cwd={cwd} version={entry.version} selection={selection} />
                )}
              </div>
            </div>
          )}
          {railShown && (
            <div onPointerDown={resize} onDoubleClick={() => shell.setRailWidth(RAIL_DEFAULT)} title="Drag to resize, double-click to reset" className="group absolute inset-y-0 right-0 z-10 w-[7px] cursor-col-resize" data-design-rail-edge>
              <span className={cx("mx-auto block h-full w-[2px] bg-fg opacity-0 transition-opacity duration-150 group-hover:opacity-40", sizing && "opacity-60")} />
            </div>
          )}
        </aside>

        <div
          ref={stage}
          data-design-stage
          // A component dragged from Assets (Assets.tsx, pointer events) marks the stage while it is over it.
          className="relative flex min-w-0 flex-1 flex-col transition-shadow duration-150 data-[design-dropping]:shadow-[inset_0_0_0_2px_color-mix(in_oklab,var(--status-running)_55%,transparent)]"
        >
          {entry && doc ? (
            <>
              <DesignCanvas panelKey={panelKey} cwd={cwd} actions={actions} entry={entry} ui={ui} input={input} onAddFrame={addFrame} />
              {outsideNote && !fileGone && (
                <div className="pointer-events-none absolute left-1/2 top-3 -translate-x-1/2 rounded-full border border-hairline bg-panel px-3 py-1 text-small text-dim shadow-sm" role="status" data-design-outside>
                  {NOTE_TEXT}
                </div>
              )}
              {fileGone && (
                <div className="absolute inset-x-3 top-3 mx-auto max-w-md rounded-lg border border-hairline bg-panel px-3 py-2 text-small text-dim shadow-sm" role="status" data-design-gone>
                  {goneText(entry.rel)}
                </div>
              )}
            </>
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
          ) : sketches.length ? (
            // The project's first design, still being written: its sketch on the empty stage.
            <div className="pointer-events-none relative min-h-0 flex-1 overflow-hidden" data-design-first>
              <EdgeGlow on={lit} radius={0} quiet />
              <div className="absolute inset-0 z-[5]">
                <Sketches sketches={sketches} camKey={camKey} path={camKey} page={null} />
                <AgentCursors path={camKey} doc={null} camKey={camKey} page="" family={family} agents={agents} home={agentHome} />
              </div>
            </div>
          ) : (
            <div className="flex min-h-0 flex-1 flex-col items-center justify-center gap-2 px-8 text-center" data-design-empty>
              <IDesign size={30} className="mb-1 text-faint" />
              <div className="text-base font-semibold text-fg">Design with your agent</div>
              <div className="max-w-[340px] text-small text-dim">Draw screens on an open canvas, or ask your agent below to design one and watch it appear.</div>
              <div className="max-w-[340px] text-[11.5px] leading-snug text-faint">Saved in this project as design/&lt;name&gt;.coool-design.json, so it diffs in git.</div>
              <div className="mt-2">
                <Button variant="primary" onClick={() => void createFile("main")} data-design-create>
                  Create a design file
                </Button>
              </div>
            </div>
          )}
          {entry && doc && (
            <>
              <EdgeGlow on={lit} radius={0} quiet />
              <AgentStrip agents={agents} path={entry.path} doc={doc} page={page} camKey={camKey} size={canvasSizes.get(panelKey)} inset={rulers ? RULER : 0} onGo={goTo} />
            </>
          )}
          {entry && doc && (
            <div className="pointer-events-none absolute inset-0 z-[5] overflow-hidden" data-design-overlays>
              <Sketches sketches={sketches} camKey={camKey} path={entry.path} page={page} />
              <AgentCursors path={entry.path} doc={doc} camKey={camKey} page={page} family={family} agents={agents} home={agentHome} />
              <CommentsLayer cwd={cwd} entry={entry} ui={ui} panelKey={panelKey} camKey={camStoreKey(panelKey, entry.rel, page)} page={page} />
            </div>
          )}
          <ShortcutSheet open={shortcuts} onClose={() => { setShortcuts(false); root.current?.focus({ preventScroll: true }); }} />
          <FloatingChat chatId={chat} rel={entry?.rel ?? null} doc={doc} page={page} selection={selection} pins={ui.pins} onOpenCode={() => useStore.getState().setAppMode("code")} avoid={chatAvoid} />
        </div>

        {inspectorShown && entry && doc && (
          <aside className="flex shrink-0 flex-col border-l border-hairline bg-panel" style={{ width: INSPECTOR_W }} data-design-inspector>
            {/* Just the design properties: links stay in the file and the agent's tools, the person isn't shown them. */}
            <div className="min-h-0 flex-1">
              <Inspector panelKey={panelKey} actions={actions} doc={doc} selection={selection} />
            </div>
          </aside>
        )}
      </div>
      <AnimatePresence>{presenting && entry && doc && <PresentView key="present" entry={entry} cwd={cwd} page={page} selection={selection} onClose={() => setPresenting(false)} />}</AnimatePresence>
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

/** No chat in the focused pane: Design mode offers the project folders it knows and starts a chat in one. */
function NoChat() {
  const sessions = useStore((s) => s.sessions);
  const setSheet = useStore((s) => s.setSheet);
  const setMode = useStore((s) => s.setAppMode);
  const recents = useMemo(() => recentProjects(sessions, 6), [sessions]);
  return (
    <div className="flex h-full min-h-0 flex-col items-center justify-center gap-2 overflow-y-auto bg-bg px-8 py-10 text-center" data-design-panel data-design-nochat>
      <IDesign size={30} className="mb-1 text-faint" />
      <div className="text-base font-semibold text-fg">Design with your agent</div>
      <div className="max-w-[380px] text-small text-dim">Design mode works on a chat: its project folder holds the design files and its agent draws on the canvas with you. Pick a project to start one.</div>
      <div className="mt-3 flex w-full max-w-[420px] flex-col gap-1" data-design-recents>
        {recents.length === 0 && <div className="text-small text-faint">No recent projects yet.</div>}
        {recents.map((r) => (
          <button
            key={r.path}
            type="button"
            data-design-start={r.path}
            onClick={() => setSheet({ kind: "new", cwd: r.path })}
            className="group flex h-11 items-center gap-3 rounded-[10px] border border-hairline px-3 text-left outline-none transition-colors duration-150 hover:bg-hover focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)] active:bg-press"
          >
            <IFolder size={16} className="shrink-0 text-dim" />
            <span className="min-w-0 flex-1">
              <span className="block truncate text-base text-fg">{baseName(r.path)}</span>
              <span className="block truncate text-[11.5px] text-faint">{homeShort(r.path)}</span>
            </span>
            <span className="shrink-0 text-small text-dim opacity-0 transition-opacity duration-150 group-hover:opacity-100 group-focus-visible:opacity-100">Start a chat here</span>
          </button>
        ))}
      </div>
      <div className="mt-3 flex gap-2">
        <Button variant="primary" onClick={() => setSheet({ kind: "new" })} data-design-new-chat>
          <IPlus size={13} /> New chat…
        </Button>
        <Button variant="outline" onClick={() => setMode("code")}>
          Back to Code mode
        </Button>
      </div>
    </div>
  );
}
