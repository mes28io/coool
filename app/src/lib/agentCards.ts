// The Agents panel's cards as plain data, from three sources: a session's subagents
// (read-only transcripts: `Session.agents`), a chat's subagent tool calls (chat items
// with a parent tool id) and the child jobs a session started (other sessions).
// The panel component only ever sees `AgentCardData`.

import { useMemo } from "react";
import { useShallow } from "zustand/react/shallow";
import { useStore } from "../store";
import type { Chat, ChatItem } from "./chat";
import { displayTitle, homeShort, isThinking, shortDetail, stripToolName, thinkingWord, tsToMs } from "./format";
import { agentFill, fillModel, handoffLine, taskPrompt, type Fill } from "./agentFill";
import { toolRow, toolRowFromText } from "./toolNames";
import { attention, useChatDigest, type ChatDigest } from "./live";
import { isStopReason } from "./stopped";
import { agentEnd, agentWorking } from "./agentState";
import type { Activity, Agent, Provider, Session } from "./types";
import { sessionKey } from "./types";
import { descendants } from "./ladderHelpers";
import { agentForCall, cardFromLane, isBackgroundCall, mergeBackground, withLane } from "./helperCards";
import { laneCard, lanesOf } from "./laneHelpers";
import { useLaneRows } from "./laneHelpersLive";

export type CardState = "running" | "needs" | "failed" | "done";

export interface CardStep {
  key: string;
  /** Tool name, for the icon. */
  name: string;
  /** One line: "Read uv/unwrap.rs". */
  label: string;
  failed: boolean;
  /** How long it took; null when unknown. */
  ms: number | null;
}

export interface AgentCardData {
  /** Unique within the panel. */
  id: string;
  source: "agent" | "chat" | "job";
  /** agent / tool id (timeline cards) or session key (jobs). */
  ref: string;
  provider: Provider;
  model: string | null;
  kind: string;
  description: string;
  state: CardState;
  /** Claude Code's count for an agent (latest context plus output); output tokens for a job. */
  tokens: number;
  /** The now strip while running. */
  label: string;
  labelTool: string | null;
  /** Epoch ms the current step began; null when unknown. */
  since: number | null;
  /** Epoch ms the agent began (its first step); null when unknown. */
  startedAt: number | null;
  /** Every tool step, oldest first. */
  steps: CardStep[];
  /** Index of the step in progress, or -1. */
  active: number;
  /** First to last entry (done cards). */
  durationMs: number | null;
  /** First line of the last text entry (done cards). */
  result: string | null;
  /** First line of the failure / what the job needs from the person. */
  error: string | null;
  /** A "failed" card the person stopped (interrupted by user): shown neutral, as "Stopped". */
  stopped: boolean;
  /** A stopped-looking card whose end was never recorded (lib/agentState.ts "quiet"): `error` says how long it has been silent. */
  quiet?: boolean;
  /** Recency, epoch ms. */
  lastAt: number;
  /** A job coool itself runs: the Stop action applies. */
  stoppable: boolean;
  /** How full its context is; null when not known (the bar is hidden). */
  fill: Fill | null;
  /** First line of what the lead handed it (the Task prompt, or a job's first prompt); null when unknown. */
  handoff: string | null;
  /** The whole handoff, for the tooltip. */
  handoffFull: string | null;
  /** Nesting (Ladder): 0 for a direct helper, 1 for a helper's helper, ...; the parent card's id. */
  depth?: number;
  parentRef?: string | null;
  /** A coool `spawn` helper: its model and whether it is an image job. */
  helper?: { model: string; title: string } | null;
  /** A helper on OpenCode or Antigravity (a lane helper, or a shell lane): the card shows that CLI's mark. */
  cli?: "opencode" | "antigravity" | null;
  /** The model as shown, when `modelLabel` can't name it (OpenCode's and Antigravity's ids). */
  modelText?: string | null;
}

const firstLine = (s: string | null | undefined) => (s ?? "").split("\n").find((l) => l.trim())?.trim() ?? "";
/** "[Request interrupted by user for tool use]" -> "Request interrupted by user for tool use". */
const unbracket = (s: string) => s.replace(/^\[(.*)\]$/, "$1");

