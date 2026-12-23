// Who works on the canvas (APP_SPEC "Agents at work on the canvas"): the chat on screen, the helpers it started that
// work in the same folder, and the sub-agents inside each, with what each does now in a few words. Pure (a node test
// reads it); components/design/AgentCursors.tsx and AgentStrip.tsx draw it.

import type { Chat, ChatItem } from "../chat.ts";
import type { ChatInfo } from "../types.ts";

type Tool = Extract<ChatItem, { kind: "tool" }>;

export interface DesignAgent {
  /** The same key as its cursor's (presence.ts `cursorKey`). */
  key: string;
  chat: number;
  /** The Agent tool call that runs it, for a sub-agent inside the chat. */
  sub: string | null;
  name: string;
  provider: string;
  busy: boolean;
  /** It draws or has drawn in this turn (not one that only thinks or codes): the canvas shows light. */
  draws: boolean;
  /** Waits for the person's answer. */
  needs: boolean;
  /** What it does now: "Drawing Sign-in screen", "Checking how it looks", "Thinking". */
  step: string;
  /** The layer it looks at now (a read or a picture of one). */
  node: string | null;
}

const DESIGN = /(?:^|__|\.)design_(read|apply|render|context|export|import_html|comments|point|fonts)$/;
/** The design tool a call is, by its short name ("apply"), or null. */
export const designTool = (name: string): string | null => (name.includes("coool-device") || name.startsWith("design_") ? (DESIGN.exec(name)?.[1] ?? null) : null);

