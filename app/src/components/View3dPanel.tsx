// The 3D panel (APP_SPEC "3D panel (Davids View)"): Blender, running hidden as the engine of this chat's project,
// its real viewport streamed into a native page laid over the panel's body (lib/view3d.ts), with the engine's own
// mouse controls (orbit, pan, zoom, select, pins). A slim header in coool's style: the project, a status dot and a ⋯
// menu (Restart engine, Open in Blender, Show project folder, Stop engine). The engine starts when the panel shows and
// stops a few minutes after its project's last 3D panel closed (app/src-tauri/src/view3d/).

import { useEffect, useRef, useState } from "react";
import { api } from "../lib/backend";
import { showMenu } from "../lib/contextMenu";
import { folderName, homeShort } from "../lib/format";
import { onOverlays, overlayCovers } from "../lib/overlays";
import { closeEngine, hidePage, onMessage, openEngine, placePage, readMessages, useView3d } from "../lib/view3d";
import { errorHint, errorTitle } from "../lib/view3dRules";
import { MOCK_VIEW3D_URL, mockViewportDoc } from "../lib/mockView3d";
import { useStore } from "../store";
import { Spinner } from "./DevicePanel";
import { IClose, ICube, IMore } from "./icons";
import { Button, cx, IconButton } from "./primitives";

const msg = (e: unknown) => (e instanceof Error ? e.message : String(e));

type Dot = "starting" | "live" | "stopped" | "error";

/** The status dot: starting (blue, breathing), live (green), stopped (hollow grey), error (red). */
function StatusDot({ dot, title }: { dot: Dot; title: string }) {
  return (
    <span className="inline-flex shrink-0 items-center" title={title} data-view3d-dot={dot}>
      <span
        className={cx(
          "size-[7px] rounded-full",
          dot === "live" && "bg-[var(--status-done,#30a46c)]",
          dot === "starting" && "breathe bg-[var(--status-running)]",
          dot === "stopped" && "border border-[var(--faint)]",
          dot === "error" && "bg-[var(--error)]",
        )}
      />
    </span>
  );
}

