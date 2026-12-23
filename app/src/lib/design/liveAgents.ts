// The agents at work on the canvas on screen, kept up to date (agents.ts has the rules).

import { useEffect, useMemo, useState } from "react";
import { useChats } from "../chat";
import { PROVIDER_SHORT } from "../providers";
import { toolRow } from "../toolNames";
import type { Provider } from "../types";
import { useStore } from "../../store";
import { agentKey, canvasFamily, designAgents, subName, subOf, type DesignAgent } from "./agents";
import type { Who } from "./presence";
import { callerOf, useSketches } from "./sketches";

/** The names agents work under (a helper's is its job's), by agent key: they keep them once their turn is over. */
const names = new Map<string, string>();

/** The agent of a chat: its own, or the sub-agent `sub` (its Agent call). */
export const agentWho = (name: string, provider: string | null, chat: number | null | undefined, sub: string | null): Who => ({
  name: (chat != null && (names.get(agentKey(chat, sub)) || (sub && subName(useChats.getState().chats[chat]?.items, sub)))) || name,
  provider,
  chat: chat ?? null,
  sub,
});

/** Who made a step or points somewhere: the chat's own agent, or the sub-agent whose call it was. */
export const whoOf = (name: string, provider: string | null, chat: number | null | undefined, call: string | null | undefined): Who =>
  agentWho(name, provider, chat, chat == null ? null : (callerOf(call) ?? subOf(useChats.getState().chats[chat]?.items, call)));

function now(chat: number): DesignAgent[] {
  const drafting: Record<string, string | null> = {};
  for (const d of Object.values(useSketches.getState().drafts)) if (!d.landed) drafting[d.key] = d.label;
  const list = designAgents({
    chat,
    infos: useStore.getState().chatInfos,
    chats: useChats.getState().chats,
    drafting,
    providerName: (p) => PROVIDER_SHORT[p as Provider] ?? p,
    other: (t) => {
      const r = toolRow({ name: t.name, input: t.input, summary: t.summary, ok: null });
      return `${r.label}${r.detail ? ` ${r.detail}` : ""}`.trim();
    },
  });
  for (const a of list) names.set(a.key, a.name);
  return list;
}

/** Read at most this often: chats change with every streamed word. */
const EVERY_MS = 120;

export function useDesignAgents(chat: number, active: boolean): DesignAgent[] {
  const [list, setList] = useState<DesignAgent[]>([]);
  useEffect(() => {
    if (!active) return setList([]);
    let timer: ReturnType<typeof setTimeout> | null = null;
    let last = "";
    const read = () => {
      timer = null;
      const next = now(chat);
      const as = JSON.stringify(next);
      if (as === last) return;
      last = as;
      setList(next);
    };
    const soon = () => void (timer ??= setTimeout(read, EVERY_MS));
    read();
    const offs = [useChats.subscribe(soon), useSketches.subscribe(soon), useStore.subscribe((s, p) => void (s.chatInfos !== p.chatInfos && soon()))];
    return () => {
      offs.forEach((f) => f());
      if (timer) clearTimeout(timer);
    };
  }, [chat, active]);
  return list;
}

/** The chats whose agents show on this chat's canvas. */
export function useCanvasFamily(chat: number): number[] {
  const infos = useStore((s) => s.chatInfos);
  return useMemo(() => canvasFamily(chat, infos), [chat, infos]);
}