/** "Read · ~/a/b/c.rs" -> "Read b/c.rs"; "mcp__coool-device__browser_navigate · https://x.com/a" -> "Opened x.com/a" (lib/toolNames.ts). */
export function stepLabel(text: string): { name: string; label: string } {
  const r = toolRowFromText(text);
  const detail = r.family === "tool" ? shortDetail(homeShort(r.detail)) : r.detail;
  return { name: r.raw, label: detail ? `${r.label} ${detail}` : r.label };
}

/** The first prompt of a timeline: what a subagent or a job was handed. */
const firstPrompt = (list: Activity[]) => {
  const p = list.find((a) => a.kind === "prompt");
  return p ? (p.full ?? p.text) : null;
};
const handoffOf = (full: string | null, title: string) => {
  const handoff = handoffLine(full, title);
  return { handoff, handoffFull: handoff ? full : null };
};

/** Steps from a transcript timeline: tool rows are steps, a failed-step error marks the one before it; a step lasts until the next entry. */
function stepsFromActivity(list: Activity[]): CardStep[] {
  const out: CardStep[] = [];
  const seen = new Map<string, number>();
  const at = list.map((a) => tsToMs(a.ts));
  const idx: number[] = [];
  list.forEach((a, i) => {
    if (a.kind === "tool" || a.kind === "agent") {
      const base = `${a.ts}|${a.text.slice(0, 40)}`;
      const n = seen.get(base) ?? 0;
      seen.set(base, n + 1);
      const { name, label } = stepLabel(a.text);
      const next = at[i + 1];
      out.push({ key: `${base}#${n}`, name, label, failed: false, ms: at[i] !== null && next !== undefined && next !== null ? Math.max(0, next - at[i]!) : null });
      idx.push(i);
    } else if (a.kind === "error" && a.step) {
      // A step the person interrupted did not fail.
      if (isStopReason(a.text)) return;
      const last = out[out.length - 1];
      if (last) last.failed = true;
      else out.push({ key: `${a.ts}|${a.text.slice(0, 40)}#f`, name: "Error", label: firstLine(a.text), failed: true, ms: null });
    }
  });
  return out;
}

function lastOf<T>(a: T[], pred: (t: T) => boolean): T | undefined {
  for (let i = a.length - 1; i >= 0; i--) if (pred(a[i])) return a[i];
  return undefined;
}

function fromTimeline(base: Pick<AgentCardData, "id" | "source" | "ref" | "provider" | "model" | "kind" | "description" | "tokens" | "stoppable" | "fill" | "handoff" | "handoffFull">, list: Activity[], o: { current: string | null; live: boolean; needs?: string | null; canFail?: boolean }): AgentCardData {
  const last = list[list.length - 1];
  const failed = o.canFail !== false && !!last && last.kind === "error" && !last.step;
  const steps = stepsFromActivity(list);
  const running = o.live && !failed;
  const lastTool = lastOf(list, (a) => a.kind === "tool" || a.kind === "agent");
  const cur = o.current;
  const text = cur && !isThinking(cur) ? cur : isThinking(cur) || !lastTool ? null : lastTool.text;
  const now = text ? stepLabel(text) : { name: null as string | null, label: thinkingWord(list.length) };
  const lastText = lastOf(list, (a) => a.kind === "text");
  const first = list.length ? tsToMs(list[0].ts) : null;
  const end = last ? tsToMs(last.ts) : null;
  const state: CardState = failed ? "failed" : o.needs ? "needs" : running ? "running" : "done";
  return {
    ...base,
    state,
    label: now.label,
    labelTool: now.name,
    since: end,
    startedAt: first,
    steps,
    active: running && steps.length ? steps.length - 1 : -1,
    durationMs: first !== null && end !== null ? Math.max(0, end - first) : null,
    result: lastText ? firstLine(lastText.full ?? lastText.text) || null : null,
    error: failed ? unbracket(firstLine(last!.full ?? last!.text)) : (o.needs ?? null),
    stopped: failed && isStopReason(last!.full ?? last!.text),
    lastAt: end ?? 0,
  };
}