export function View3dPanel({ panelKey, chat, cwd, active, onClose }: { panelKey: string; chat: number | null; cwd: string; active: boolean; onClose: () => void }) {
  const project = useView3d((s) => s.projectOf[panelKey]);
  const state = useView3d((s) => (project ? s.byProject[project] : undefined));
  const [openErr, setOpenErr] = useState<string | null>(null);
  // Showing: the engine is wanted. Hidden, switched or unmounted: let it go (it idles out after a few minutes).
  // The chat arrives once: a new chat's panel is made before its first message makes it a session. That must not
  // close the engine's page and make it again (the new page would announce the selection and pins again, and the
  // chips just sent with the message would come back): the holder follows the chat, the page stays.
  const opened = useRef<number | null | undefined>(undefined);
  useEffect(() => {
    if (!active || !cwd) return;
    opened.current = chat;
    openEngine(panelKey, cwd, chat).then(
      () => setOpenErr(null),
      (e) => setOpenErr(msg(e)),
    );
    return () => {
      opened.current = undefined;
      closeEngine(panelKey);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps -- `chat` is handled by the effect below
  }, [active, panelKey, cwd]);
  useEffect(() => {
    if (!active || !cwd || opened.current === undefined || opened.current === chat) return;
    opened.current = chat;
    void openEngine(panelKey, cwd, chat).catch(() => {});
  }, [chat, active, panelKey, cwd]);
  const dir = project ?? cwd;
  const name = folderName(dir) || "Project";
  const dot: Dot = openErr ? "error" : !state ? "starting" : state.state;
  const dotTitle = dot === "live" ? `Live: Blender is running for ${name}` : dot === "starting" ? "Starting the 3D engine…" : dot === "stopped" ? "The 3D engine is stopped" : "The 3D engine isn't running";
  const toast = (e: unknown) => useStore.getState().toast(msg(e), "error");
  const restart = () => {
    if (dir) void api().view3dRestart(dir).catch(toast);
  };
  const menu = () =>
    void showMenu([
      { label: "Restart engine", action: restart },
      { label: "Open in Blender", action: () => void api().view3dOpenBlender(dir).catch(toast) },
      { label: "Show project folder", action: () => void api().view3dReveal(dir).catch(toast) },
      "-",
      { label: "Stop engine", enabled: dot === "live" || dot === "starting", action: () => void api().view3dStop(dir).catch(toast) },
    ]);
  return (
    <div className="flex h-full flex-col" data-view3d-panel={dot}>
      <div className="flex h-[40px] shrink-0 items-center gap-2 border-b border-hairline pl-3 pr-1.5">
        <ICube size={14} className="shrink-0 text-dim" />
        <span className="min-w-0 truncate text-small font-medium text-fg" title={homeShort(dir)} data-view3d-project={dir}>
          {name}
        </span>
        <StatusDot dot={dot} title={dotTitle} />
        <span className="min-w-0 flex-1" />
        <span className="contents" data-view3d-menu>
          <IconButton title="More: restart, open in Blender, show the folder, stop" onClick={menu}>
            <IMore size={15} />
          </IconButton>
        </span>
        <IconButton title="Close" onClick={onClose}>
          <IClose size={14} />
        </IconButton>
      </div>
      <div className="relative min-h-0 flex-1">
        {openErr ? (
          <Message title="The 3D panel couldn't open" text={openErr} />
        ) : !state || state.state === "starting" ? (
          <div className="flex h-full flex-col items-center justify-center gap-3 text-center" data-view3d-starting>
            <Spinner />
            <div className="text-small text-dim">Starting Blender for {name}…</div>
          </div>
        ) : state.state === "live" ? (
          <Surface panelKey={panelKey} chat={chat} url={state.url} active={active} project={name} />
        ) : state.state === "stopped" ? (
          <Message title="The 3D engine is stopped" text="Blender isn't running for this project. Start it to see the scene here." action={<Button variant="primary" onClick={restart} data-view3d-start>Start engine</Button>} />
        ) : (
          <Message
            title={errorTitle(state.code)}
            text={[state.message, errorHint(state.code)].filter(Boolean).join(" ")}
            detail={state.detail}
            code={state.code}
            action={
              <Button variant="primary" onClick={restart} data-view3d-retry>
                {state.code === "crashed" ? "Restart" : "Try again"}
              </Button>
            }
          />
        )}
      </div>
    </div>
  );
}

function Message({ title, text, detail, action, code }: { title: string; text: string; detail?: string | null; action?: React.ReactNode; code?: string }) {
  return (
    <div className="flex h-full flex-col items-center justify-center gap-2 px-8 text-center" data-view3d-error={code ?? ""}>
      <ICube size={28} className="mb-1 text-faint" />
      <div className="text-base font-semibold text-fg">{title}</div>
      <div className="max-w-[340px] text-small text-dim">{text}</div>
      {detail && <div className="selectable max-h-[120px] max-w-[380px] overflow-auto whitespace-pre-wrap text-left font-mono text-micro text-faint">{detail}</div>}
      {action && <div className="mt-2">{action}</div>}
    </div>
  );
}

/**
 * The page's spot: the native webview follows this element (ResizeObserver, window resizes, overlays, then animation
 * frames for 600 ms while springs settle), visible only while the panel shows it fully open and nothing draws over
 * it, as the Browser panel's page does. The browser mock frames a stand-in page instead.
 */
function Surface({ panelKey, chat, url, active, project }: { panelKey: string; chat: number | null; url: string; active: boolean; project: string }) {
  const ref = useRef<HTMLDivElement>(null);
  const covered = useStore((s) => s.palette || s.sheet !== null || s.settings !== null || s.appMode === "design");
  const theme = useStore((s) => s.theme);
  const native = api().nativeView3d;
  useEffect(() => {
    const el = ref.current;
    if (!el || !native) return;
    const panel = el.closest<HTMLElement>("[data-right-panel]");
    let raf = 0;
    let until = 0;
    const measure = () => {
      // Closing (the panel fades out): never make a page again, only hide one still there.
      if (!active) return hidePage(panelKey);
      const r = el.getBoundingClientRect();
      const clip = panel?.getBoundingClientRect();
      const inside = !!clip && r.left >= clip.left - 0.5 && r.right <= clip.right + 0.5 && r.top >= clip.top - 0.5 && r.bottom <= clip.bottom + 0.5 && r.width >= 40 && r.height >= 40;
      const shown = panel?.dataset.rightPanel === "view3d";
      const visible = active && shown && !covered && document.visibilityState === "visible" && inside && !overlayCovers(r);
      placePage(panelKey, url, theme, { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height), visible });
    };
    const tick = () => {
      measure();
      raf = performance.now() < until ? requestAnimationFrame(tick) : 0;
    };
    const kick = () => {
      until = performance.now() + 600;
      if (!raf) raf = requestAnimationFrame(tick);
    };
    const ro = new ResizeObserver(kick);
    ro.observe(el);
    if (panel) ro.observe(panel);
    if (panel?.parentElement) ro.observe(panel.parentElement);
    ro.observe(document.documentElement);
    const mo = new MutationObserver(kick);
    if (panel) mo.observe(panel, { attributes: true, attributeFilter: ["data-right-panel"] });
    window.addEventListener("resize", kick);
    document.addEventListener("visibilitychange", kick);
    const offOverlays = onOverlays(kick);
    measure();
    kick();
    return () => {
      cancelAnimationFrame(raf);
      ro.disconnect();
      mo.disconnect();
      window.removeEventListener("resize", kick);
      document.removeEventListener("visibilitychange", kick);
      offOverlays();
    };
  }, [panelKey, url, active, covered, theme, native]);
  useEffect(() => () => hidePage(panelKey), [panelKey]);
  // The page's selection and pins, while it shows.
  useEffect(() => {
    if (!active || !native) return;
    return readMessages(panelKey, chat);
  }, [panelKey, chat, active, native]);
  // The mock's framed page posts to this window instead.
  const frame = useRef<HTMLIFrameElement>(null);
  useEffect(() => {
    if (native) return;
    const on = (e: MessageEvent) => {
      if (e.source !== frame.current?.contentWindow || !e.data || typeof e.data.type !== "string") return;
      onMessage(panelKey, chat, e.data);
    };
    window.addEventListener("message", on);
    return () => window.removeEventListener("message", on);
  }, [native, panelKey, chat]);
  return (
    <div ref={ref} className="absolute inset-0 left-[2px] flex items-center justify-center bg-panel" data-view3d-native={native ? panelKey : undefined}>
      {native ? <span className="text-small text-faint">Loading the viewport…</span> : url === MOCK_VIEW3D_URL && <iframe ref={frame} title="3D viewport" srcDoc={mockViewportDoc(theme, project)} sandbox="allow-scripts" className="block size-full border-0" />}
    </div>
  );
}
