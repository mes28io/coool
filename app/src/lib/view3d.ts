// The 3D panel outside React (APP_SPEC "3D panel (Davids View)"): engines' states, each panel's page, and each
// chat's pick (selection and pins) for its composer.
//
// - Engines are per project (app/src-tauri/src/view3d/): `open` when a chat's 3D panel shows, `close` when it closes,
//   hides or its pane goes; states arrive as `view3d-state`.
// - The page (one per panel key) is a `Surface`. Today the only kind is `"webview"`: the engine's embed URL in a
//   native child webview laid over the panel's body like the Browser panel's pages (lib/browser.ts), hidden while
//   anything draws over it (sheets, the palette, popovers registered in lib/overlays.ts) and destroyed when the panel
//   closes. A `"native"` surface (the engine drawing with wgpu straight into a view coool places with the same
//   bounds, `davids view --native-parent`) is planned on the Davids side; it would take the same `place` / `hide` /
//   `close` calls.
// - While a page shows, its messages are read a few times a second: `selection` / `pins` become the chat's pick.

import { create } from "zustand";
import { api, type BrowserBounds, type View3dMessage, type View3dState } from "./backend";
import { onPanelRekey, useStore } from "../store";
import { judgeToastFirst } from "./view3dJudge";
import { applyMessage, EMPTY_PICK, type View3dPick } from "./view3dRules";

export type Surface = "webview";

/** Engine states by project (the real folder) and which project each panel key shows. */
export const useView3d = create<{ byProject: Record<string, View3dState>; projectOf: Record<string, string>; stats: Record<string, { fps?: number; triangles?: number }> }>(() => ({
  byProject: {},
  projectOf: {},
  stats: {},
}));

/** Chats whose agent called a davids tool while their 3D panel was closed: their panel opens (by itself) as soon as
 *  the chat is on screen. */
export const useView3dAsks = create<{ chats: Record<number, true> }>(() => ({ chats: {} }));

let asksWired = false;
/** Listens for the engine's "open this chat's 3D panel" asks (once). */
export function listenOpenAsks() {
  if (asksWired) return;
  asksWired = true;
  wire();
  api().onView3dOpenAsk(({ chat }) => useView3dAsks.setState((s) => ({ chats: { ...s.chats, [chat]: true } })));
}

/** Takes `chat`'s ask (true once). */
export function takeOpenAsk(chat: number): boolean {
  if (!useView3dAsks.getState().chats[chat]) return false;
  useView3dAsks.setState((s) => {
    const chats = { ...s.chats };
    delete chats[chat];
    return { chats };
  });
  return true;
}

/** Each chat's pick, by chat id: chips above its composer, sent with its next prompt. */
export const useView3dPicks = create<{ byChat: Record<number, View3dPick> }>(() => ({ byChat: {} }));

export function setPick(chat: number, f: (p: View3dPick) => View3dPick) {
  useView3dPicks.setState((s) => ({ byChat: { ...s.byChat, [chat]: f(s.byChat[chat] ?? EMPTY_PICK) } }));
}
export const clearPick = (chat: number) => setPick(chat, () => EMPTY_PICK);

let wired = false;
function wire() {
  if (wired) return;
  wired = true;
  api().onView3dState(({ project, ...state }) => {
    stateEvents++;
    useView3d.setState((s) => ({ byProject: { ...s.byProject, [project]: state as View3dState } }));
  });
  // The judge's block or the person's denial: one toast per chat per kind, the later ones silent.
  const judged = new Set<string>();
  api().onView3dJudge((e) => {
    if (e && typeof e.text === "string" && e.text && judgeToastFirst(judged, e.chat, e.kind)) useStore.getState().toast(e.text, e.kind === "blocked" ? "error" : "info");
  });
}
/** State events seen so far: an `open` answer older than one of them must not overwrite it. */
let stateEvents = 0;

// A new chat's panel moves to its session's key (store.movePanels): its page and project go along.
onPanelRekey((from, to) => {
  const p = pages.get(from);
  if (p) {
    pages.delete(from);
    pages.set(to, p);
  }
  useView3d.setState((s) => {
    if (!(from in s.projectOf)) return s;
    const projectOf = { ...s.projectOf, [to]: s.projectOf[from] };
    delete projectOf[from];
    return { projectOf };
  });
});

