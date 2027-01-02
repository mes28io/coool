// Carrying a chat on somewhere else (CHAT_SPEC "Carrying a chat on"): "Continue in Codex / Claude Code" (a new chat on
// the other agent, in the same folder, whose composer holds a handoff written by coool) and "Fork chat" / "Fork from
// here" (a second chat on the same agent sharing the conversation: the CLI's own fork when it has one for that point,
// else the handoff on the same agent, labelled "starts from a summary"). The text is lib/handoff.ts; the link between
// the two chats is lib/chatLinks.ts.

import { useStore } from "../store";
import { api } from "./backend";
import type { MenuEntry } from "./contextMenu";
import { newChat } from "./actions";
import { useChats, type Chat, type ChatItem } from "./chat";
import { spokenWith, threadOf } from "./threadRules";
import { useThreads } from "./threads";
import { noteLink } from "./chatLinks";
import { nameWhenKnown } from "./compare";
import { carriedTitle } from "./flowRules";
import { displayTitle } from "./format";
import { buildHandoff, carryReady, filesFromTurns, otherProvider, planOf, PROVIDER_NAME, turnsFromActivity, turnsFromItems, waitingOf, withLast, wordsFromTurns, type HandoffFile, type HandoffIn, type HandoffTurn, type Words } from "./handoff";
import { ladderStatusNow, type LadderStatus } from "./ladder";
import { PROVIDER_CAPS, planUsage } from "./providers";
import { withSetupNote } from "./projectFileRules";
import { useRewind } from "./rewind";
import { dropRewound } from "./rewindRules";
import { sessionKey, type Activity, type PlanUsages, type Provider, type Session } from "./types";

type TurnItem = Extract<ChatItem, { kind: "turn" }>;

/** What a chat is carried on from: a live chat, or a session coool only lists (its transcript's activity). */
export interface CarrySource {
  provider: Provider;
  sessionId: string | null;
  cwd: string;
  model: string | null;
  permissionMode: string | null;
  title: string | null;
  chat: Chat | null;
  earlier: Activity[];
  /** A turn is running in it. */
  busy: boolean;
}

const toast = (t: string, tone: "info" | "error" = "info") => useStore.getState().toast(t, tone);

export function sourceOfChat(id: number): CarrySource | null {
  const c = useChats.getState().chats[id];
  if (!c) return null;
  const s = c.sessionId ? useStore.getState().sessions.find((x) => x.provider === c.provider && x.id === c.sessionId) : undefined;
  return {
    provider: c.provider,
    sessionId: c.sessionId,
    cwd: c.cwd,
    model: c.model,
    permissionMode: c.permissionMode,
    title: s ? displayTitle(s) : null,
    chat: c,
    earlier: useChats.getState().earlier[id] ?? [],
    busy: c.running && c.state !== "idle",
  };
}

export function sourceOfSession(s: Session): CarrySource {
  if (s.chat != null) {
    const c = sourceOfChat(s.chat);
    if (c) return { ...c, title: displayTitle(s), sessionId: c.sessionId ?? s.id };
  }
  return { provider: s.provider, sessionId: s.id, cwd: s.cwd, model: s.model || null, permissionMode: null, title: displayTitle(s), chat: null, earlier: s.activity ?? [], busy: s.status === "busy" };
}

const keyOf = (src: CarrySource) => (src.sessionId ? sessionKey({ provider: src.provider, id: src.sessionId }) : null);

/** Whether the other agent can take this chat now ("Continue in Codex"): the same readings as Ladder's `budget`, and its
 *  reserve unless the person picked the model themselves. */
export function continueTarget(provider: Provider, reserve?: number): { to: Provider; ok: boolean; why: string } | null {
  const to = otherProvider(provider);
  if (!to) return null;
  const st = ladderStatusNow();
  const r = carryReady(to, st?.[to], planUsage(useStore.getState().usage, to), Date.now(), reserve);
  return { to, ...r };
}

/** Whether a chat can go on with `to` now, its plan's last percent included (the person picked it). */
export function moveReady(to: Provider, st: LadderStatus | null | undefined, usage: PlanUsages | null | undefined): { ok: boolean; why: string } {
  const own = to === "opencode" ? st?.opencode_usage : to === "antigravity" ? st?.antigravity_usage : null;
  return carryReady(to, st?.[to], own ? { windows: own } : planUsage(usage, to), Date.now(), 0);
}