/** A subagent of a transcript-read session. */
export function cardFromAgent(s: Session, a: Agent, now = Date.now()): AgentCardData {
  const live = agentWorking(s, a);
  const card = fromTimeline(
    {
      id: `agent:${a.id}`,
      source: "agent",
      ref: a.id,
      provider: s.provider,
      model: a.model ?? a.models?.[0]?.model ?? null,
      kind: a.kind,
      description: a.description,
      tokens: a.tokens.total || a.tokens.output,
      stoppable: false,
      // Claude Code's count for a subagent (latest context plus output); Codex subagents report none.
      fill: agentFill(a.tokens.total, a.model || a.models?.[0]?.model),
      ...handoffOf(firstPrompt(a.activity), a.description),
    },
    a.activity,
    { current: a.current, live },
  );
  // How it ended, as its session recorded it (crates/core/src/subagents.rs): stopped, failed, or quiet.
  const end = agentEnd(a, now);
  if (!end) return card;
  const failedText = card.state === "failed" && !card.stopped ? card.error : null;
  return {
    ...card,
    state: "failed",
    active: -1,
    stopped: end.stopped,
    quiet: end.quiet,
    error: end.error ?? (end.stopped ? "Stopped" : failedText || "Failed"),
  };
}

/** A child job: another session this one started. */
export function cardFromJob(c: Session, digest: ChatDigest): AgentCardData {
  const att = attention(c, digest);
  const card = fromTimeline(
    {
      id: `job:${sessionKey(c)}`,
      source: "job",
      ref: sessionKey(c),
      provider: c.provider,
      model: c.model || null,
      kind: "job",
      description: displayTitle(c),
      tokens: c.tokens.output,
      stoppable: c.status !== "ended" && (c.managed !== null || c.chat != null),
      // A job is a session of its own: its context is known whenever that session reports one.
      fill: agentFill(c.tokens.context, c.model),
      ...handoffOf(firstPrompt(c.activity) ?? c.last_prompt, displayTitle(c)),
    },
    c.activity,
    { current: c.current, live: att.status === "busy", needs: att.needs, canFail: att.status === "ended" },
  );
  if (card.since === null) card.since = c.updated;
  return c.lane ? withLane(card, c.lane, c.model || null) : card;
}

/** A subagent of a chat: a Task tool call and the items nested under it. */
export function cardFromChatTool(chat: Chat, tool: Extract<ChatItem, { kind: "tool" }>, kids: ChatItem[]): AgentCardData {
  const tools = kids.filter((k): k is Extract<ChatItem, { kind: "tool" }> => k.kind === "tool");
  const texts = kids.filter((k): k is Extract<ChatItem, { kind: "text" }> => k.kind === "text");
  const live = tool.endTs === null && chat.running;
  const failed = tool.endTs !== null && tool.ok === false;
  const stopped = failed && (!!tool.stopped || !tool.output.trim() || isStopReason(tool.output));
  const steps: CardStep[] = tools.map((t) => {
    const r = toolRow({ name: t.name, input: t.input, output: t.output, summary: t.summary, ok: t.ok, running: t.endTs === null });
    const detail = r.family === "tool" ? shortDetail(homeShort(r.detail)) : r.detail;
    return { key: t.key, name: t.name, label: detail ? `${r.label} ${detail}` : r.label, failed: t.ok === false && !t.stopped && !(stopped && (t.endTs === null || isStopReason(t.output))), ms: t.endTs !== null ? Math.max(0, t.endTs - t.ts) : null };
  });
  let run = -1;
  tools.forEach((t, i) => {
    if (t.endTs === null) run = i;
  });
  const lastText = texts[texts.length - 1];
  const uses = Object.values(chat.agents[tool.id]?.models ?? {});
  const model = uses[0]?.model ?? ([...texts].reverse().find((t) => t.model)?.model ?? null);
  const lastTool = tools[tools.length - 1];
  const lastEnd = lastTool ? (lastTool.endTs ?? lastTool.ts) : tool.ts;
  const end = tool.endTs ?? lastEnd;
  const state: CardState = failed ? "failed" : live ? "running" : "done";
  const label = run >= 0 ? steps[run].label : thinkingWord(steps.length);
  return {
    id: `chat:${tool.id}`,
    source: "chat",
    ref: tool.id,
    provider: chat.provider,
    model,
    kind: (tool.input as { subagent_type?: string } | null)?.subagent_type || "subagent",
    description: stripToolName(tool.name, tool.summary),
    state,
    tokens: chat.agents[tool.id]?.total || uses.reduce((n, u) => n + u.output, 0),
    label,
    labelTool: run >= 0 ? steps[run].name : null,
    since: live ? (run >= 0 ? tools[run].ts : lastEnd) : end,
    startedAt: tool.ts,
    steps,
    active: live ? run : -1,
    durationMs: tool.endTs !== null ? Math.max(0, tool.endTs - tool.ts) : null,
    result: lastText ? firstLine(lastText.text) || firstLine(tool.output) || null : firstLine(tool.output) || null,
    error: failed ? unbracket(firstLine(tool.output)) || "Stopped" : null,
    stopped,
    lastAt: end,
    stoppable: false,
    fill: agentFill(chat.agents[tool.id]?.total, fillModel(model, tool.input, chat.model)),
    ...handoffOf(taskPrompt(tool.input), stripToolName(tool.name, tool.summary)),
  };
}

