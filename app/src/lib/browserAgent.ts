// A chat's agent driving its Browser panel (APP_SPEC "Agent browser tools"; app/src-tauri/src/device/web.rs).
//
// The strip owns two selections. A tool request changes only current, even when the panel is hidden.

import { useEffect, useState } from "react";
import { create } from "zustand";
import { useStore, type BrowserTabs } from "../store";
import { api, type BrowserActivity, type BrowserAgentRequest, type BrowserAgentTab } from "./backend";
import { closeNative, ensureNative, nativeId, onNatives, tabKey, useBrowserState } from "./browser";
import { useChats } from "./chat";
import { sessionKey } from "./types";

/** The panel key (as in `store.rightPanel`) of a chat's session view (the same rule as `resolveTarget`). */
export function chatPanelKey(chat: number): string {
  const st = useStore.getState();
  const key = st.chatOwner[chat];
  if (key && st.allSessions.some((s) => sessionKey(s) === key)) return key;
  return `chat:${chat}`;
}

/** The chat a panel key belongs to, if any. */
function panelChat(key: string): number | null {
  if (key.startsWith("chat:")) return Number(key.slice(5));
  const s = useStore.getState().allSessions.find((x) => sessionKey(x) === key);
  return s?.chat ?? null;
}

/** The latest agent action per chat (for ~3 s it shows as "Agent is browsing"). */
export const useBrowserAgent = create<{ byChat: Record<number, BrowserActivity & { at: number }> }>(() => ({ byChat: {} }));

function clearAgentMark(chat: number) {
  if (!useBrowserAgent.getState().byChat[chat]) return;
  useBrowserAgent.setState((s) => {
    const byChat = { ...s.byChat };
    delete byChat[chat];
    return { byChat };
  });
}

/** The chat's latest agent action on its browser while it is recent (`ms`), else null; re-renders when it expires. */
export function useAgentBrowsing(chat: number | null | undefined, ms = 3000): (BrowserActivity & { at: number }) | null {
  const a = useBrowserAgent((s) => (chat == null ? undefined : s.byChat[chat]));
  // The `at` of the action that has expired.
  const [expired, setExpired] = useState<number | null>(null);
  useEffect(() => {
    if (!a) return;
    const t = setTimeout(() => setExpired(a.at), Math.max(0, a.at + ms - Date.now()));
    return () => clearTimeout(t);
  }, [a, ms]);
  return a && expired !== a.at ? a : null;
}

function tabsOf(key: string, b: BrowserTabs | undefined): { tabs: BrowserAgentTab[]; active: number | null } {
  if (!b) return { tabs: [], active: null };
  const states = useBrowserState.getState().byKey;
  return {
    tabs: b.tabs.slice(0, 128).map((t) => {
      const k = tabKey(key, t.id);
      const web = t.page.kind === "web";
      const url = t.page.kind === "web" ? states[k]?.url || t.url || t.page.url : "";
      return {
        agent: t.agent,
        current: b.current === t.id,
        tab: t.id,
        kind: web ? "web" : "start",
        id: web ? nativeId(k) : null,
        url: url.slice(0, 16384),
        title: (states[k]?.title || t.title || "").slice(0, 512),
      };
    }),
    active: b.tabs.length ? b.active : null,
  };
}

const sent = new Map<number, string>();
// A late acknowledgment of an old selection must never undo a close.
let syncing = Promise.resolve();
let queued = false;
function sync() {
  if (queued) return;
  queued = true;
  queueMicrotask(() => {
    queued = false;
    const st = useStore.getState();
    const chats = new Set<number>(sent.keys());
    for (const key of Object.keys(st.browser)) {
      const c = panelChat(key);
      if (c !== null) chats.add(c);
    }
    for (const chat of chats) {
      const key = chatPanelKey(chat);
      const { tabs, active } = tabsOf(key, st.browser[key]);
      const body = JSON.stringify([tabs, active]);
      if (sent.get(chat) === body) continue;
      if (!tabs.length) sent.delete(chat);
      else sent.set(chat, body);
      syncing = syncing.then(() => api().browserAgentSync(chat, tabs, active)).catch(() => {
        if (sent.get(chat) === body) sent.delete(chat);
      });
    }
  });
}

/** The web tab `tab` of `key`'s panel, with a webview (opened hidden if no panel shows it). */
function ensure(key: string, tab: number) {
  const t = useStore.getState().browser[key]?.tabs.find((x) => x.id === tab);
  if (t?.page.kind === "web") ensureNative(tabKey(key, t.id), t.page);
}

function handle(r: BrowserAgentRequest & { request?: number }) {
  const key = chatPanelKey(r.chat);
  const st = useStore.getState();
  switch (r.op) {
    case "open":
    case "new": {
      if (!r.request) return;
      st.openBrowser(key, { kind: "web", url: r.url }, { agent: r.request });
      const t = useStore.getState().browser[key]?.tabs.find((t) => t.agent === r.request);
      if (t) ensure(key, t.id);
      break;
    }
    case "switch": {
      const b = st.browser[key];
      if (!b?.tabs.some((t) => t.id === r.tab && t.page.kind === "web")) return;
      useStore.setState({ browser: { ...st.browser, [key]: { ...b, current: r.tab } } });
      ensure(key, r.tab);
      break;
    }
    case "ensure":
      ensure(key, r.tab);
      break;
    case "close": {
      const b = st.browser[key];
      if (b?.active === r.tab || b?.tabs.find((t) => t.id === r.tab)?.agent == null) return;
      closeNative(tabKey(key, r.tab));
      st.closeBrowserTab(key, r.tab);
      break;
    }
  }
  sync();
}

/** Chats whose agent acted on their browser during the current turn. */
const acted = new Set<number>();

let started = false;
/** Wires the sync, the requests and the activity (once, at startup). */
export function startBrowserAgent() {
  if (started) return;
  started = true;
  useStore.subscribe((s, prev) => {
    if (s.browser !== prev.browser || s.chatOwner !== prev.chatOwner || s.allSessions !== prev.allSessions) sync();
  });
  useBrowserState.subscribe(sync);
  onNatives(sync);
  api().onBrowserAgent(handle);
  api().onBrowserActivity((a) => {
    acted.add(a.chat);
    // `end`: the agent's run (a pilot run) is over, so the marks go off now rather than 3 s later.
    if (a.kind === "end") clearAgentMark(a.chat);
    else useBrowserAgent.setState((s) => ({ byChat: { ...s.byChat, [a.chat]: { ...a, at: Date.now() } } }));
  });
  // A turn that ended isn't acting any more: its marks go off with it (they used to linger up to 3 s after).
  useChats.subscribe((s, prev) => {
    for (const id of acted) {
      if (prev.chats[id]?.turnStart != null && s.chats[id]?.turnStart == null) {
        acted.delete(id);
        clearAgentMark(id);
        // Its cursors in the page rest, then fade (the page draws them, device/web_agent.js).
        void api().browserPresenceEnd(id).catch(() => {});
      }
    }
  });
  sync();
}