/** The Changes panel's list for the chat (everything since it started), and whether its folder is a git repository. */
async function changesOf(src: CarrySource): Promise<{ files: HandoffFile[] | null; git: boolean | null; branch: string | null }> {
  if (!src.sessionId || !src.cwd) return { files: null, git: null, branch: null };
  try {
    const w = await api().changesLoad({ provider: src.provider, sessionId: src.sessionId, agents: [], cwd: src.cwd, scope: "chat", external: !src.chat }, 0, true);
    if (!w.set) return { files: null, git: null, branch: null };
    const files: HandoffFile[] = [];
    for (const f of w.set.files) {
      if ("same" in f || f.status === "unchanged" || f.status === "undone") continue;
      files.push({ rel: f.from_rel ? `${f.from_rel} → ${f.rel}` : f.rel, status: f.status, added: f.binary ? null : f.added, removed: f.binary ? null : f.removed, said: f.said ?? null });
    }
    return { files, git: !!w.set.git, branch: w.set.git?.branch ?? null };
  } catch {
    return { files: null, git: null, branch: null };
  }
}

/** The handoff for `src`, up to and including `upTo` (a turn item of its chat) when given. */
export async function handoffOf(src: CarrySource, purpose: HandoffIn["purpose"], opts: { upTo?: TurnItem; why?: string | null; newCwd?: string | null; to?: Provider; /** The session it returns to. */ back?: string | null }) {
  const home = src.cwd.match(/^\/Users\/[^/]+/)?.[0] ?? null;
  const all = src.chat ? (opts.upTo ? src.chat.items.slice(0, src.chat.items.indexOf(opts.upTo) + 1) : src.chat.items) : [];
  // Turns a rewind took out of the conversation stay out of the handoff (the agent forgot them; their files went back).
  const items = src.chat ? dropRewound(all, useRewind.getState().states[src.chat.id]?.rewinds ?? []) : all;
  const first = (threadOf(useThreads.getState().list, keyOf(src))?.[0]?.split(":")[0] as Provider | undefined) ?? src.provider;
  const by = spokenWith(src.earlier.map((r) => (r.kind === "prompt" ? (r.full ?? r.text) : null)), first);
  const turns: HandoffTurn[] = [];
  // A chat returning to a model that was there before: only what came after it left.
  for (let i = purpose === "back" && opts.to ? by.lastIndexOf(opts.to) + 1 : 0; i < by.length; ) {
    let end = i;
    while (end < by.length && by[end] === by[i]) end++;
    turns.push(...turnsFromActivity(src.earlier.slice(i, end)).map((t) => ({ ...t, by: by[i] })));
    i = end;
  }
  turns.push(...turnsFromItems(items, src.cwd, home));
  const ch = await changesOf(src);
  // A fork from an earlier turn: the chat's whole list of changes would describe later turns too.
  const files = opts.upTo && opts.upTo !== lastTurn(src) ? filesFromTurns(turns) : (ch.files ?? (turns.some((t) => t.steps.length) ? filesFromTurns(turns) : null));
  const h = buildHandoff({
    purpose,
    words: purpose === "switch" || purpose === "back" ? await wordsOf(src, opts.back ?? null, turns, items.length > 0) : null,
    to: opts.to,
    from: { provider: src.provider, model: src.model, title: src.title, cwd: src.cwd, branch: ch.branch },
    newCwd: opts.newCwd ?? null,
    turns,
    files,
    plan: planOf(items),
    waiting: opts.upTo && opts.upTo !== lastTurn(src) ? null : waitingOf(items),
    why: opts.why ?? null,
    home,
  });
  return { ...h, git: ch.git };
}

/** What was said, for the model that takes the chat over: from the transcript, which has all of it with the summary the
 *  CLI wrote of what is old; from what the chat shows when that can't be read. */