const str = (input: unknown, k: string): string => {
  const v = (input as Record<string, unknown> | null)?.[k];
  return typeof v === "string" ? v.trim() : "";
};
/** How long a name on the canvas gets. */
const NAME = 28;
const cut = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1).trimEnd()}…` : s);

/** A running call in the words of someone watching a designer; `other` names what isn't a design tool. */
export function stepWords(t: Pick<Tool, "name" | "input" | "summary">, other: (t: Pick<Tool, "name" | "input" | "summary">) => string): string {
  switch (designTool(t.name)) {
    case "apply":
      return cut(str(t.input, "label") ? `Drawing: ${str(t.input, "label")}` : "Drawing", 60);
    case "read":
    case "context":
      return "Looking over the design";
    case "render":
      return "Checking how it looks";
    case "comments":
      return "Reading the comments";
    case "point":
      return "Pointing something out";
    case "fonts":
      return "Choosing a font";
    case "export":
      return "Exporting";
    case "import_html":
      return "Bringing a page in";
    default:
      return cut(other(t), 60);
  }
}

/** One key per agent: its chat, and its sub-agent call when it is one. */
export const agentKey = (chat: number, sub: string | null | undefined) => `${chat}${sub ? `|${sub}` : ""}`;

/** The chats that share a canvas with `chat`: the whole tree of helpers it belongs to, in the same folder (a helper in
 *  its own worktree has its own copy of the file). The chat itself first, then by id. */
export function canvasFamily(chat: number, infos: Record<number, ChatInfo>): number[] {
  const root = (id: number): number => {
    let at = id;
    for (let k = 0; k < 8; k++) {
      const p = infos[at]?.helper?.parent;
      if (p === undefined || p === at) return at;
      at = p;
    }
    return at;
  };
  const top = root(chat);
  const cwd = infos[chat]?.cwd;
  const rest = Object.values(infos)
    .filter((c) => c.id !== chat && root(c.id) === top && c.cwd === cwd && !c.helper?.worktree)
    .map((c) => c.id)
    .sort((a, b) => a - b);
  return [chat, ...rest];
}

/** What the Agent call `sub` was given to do, in its few words. */
export function subName(items: ChatItem[] | undefined, sub: string): string {
  const it = items?.find((i) => i.kind === "tool" && i.id === sub);
  return it?.kind === "tool" ? cut(str(it.input, "description"), NAME) : "";
}

/** The sub-agent (its Agent call) that made `call`, or null for the chat's own agent. */
export function subOf(items: ChatItem[] | undefined, call: string | null | undefined): string | null {
  if (!items || !call) return null;
  for (let i = items.length - 1; i >= 0; i--) {
    const it = items[i];
    if (it.kind === "tool" && it.id === call) return it.parent;
  }
  return null;
}

const openTool = (items: ChatItem[], from: number, parent: string | null): Tool | null => {
  for (let i = items.length - 1; i >= from; i--) {
    const it = items[i];
    if (it.kind === "tool" && it.parent === parent && it.endTs === null && !it.stopped && !it.agent) return it;
  }
  return null;
};

type ChatPart = Pick<Chat, "id" | "provider" | "items" | "state" | "running" | "turnStart" | "background" | "pendingPermission" | "pendingQuestion">;

/**
 * The agents to show on the canvas of `chat`: the chat's own while its turn runs; a helper or a sub-agent once it has
 * used a design tool in this turn. Sub-agents in the background (`Chat.background`) stay until they end, also when the
 * turn that started them is over. `drafting`: agent keys now writing a step, with its label.
 */
export function designAgents(o: {
  chat: number;
  infos: Record<number, ChatInfo>;
  chats: Record<number, ChatPart | undefined>;
  drafting: Record<string, string | null>;
  providerName: (p: string) => string;
  other: (t: Pick<Tool, "name" | "input" | "summary">) => string;
}): DesignAgent[] {
  const out: DesignAgent[] = [];
  for (const id of canvasFamily(o.chat, o.infos)) {
    const c = o.chats[id];
    if (!c || !c.running) continue;
    const turn = c.state !== "idle" && c.turnStart !== null;
    const bg = new Set(c.background);
    if (!turn && !bg.size) continue;
    let start = c.items.length;
    while (turn && start > 0 && c.items[start - 1].ts >= c.turnStart!) start--;
    // A sub-agent in the background may have been started in an earlier turn.
    let from = start;
    for (let i = start - 1, left = bg.size; i >= 0 && left > 0; i--) {
      if (c.items[i].kind !== "tool" || !bg.has((c.items[i] as Tool).id)) continue;
      from = i;
      left--;
    }
    const own = new Set<string | null>();
    const subs = new Map<string, Tool>();
    for (let i = from; i < c.items.length; i++) {
      const it = c.items[i];
      if (it.kind !== "tool") continue;
      if (it.agent && (bg.has(it.id) || (i >= start && it.endTs === null && !it.stopped))) subs.set(it.id, it);
      if (designTool(it.name) && (it.parent !== null || i >= start)) own.add(it.parent);
    }
    const needs = !!c.pendingPermission || !!c.pendingQuestion;
    const add = (sub: string | null, name: string, waits: boolean) => {
      const key = agentKey(id, sub);
      const t = openTool(c.items, sub === null ? start : from, sub);
      const drafted = key in o.drafting;
      const label = o.drafting[key];
      const step = waits ? "Needs your answer" : t ? stepWords(t, o.other) : drafted ? cut(label ? `Drawing: ${label}` : "Drawing", 60) : "Thinking";
      const looks = t && ["read", "render"].includes(designTool(t.name) ?? "") ? str(t.input, "node").replace(/^\[|\]$/g, "") : "";
      out.push({ key, chat: id, sub, name: cut(name, NAME), provider: c.provider, busy: !waits, draws: own.has(sub) || drafted, needs: waits, step, node: looks || null });
    };
    if (turn && (id === o.chat || own.has(null) || agentKey(id, null) in o.drafting)) add(null, o.infos[id]?.helper?.title || o.providerName(c.provider), needs);
    for (const [sub, t] of subs) if (own.has(sub) || agentKey(id, sub) in o.drafting) add(sub, str(t.input, "description") || "Sub-agent", needs && !turn);
  }
  return out;
}

// ---------- colours ----------

/** How many agent colours there are (`--design-agent-*`, in render.ts `presence` order). */
export const TINTS = 6;
const given = new Map<string, number>();
/** An agent's colour for the whole run: its CLI's own when no other agent has it, else the colour used least. */
export function agentColour(key: string, own: number): number {
  const had = given.get(key);
  if (had !== undefined) return had;
  const uses = Array.from({ length: TINTS }, () => 0);
  // The latest ones only: a long session doesn't run out of first choices.
  for (const t of [...given.values()].slice(-TINTS)) uses[t]++;
  const pick = uses[own] === 0 ? own : uses.indexOf(Math.min(...uses));
  given.set(key, pick);
  return pick;
}