const EMPTY: Session[] = [];

const agentCards = new WeakMap<Agent, { status: Session["status"]; provider: Session["provider"]; card: AgentCardData }>();

export function buildCards(session: Session | null, chat: Chat | undefined, kids: Session[], digest: ChatDigest): AgentCardData[] {
  const out: AgentCardData[] = [];
  // Sub-agents, nested ones included (a sub-agent that started its own: Ladder's nested helpers), as a tree.
  const chatAgents = chat ? chat.items.filter((i): i is Extract<ChatItem, { kind: "tool" }> => i.kind === "tool" && i.agent) : [];
  if (chat && chatAgents.length) {
    const nested = new Map<string, ChatItem[]>();
    const tools = new Map<string, Extract<ChatItem, { kind: "tool" }>>();
    for (const it of chat.items) {
      const p = "parent" in it ? it.parent : null;
      if (p) nested.set(p, [...(nested.get(p) ?? []), it]);
      if (it.kind === "tool") tools.set(it.id, it);
    }
    const claimed = new Set<string>();
    for (const t of chatAgents) {
      // The nearest agent above it, and how many there are.
      let depth = 0;
      let parentRef: string | null = null;
      for (let p = t.parent, i = 0; p && i < 8; i++) {
        const x = tools.get(p);
        if (!x) break;
        if (x.agent) {
          depth++;
          parentRef ??= `chat:${x.id}`;
        }
        p = x.parent;
      }
      let card = cardFromChatTool(chat, t, nested.get(t.id) ?? []);
      if (isBackgroundCall(t.input, t.output)) card = backgroundCard(card, chat, t, session, claimed);
      out.push({ ...card, depth, parentRef });
    }
  } else if (session) {
    for (const a of session.agents) {
      // A subagent the last payload left alone keeps its object (sessionsMerge), and so its card.
      const hit = agentCards.get(a);
      if (hit && hit.status === session.status && hit.provider === session.provider) out.push(hit.card);
      else {
        const card = cardFromAgent(session, a);
        agentCards.set(a, { status: session.status, provider: session.provider, card });
        out.push(card);
      }
    }
  }
  for (const k of kids) out.push(cardFromJob(k, digest));
  if (session) for (const l of session.lanes ?? []) if (!l.session) out.push(cardFromLane(session.cwd, l));
  return out;
}

const firstAt = (a: Agent) => (a.activity.length ? tsToMs(a.activity[0].ts) : null);

/**
 * A background `Agent` call: its result is only the launch acknowledgement. The helper's own transcript (the session's
 * sub-agent with the id it returned) says how it stands, its steps, tokens and span; until that is read it is running
 * from its launch while the chat lives.
 */
function backgroundCard(card: AgentCardData, chat: Chat, t: Extract<ChatItem, { kind: "tool" }>, session: Session | null, claimed: Set<string>): AgentCardData {
  const a = session ? agentForCall({ input: t.input, output: t.output, ts: t.ts }, session.agents, claimed, firstAt) : null;
  if (a && session) {
    claimed.add(a.id);
    return mergeBackground(card, cardFromAgent(session, a), t, chat.running);
  }
  return mergeBackground(card, null, t, chat.running);
}

