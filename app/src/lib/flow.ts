// The keyboard flow for a person running many chats (APP_SPEC "Flow"): which chats want the person now, read from the
// store (live state, the green dot, settle and snooze), and the moves: ⇧⌘↵ in a chat's composer sends and opens the
// next one (ChatComposer), ⌘] / ⌘[ open the next / previous one without sending (`useFlowKeys`). The order itself is
// pure: lib/flowRules.ts.

import { useEffect } from "react";
import { recentStampAt } from "../components/SidebarRecent";
import { leaves, seenAt, isUnseen, useStore } from "../store";
import { chatNeeds, chatStatus, useChats } from "./chat";
import { attention, type ChatDigest } from "./live";
import { keysCaptured } from "./macKeys";
import { isTyping } from "./questionKeys";
import { nextAfterSend, stepQueue, type FlowChat } from "./flowRules";
import { placeNow, subjectOfSession } from "./triage";
import { sessionKey } from "./types";

function digestNow(): ChatDigest {
  const st = useChats.getState();
  const d: ChatDigest = { needs: {}, status: {} };
  for (const c of Object.values(st.chats)) {
    if (!c.ready && !c.items.length) continue;
    d.status[c.id] = !c.running && st.handoff[c.id] ? "idle" : chatStatus(c);
    const n = chatNeeds(c);
    if (n) d.needs[c.id] = n;
  }
  return d;
}

/** The store's top-level sessions as the queue sees them now. */
export function flowChats(): FlowChat[] {
  const st = useStore.getState();
  const d = digestNow();
  const out: FlowChat[] = [];
  for (const s of st.sessions) {
    if (s.nested) continue;
    const a = attention(s, d);
    const key = sessionKey(s);
    const needs = !!a.needs;
    const unread = a.status === "idle" && isUnseen(st.seen, key, seenAt(s));
    // Only what could be listed is asked its place (settled, snoozed, archived): the rest is skipped anyway.
    const hidden = needs || unread ? placeNow(subjectOfSession(s, a)) !== "recent" : true;
    const at = recentStampAt(key) ?? s.last_event ?? s.updated;
    out.push({ key, needs, unread, hidden, since: at, at });
  }
  return out;
}

/** The session in the focused pane of the active tab (a chat by its session, once discovery linked them). */
export function focusedKey(): string | null {
  const st = useStore.getState();
  const tab = st.tabs.find((t) => t.id === st.activeTab);
  const leaf = tab ? leaves(tab.root).find((l) => l.id === tab.focus) : undefined;
  const t = leaf?.target;
  if (!t) return null;
  if (t.kind === "session") return t.key;
  if (t.kind === "chat") return st.chatOwner[t.id] ?? null;
  return st.ptyOwner[t.id] ?? null;
}

const open = (key: string) => useStore.getState().open({ kind: "session", key });

/** After ⇧⌘↵ sent from coool chat `chatId`: open the chat that wants the person next; none, stay (and say so). */
export function goNextAfterSend(chatId: number) {
  const current = useStore.getState().chatOwner[chatId] ?? focusedKey();
  const next = nextAfterSend(flowChats(), current);
  if (next) open(next);
  else useStore.getState().toast("Sent. Nothing else needs you right now", "info", { ms: 2200 });
}

/** ⌘] / ⌘[: the next or previous chat that wants the person. */
export function stepFlow(dir: 1 | -1) {
  const next = stepQueue(flowChats(), focusedKey(), dir);
  if (next) open(next);
  else useStore.getState().toast("Nothing else needs you right now", "info", { ms: 2000 });
}

const overlayUp = () => {
  const st = useStore.getState();
  return st.settings !== null || st.needsPage || st.history !== null || st.palette || st.sheet !== null;
};

/**
 * ⌘] next and ⌘[ previous chat that wants the person. Not under an overlay (Settings, Needs you, History, the palette,
 * a sheet), nor with a device panel holding the keys, nor in a text field other than a chat's composer.
 */
export function useFlowKeys() {
  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing || e.altKey || e.shiftKey || !(e.metaKey || e.ctrlKey)) return;
      const dir = e.key === "]" || e.code === "BracketRight" ? 1 : e.key === "[" || e.code === "BracketLeft" ? -1 : 0;
      if (!dir || keysCaptured(e) || overlayUp()) return;
      const el = document.activeElement as HTMLElement | null;
      if (isTyping(el) && !el?.closest("[data-chat-composer]")) return;
      e.preventDefault();
      if (!e.repeat) stepFlow(dir);
    };
    window.addEventListener("keydown", on);
    return () => window.removeEventListener("keydown", on);
  }, []);
}
