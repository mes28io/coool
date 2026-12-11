// The keyboard flow for a person running many chats (APP_SPEC "Flow"), the pure part: which chat wants the person
// next (send and go to next, ⌘] / ⌘[), and the New session sheet's "same prompt, several models" (the picks, their
// cap, when a start is refused, the titles and worktree names of the set). lib/flow.ts wires it; tests: flowRules.test.ts.

import type { Provider } from "./types.ts";
import { PROVIDER_SHORT } from "./providers.ts";

// ---------- which chat is next ----------

/** A chat the queue may hold, as the sidebar knows it now. */
export interface FlowChat {
  key: string;
  /** Waits on the person (an approval, a question, the CLI says so). */
  needs: boolean;
  /** Finished a turn the person has not looked at (the sidebar's green dot). */
  unread: boolean;
  /** Its place in Recent: settled, snoozed and archived chats are skipped (a chat that needs the person is never hidden). */
  hidden: boolean;
  /** Since when it needs the person (the Working strip's time), for the oldest-first order. */
  since: number;
  /** Its sort time in Recent (newest first). */
  at: number;
}

const byKey = (a: FlowChat, b: FlowChat) => (a.key < b.key ? -1 : a.key > b.key ? 1 : 0);

/**
 * The chats that want the person, in the order they are visited: every one that needs the person, oldest first; then
 * the unread finished ones in Recent order (newest first). Settled, snoozed and archived ones are left out.
 */
export function flowQueue(chats: readonly FlowChat[]): FlowChat[] {
  const needs = chats.filter((c) => c.needs).sort((a, b) => a.since - b.since || byKey(a, b));
  const unread = chats.filter((c) => !c.needs && c.unread && !c.hidden).sort((a, b) => b.at - a.at || byKey(a, b));
  return [...needs, ...unread];
}

/**
 * The chat to open after sending from `current`: the head of the queue, `current` left out (it just got its
 * message). Null when nothing else wants the person: stay.
 */
export function nextAfterSend(chats: readonly FlowChat[], current: string | null): string | null {
  return flowQueue(chats).find((c) => c.key !== current)?.key ?? null;
}

/**
 * ⌘] (dir 1) and ⌘[ (dir -1): the next or previous chat in the queue from `current`, round the end. From a chat not in
 * the queue, ⌘] opens its head and ⌘[ its tail. Null when nothing (else) is in it.
 */
export function stepQueue(chats: readonly FlowChat[], current: string | null, dir: 1 | -1): string | null {
  const q = flowQueue(chats).map((c) => c.key);
  const at = current === null ? -1 : q.indexOf(current);
  if (at < 0) return q.length ? (dir === 1 ? q[0] : q[q.length - 1]) : null;
  if (q.length < 2) return null;
  return q[(at + dir + q.length) % q.length];
}

// ---------- same prompt, several models ----------

/** At most this many chats from one compare start. */
export const COMPARE_CAP = 4;

/** One chosen model: which CLI, and its model id (null: the CLI's default). */
export interface ModelPick {
  provider: Provider;
  model: string | null;
}

export const samePick = (a: ModelPick, b: ModelPick) => a.provider === b.provider && a.model === b.model;

/** Adds or removes a pick; a full set takes no more (the caller says so). */
export function togglePick(picks: readonly ModelPick[], p: ModelPick, cap = COMPARE_CAP): { picks: ModelPick[]; full: boolean } {
  if (picks.some((x) => samePick(x, p))) return { picks: picks.filter((x) => !samePick(x, p)), full: false };
  if (picks.length >= cap) return { picks: [...picks], full: true };
  return { picks: [...picks, p], full: false };
}

/**
 * Why a compare start can't go, or null. Several chats in one folder would edit the same files: each gets its own
 * worktree, so the folder must be a git repository.
 */
export function compareProblem(d: { picks: number; repo: boolean; terminal: boolean }): string | null {
  if (d.picks < 2) return null;
  if (d.picks > COMPARE_CAP) return `Compare up to ${COMPARE_CAP} models at once`;
  if (d.terminal) return "Comparing models starts chats, not terminals: turn off “Use terminal instead”";
  if (!d.repo) return "Comparing models needs a git repository: each model works in its own worktree, and this folder isn't one";
  return null;
}

/** "Opus", "Sonnet 4.5", "GPT-6.2", "Codex" (its default): the short name a set's titles carry. */
export function pickLabel(p: ModelPick, label: (id: string) => string): string {
  if (!p.model) return PROVIDER_SHORT[p.provider];
  const l = label(p.model);
  return /^gpt-/i.test(l) ? `GPT-${l.slice(4)}` : l;
}

/** The labels of a set, made distinct where two would read the same ("Opus", "Opus 2"). */
export function pickLabels(picks: readonly ModelPick[], label: (id: string) => string): string[] {
  const seen = new Map<string, number>();
  return picks.map((p) => {
    const l = pickLabel(p, label);
    const n = (seen.get(l) ?? 0) + 1;
    seen.set(l, n);
    return n > 1 ? `${l} ${n}` : l;
  });
}

/** "<title> · Opus": one chat of a set. The title is cut so the model name always shows. */
export function compareTitle(title: string, model: string, max = 72): string {
  const t = title.trim() || "Compare";
  const room = max - model.length - 3;
  const head = t.length > room ? `${t.slice(0, Math.max(8, room - 1)).trimEnd()}…` : t;
  return `${head} · ${model}`;
}

/** "<title> (continued)" / "<title> (fork)": the new chat of a carry-on. The source's title is cut so the word always shows. */
export function carriedTitle(title: string | null | undefined, kind: "continue" | "fork", max = 72): string | null {
  const t = (title ?? "").trim();
  if (!t) return null;
  const tag = kind === "fork" ? "(fork)" : "(continued)";
  const room = max - tag.length - 1;
  const head = t.length > room ? `${t.slice(0, Math.max(8, room - 1)).trimEnd()}…` : t;
  return `${head} ${tag}`;
}

/**
 * A compare chat's title taken apart: "Fix the login bug · Opus 5.5" is the title and its model. Rows show the model
 * as its own chip so a long title cuts instead. Null for any other title (only model-like suffixes count).
 */
export function splitCompareTitle(title: string): { head: string; model: string } | null {
  const m = /^(.+?) · ((?:opus|sonnet|haiku|fable|claude|gpt|codex|gemini|glm|kimi|qwen|deepseek|grok|o\d)[\w.\- ]{0,22})$/i.exec(title.trim());
  return m && m[1].trim() ? { head: m[1].trim(), model: m[2].trim() } : null;
}

/** The new worktree's name (its branch is coool/<slug of this>): the prompt's first words and the model, so a set's branches differ. */
export function compareWorktreeName(prompt: string, model: string): string {
  const words = prompt.trim().split(/\s+/).filter(Boolean).slice(0, 4).join(" ");
  return `${words || "compare"} ${model}`;
}
