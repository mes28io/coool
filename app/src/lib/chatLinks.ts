// Which chat was continued or forked from which (CHAT_SPEC "Carrying a chat on"): "Continued from …" at the top of
// the new chat and "Continued in …" on the old one. Kept by session key (`provider:id`) in localStorage, like the
// sidebar's settle and snooze marks (lib/triage.ts), so the line survives restarts; a new chat is linked by its chat
// id until its CLI reports its session id.

import { useMemo } from "react";
import { create } from "zustand";
import { useStore } from "../store";
import { useChats } from "./chat";
import { displayTitle } from "./format";
import { sessionKey } from "./types";

/** continue: on the other agent from a handoff; fork: a native fork; summary: a fork that starts from a handoff. */
export type LinkKind = "continue" | "fork" | "summary";

export interface ChatLink {
  from: string;
  to: string;
  kind: LinkKind;
  ts: number;
}

interface Pending {
  from: string;
  kind: LinkKind;
  ts: number;
}

const KEY = "coool.chatLinks.v1";
const MAX = 400;

function load(): ChatLink[] {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "[]");
    return Array.isArray(v) ? v.filter((l) => l && typeof l.from === "string" && typeof l.to === "string" && typeof l.kind === "string") : [];
  } catch {
    return [];
  }
}

const store = create<{ links: ChatLink[]; pending: Record<number, Pending> }>(() => ({ links: typeof localStorage === "undefined" ? [] : load(), pending: {} }));

function save(links: ChatLink[]) {
  try {
    localStorage.setItem(KEY, JSON.stringify(links.slice(-MAX)));
  } catch {
    /* full or unavailable: kept for this run */
  }
}

/** Links pending chats whose session id is now known. */
function settle() {
  const { pending, links } = store.getState();
  const chats = useChats.getState().chats;
  let next: ChatLink[] | null = null;
  const still: Record<number, Pending> = {};
  for (const [id, p] of Object.entries(pending)) {
    const c = chats[Number(id)];
    if (c?.sessionId) (next ??= [...links]).push({ from: p.from, to: `${c.provider}:${c.sessionId}`, kind: p.kind, ts: p.ts });
    else still[Number(id)] = p;
  }
  if (!next) return;
  save(next);
  store.setState({ links: next.slice(-MAX), pending: still });
}

let watching = false;

/** Records that chat `to` (just started) carries on the session `from` (a session key). */
export function noteLink(from: string, to: number, kind: LinkKind) {
  store.setState((s) => ({ pending: { ...s.pending, [to]: { from, kind, ts: Date.now() } } }));
  if (!watching) {
    watching = true;
    useChats.subscribe((s, p) => {
      if (s.chats !== p.chats && Object.keys(store.getState().pending).length) settle();
    });
  }
  settle();
}

/** One line's other end: a session key, or a chat id while the new chat has no session yet. */
export interface LinkEnd {
  key: string | null;
  chat: number | null;
  kind: LinkKind;
}

/** What chat `key` (or the live chat `chat`) was carried on from, and where it was carried on. */
export function useChatLinks(key: string | null, chat: number | null): { from: LinkEnd | null; to: LinkEnd[] } {
  const { links, pending } = store();
  return useMemo(() => {
    const p = chat !== null ? pending[chat] : undefined;
    let from: LinkEnd | null = p ? { key: p.from, chat: null, kind: p.kind } : null;
    if (!from && key)
      for (let i = links.length - 1; i >= 0; i--)
        if (links[i].to === key) {
          from = { key: links[i].from, chat: null, kind: links[i].kind };
          break;
        }
    const to: LinkEnd[] = [];
    if (key) {
      for (const l of links) if (l.from === key) to.push({ key: l.to, chat: null, kind: l.kind });
      for (const [id, q] of Object.entries(pending)) if (q.from === key) to.push({ key: null, chat: Number(id), kind: q.kind });
    }
    return { from, to };
  }, [links, pending, key, chat]);
}

/** The other end's title and provider, as the sidebar shows them. */
export function useLinkTitle(end: LinkEnd): { title: string; provider: string | null } {
  const sessions = useStore((s) => s.sessions);
  const chat = useChats((s) => (end.chat !== null ? s.chats[end.chat] : undefined));
  return useMemo(() => {
    const key = end.key ?? (chat?.sessionId ? `${chat.provider}:${chat.sessionId}` : null);
    const s = key ? sessions.find((x) => sessionKey(x) === key) : undefined;
    const provider = s?.provider ?? chat?.provider ?? (key ? key.split(":")[0] : null);
    return { title: s ? displayTitle(s) : "", provider };
  }, [sessions, chat, end.key]);
}

/** Opens the other end: its live chat, else its session (read-only until resumed). */
export function openLinked(end: LinkEnd) {
  const st = useStore.getState();
  if (end.chat !== null && useChats.getState().chats[end.chat]) return st.open({ kind: "chat", id: end.chat });
  const s = end.key ? st.sessions.find((x) => sessionKey(x) === end.key) : undefined;
  if (!s) return st.toast("That chat isn't in the list any more (History has older chats).");
  if (s.chat != null) return st.open({ kind: "chat", id: s.chat });
  st.open({ kind: "session", key: sessionKey(s) });
}