async function wordsOf(src: CarrySource, back: string | null, turns: HandoffTurn[], live: boolean): Promise<Words> {
  const key = keyOf(src);
  const read = key ? await api().threadWords(key, back).catch(() => null) : null;
  // Only a live chat can be ahead of its transcript.
  return read ? (live ? withLast(read, turns) : read) : wordsFromTurns(turns, back ? 60_000 : 120_000);
}

const lastTurn = (src: CarrySource): TurnItem | undefined => {
  const it = src.chat?.items;
  if (!it) return undefined;
  for (let i = it.length - 1; i >= 0; i--) if (it[i].kind === "turn") return it[i] as TurnItem;
  return undefined;
};

/** The new chat is titled from the one it carries on ("<title> (continued)" / "<title> (fork)") once its session is known. */
function named(id: number, provider: Provider, src: CarrySource, kind: "continue" | "fork") {
  const t = carriedTitle(src.title, kind);
  if (t) nameWhenKnown(id, provider, t);
}

function refuseBusy(src: CarrySource): boolean {
  if (!src.busy) return false;
  toast(`${PROVIDER_NAME[src.provider]} is still working in this chat. Stop it first, so two agents don't edit one folder.`, "error");
  return true;
}

/**
 * "Continue in Codex" / "Continue in Claude Code": a new chat on the other agent in the same folder (the same
 * worktree), with the handoff in its composer, not sent: the person reads and edits it, then sends.
 */
export async function continueOnOther(src: CarrySource, why?: string | null): Promise<boolean> {
  if (refuseBusy(src)) return false;
  const t = continueTarget(src.provider);
  if (!t) return false;
  if (!t.ok) {
    toast(`Can't continue in ${PROVIDER_NAME[t.to]}: ${t.why}.`, "error");
    return false;
  }
  const h = await handoffOf(src, "continue", { why });
  const from = keyOf(src);
  return newChat({
    provider: t.to,
    cwd: src.cwd,
    draft: h.text,
    started: (id) => {
      if (from) noteLink(from, id, "continue");
      named(id, t.to, src, "continue");
      toast(`Handoff ready in the new ${PROVIDER_NAME[t.to]} chat: read it, then send${h.left ? ` (${h.left} earlier ${h.left === 1 ? "turn" : "turns"} left out)` : ""}.`);
    },
  });
}

/** Where a fork runs. */
export type ForkWhere = "worktree" | "here";

/** Whether the CLI can fork this point itself: Codex `thread/fork` (any folder), Claude Code `--fork-session` (only in
 *  the same folder: it keeps conversations per folder). A turn without a fork point (from a transcript, failed, older)
 *  can't be. */
export function nativeFork(src: CarrySource, turn: TurnItem | null, where: ForkWhere): boolean {
  if (!src.sessionId) return false;
  if (src.provider === "claude" && where === "worktree") return false;
  if (turn) return !!turn.forkAt;
  return !!src.chat?.items.some((i) => i.kind === "turn") || src.earlier.some((r) => r.kind === "prompt");
}

/** Fork the chat (whole, or up to and including `turn`), in a new worktree or in the same folder. */
export async function forkChat(src: CarrySource, turn: TurnItem | null, where: ForkWhere): Promise<boolean> {
  if (refuseBusy(src)) return false;
  const native = nativeFork(src, turn, where);
  let cwd = src.cwd;
  let note: string | null | undefined = null;
  if (where === "worktree") {
    try {
      const w = await api().worktreeCreate(src.cwd, `fork ${src.title ?? "chat"}`.split(/\s+/).slice(0, 5).join(" "));
      cwd = w.path;
      toast(`New worktree on ${w.branch}`);
      const o = await api()
        .worktreePrepare(w.path)
        .catch(() => null);
      if (o && o.state !== "none") toast(o.state === "ok" ? `Worktree set up (${o.summary})` : o.state === "skipped" ? "Setup skipped: approve coool.json in Settings > Git & worktrees" : `Setup ${o.state}: ${o.summary}`, o.state === "ok" ? undefined : "error");
      note = o?.note;
    } catch (e) {
      toast(`Couldn't make a worktree: ${String(e).replace(/^Error: /, "")}`, "error");
      return false;
    }
  }
  const from = keyOf(src);
  if (native) {
    return newChat({
      provider: src.provider,
      cwd,
      model: src.model,
      permissionMode: src.permissionMode,
      fork: { from: src.sessionId!, at: turn?.forkAt ?? null },
      // The worktree's setup line goes first in the person's first message (APP_SPEC "Project file").
      draft: note ? `${note.replace(/\s+/g, " ").trim()}\n\n` : undefined,
      started: (id) => {
        if (from) noteLink(from, id, "fork");
        named(id, src.provider, src, "fork");
        const rows = forkedHistory(src, turn);
        if (rows.length) useChats.getState().setEarlier(id, rows);
      },
    });
  }
  const h = await handoffOf(src, "fork", { upTo: turn ?? undefined, newCwd: cwd });
  return newChat({
    provider: src.provider,
    cwd,
    model: src.model,
    permissionMode: src.permissionMode,
    draft: withSetupNote(h.text, note),
    started: (id) => {
      if (from) noteLink(from, id, "summary");
      named(id, src.provider, src, "fork");
      toast("Forked from a summary: read it in the composer, then send.");
    },
  });
}