/** Job cards for a session's children and their own children (Ladder helpers of helpers), as a tree. */
export function jobTree(session: Session, all: Session[], digest: ChatDigest, helpers: Record<number, { model: string; title: string } | null | undefined> = {}): AgentCardData[] {
  const kidsOf = (id: string) => all.filter((c) => c.nested && c.parent === id);
  return descendants(session.id, kidsOf, (s) => s.id).map(({ item, depth, parent }) => ({
    ...cardFromJob(item, digest),
    depth: depth - 1,
    parentRef: depth > 1 ? `job:${sessionKey(all.find((s) => s.id === parent) ?? item)}` : null,
    helper: item.chat != null ? (helpers[item.chat] ?? null) : null,
  }));
}

export function useAgentCards(session: Session | null, chat: Chat | undefined): AgentCardData[] {
  const kids = useStore(useShallow((st) => (session ? st.sessions.filter((c) => c.nested && c.parent === session.id) : EMPTY)));
  // Grandchildren (helpers' helpers) only matter when a child is a Ladder helper; else this stays the empty list.
  const all = useStore((st) => st.sessions);
  const infos = useStore((st) => st.chatInfos);
  const deep = kids.some((k) => k.chat != null && infos[k.chat]?.helper);
  const digest = useChatDigest();
  const allDeep = deep ? all : null;
  const infosDeep = deep ? infos : null;
  const items = chat?.items;
  const running = chat?.running;
  // Its OpenCode / Antigravity lane helpers (lib/laneHelpers.ts): one card each.
  const laneRows = useLaneRows();
  const lanes = useMemo(() => lanesOf(laneRows, session).map(laneCard), [laneRows, session]);
  const cards = useMemo(() => {
    void items;
    void running;
    if (!allDeep || !infosDeep || !session) return buildCards(session, chat, kids, digest);
    const helpers: Record<number, { model: string; title: string } | null> = {};
    for (const c of Object.values(infosDeep)) if (c.helper) helpers[c.id] = { model: c.helper.model, title: c.helper.title };
    return [...buildCards(session, chat, [], digest), ...jobTree(session, allDeep, digest, helpers)];
    // `chat` changes identity on every event; its items and running state are what the cards read.
  }, [session, items, running, kids, digest, allDeep, infosDeep]);
  return useMemo(() => (lanes.length ? [...cards, ...lanes] : cards), [cards, lanes]);
}

/**
 * Needs-you first, then running, then every finished card (done, failed or stopped) most recent first:
 * a failed or stopped agent is history like a done one and must not sit above newer results.
 * Running cards are ordered by when they were started, not by their latest step: with
 * several agents stepping every couple of seconds, "most recently active first" swaps the
 * cards on nearly every tick and nothing can be followed. Flip this to restore recency order.
 */
export const RUNNING_BY_RECENCY = false;

export function orderCards(cards: AgentCardData[]): AgentCardData[] {
  const rank = (c: AgentCardData) => (c.state === "needs" ? 0 : c.state === "running" ? 1 : 2);
  return cards
    .map((c, i) => ({ c, i }))
    .sort((a, b) => {
      const r = rank(a.c) - rank(b.c);
      if (r) return r;
      if (a.c.state === "running" && !RUNNING_BY_RECENCY) return a.i - b.i;
      return b.c.lastAt - a.c.lastAt || b.i - a.i;
    })
    .map((x) => x.c);
}

export const isLive = (c: AgentCardData) => c.state === "running" || c.state === "needs";

/** "3 running · 1 failed · 5 done"; running counts the session's background shells too. */
export function countsText(cards: AgentCardData[], shells = 0): string {
  const n = (f: (c: AgentCardData) => boolean) => cards.filter(f).length;
  const parts = [
    [n(isLive) + shells, "running"],
    [n((c) => c.state === "failed" && !c.stopped), "failed"],
    [n((c) => c.state === "failed" && c.stopped && !c.quiet), "stopped"],
    [n((c) => !!c.quiet), "quiet"],
    [n((c) => c.state === "done"), "done"],
  ] as const;
  return parts.filter(([k]) => k > 0).map(([k, w]) => `${k} ${w}`).join(" · ");
}

/** 840 -> "840", 12400 -> "12.4k", 124000 -> "124k". */
export function fmtOut(n: number): string {
  if (n < 1000) return String(Math.round(n));
  if (n < 100_000) return `${(Math.round(n / 100) / 10).toFixed(1)}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1)}M`;
}