/** Panel `key` shows the engine of `cwd` for `chat`'s agent. */
export async function openEngine(key: string, cwd: string, chat: number | null) {
  wire();
  const seen = stateEvents;
  const r = await api().view3dOpen(key, cwd, chat);
  const { project, ...state } = r;
  // An engine already starting (an agent's call started it) can go live while this answer is on its way: the event
  // that said so is newer than this answer.
  const stale = stateEvents !== seen && !!useView3d.getState().byProject[project];
  useView3d.setState((s) => ({ projectOf: { ...s.projectOf, [key]: project }, byProject: stale ? s.byProject : { ...s.byProject, [project]: state as View3dState } }));
  return r;
}

/** Panel `key` is gone (closed, hidden by another panel, its pane closed): its page goes, its engine idles. */
export function closeEngine(key: string) {
  closePage(key);
  void api()
    .view3dClose(key)
    .catch(() => {});
}

// ---------- the page ----------

interface Page {
  id: string | null;
  url: string;
  theme: "dark" | "light";
  sent: BrowserBounds | null;
  want: BrowserBounds;
  busy: boolean;
  dead: boolean;
}
const pages = new Map<string, Page>();
const same = (a: BrowserBounds, b: BrowserBounds) => a.visible === b.visible && a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;

function flush(p: Page) {
  if (p.busy || p.dead || !p.id) return;
  const b = p.want;
  if (p.sent && (same(p.sent, b) || (!p.sent.visible && !b.visible))) return;
  p.busy = true;
  p.sent = b;
  api()
    .view3dViewBounds(p.id, b)
    .catch(() => {})
    .finally(() => {
      p.busy = false;
      flush(p);
    });
}

/** Lays panel `key`'s page (the engine at `url`) over `b`, opening it, or loading a new `url` (a restarted engine). */
export function placePage(key: string, url: string, theme: "dark" | "light", b: BrowserBounds) {
  const p = pages.get(key);
  if (!p) {
    const fresh: Page = { id: null, url, theme, sent: b, want: b, busy: true, dead: false };
    pages.set(key, fresh);
    api()
      .view3dViewOpen(url, theme, b)
      .then((id) => {
        fresh.id = id;
        fresh.busy = false;
        if (fresh.dead) return void api().view3dViewClose(id);
        flush(fresh);
      })
      .catch(() => pages.delete(key));
    return;
  }
  if (p.id && (p.url !== url || p.theme !== theme)) {
    p.url = url;
    p.theme = theme;
    void api()
      .view3dViewNavigate(p.id, url, theme)
      .catch(() => {});
  }
  p.want = b;
  flush(p);
}

export function hidePage(key: string) {
  const p = pages.get(key);
  if (!p) return;
  p.want = { ...p.want, visible: false };
  flush(p);
}

export function closePage(key: string) {
  const p = pages.get(key);
  if (!p) return;
  p.dead = true;
  pages.delete(key);
  if (p.id) void api().view3dViewClose(p.id).catch(() => {});
}

export const pageId = (key: string) => pages.get(key)?.id ?? null;

/** One page message for `chat`'s pick (and the panel's stats). */
export function onMessage(key: string, chat: number | null, m: View3dMessage) {
  if (m.type === "open-blender") {
    // The wall keeps the engine from launching apps: coool opens the newest .blend itself, once the engine has saved.
    const project = useView3d.getState().projectOf[key];
    if (project) setTimeout(() => void api().view3dOpenBlender(project).catch((e) => useStore.getState().toast(e instanceof Error ? e.message : String(e), "error")), 1500);
    return;
  }
  if (m.type === "stats") {
    const fps = typeof m.fps === "number" ? m.fps : undefined;
    const triangles = typeof m.triangles === "number" ? m.triangles : undefined;
    useView3d.setState((s) => ({ stats: { ...s.stats, [key]: { fps, triangles } } }));
    return;
  }
  if (chat !== null && (m.type === "selection" || m.type === "pins")) setPick(chat, (p) => applyMessage(p, m));
}

/** Reads panel `key`'s page messages every `ms` while it shows; returns the stop. */
export function readMessages(key: string, chat: number | null, ms = 400): () => void {
  let busy = false;
  const t = setInterval(() => {
    const id = pageId(key);
    if (!id || busy || document.visibilityState !== "visible") return;
    busy = true;
    void api()
      .view3dViewMessages(id)
      .then((ms) => ms.forEach((m) => onMessage(key, chat, m)))
      .catch(() => {})
      .finally(() => (busy = false));
  }, ms);
  return () => clearInterval(t);
}