/** The source's history as the forked chat shows it above its own (up to the fork's turn). */
function forkedHistory(src: CarrySource, turn: TurnItem | null): Activity[] {
  const s = src.sessionId ? useStore.getState().sessions.find((x) => x.provider === src.provider && x.id === src.sessionId) : undefined;
  const rows = s?.activity ?? src.earlier;
  if (!turn || !src.chat) return rows;
  // The fork keeps the prompts up to its turn: the earlier history's and this chat's.
  const items = src.chat.items;
  const upTo = items.indexOf(turn);
  const prompts = src.earlier.filter((r) => r.kind === "prompt").length + items.slice(0, upTo + 1).filter((i) => i.kind === "prompt" && !i.unsent).length;
  let seen = 0;
  for (let i = 0; i < rows.length; i++) if (rows[i].kind === "prompt" && ++seen > prompts) return rows.slice(0, i);
  return rows;
}

// ---------- menus ----------

/** Whether each folder is in a git repository, as the Changes reading last said (a fork there defaults to a new worktree). */
const gitOf = new Map<string, boolean>();

/** Reads whether the source's folder is a git repository, for the fork menu (cheap: the Changes summary). */
export async function checkGit(src: CarrySource): Promise<boolean | null> {
  if (gitOf.has(src.cwd)) return gitOf.get(src.cwd)!;
  const g = (await changesOf(src)).git;
  if (g !== null) gitOf.set(src.cwd, g);
  return g;
}

/** "Fork chat" / "Fork from here": in a new worktree (first: the default in a git repository) or in this folder, each
 *  saying when it starts from a summary. Not in a git repository: this folder only. */
export function forkItems(src: CarrySource, turn: TurnItem | null): MenuEntry[] {
  if (!PROVIDER_CAPS[src.provider].fork) return [];
  const base = turn ? "Fork from here" : "Fork chat";
  const git = gitOf.get(src.cwd);
  const wheres: ForkWhere[] = git === false ? ["here"] : ["worktree", "here"];
  const summary = (w: ForkWhere) => (nativeFork(src, turn, w) ? "" : " (starts from a summary)");
  const act = (w: ForkWhere) => () => void forkChat(src, turn, w);
  if (src.busy) return [{ label: `${base} (stop this chat first)`, action: () => {}, enabled: false }];
  if (wheres.length === 1) return [{ label: `${base}${summary("here")}`, action: act("here") }];
  return [{ label: base, items: wheres.map((w) => ({ label: `${w === "worktree" ? "In a new worktree" : "In this folder"}${summary(w)}`, action: act(w) })) }];
}

/** "Continue in Codex" / "Continue in Claude Code" (disabled with the reason when it can't take the chat). */
export function continueItem(src: CarrySource): MenuEntry | null {
  const t = continueTarget(src.provider);
  if (!t) return null;
  const name = PROVIDER_NAME[t.to];
  if (src.busy) return { label: `Continue in ${name} (stop this chat first)`, action: () => {}, enabled: false };
  if (!t.ok) return { label: `Continue in ${name} (${t.why})`, action: () => {}, enabled: false };
  return { label: `Continue in ${name}`, action: () => void continueOnOther(src) };
}
