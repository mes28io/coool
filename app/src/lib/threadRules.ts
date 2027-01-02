// A chat that moved between models (CHAT_SPEC "Moving a chat between models") is several sessions, one
// per CLI, in the order the person used them (app/src-tauri/src/moved.rs): `[claude:a, codex:b, claude:a]`. Pure, so
// node can test it.

import { carriedTo } from "./carried.ts";
import type { Activity, Provider } from "./types";

export type Thread = readonly string[];

/** The families as the person knows them. */
export const FAMILY: Record<Provider, string> = { claude: "Claude", codex: "GPT", opencode: "OpenCode", antigravity: "Gemini" };

export const threadOf = (list: readonly Thread[], key: string | null): Thread | null => (key ? (list.find((t) => t.includes(key)) ?? null) : null);

/** The session a chat is in now: `key` itself unless its chat moved on. */
export const currentOf = (list: readonly Thread[], key: string): string => threadOf(list, key)?.at(-1) ?? key;

/** Sessions whose chat goes on in another one: lists show the chat once. */
export function leftBehind(list: readonly Thread[]): Set<string> {
  const out = new Set<string>();
  for (const t of list) for (const k of t) if (k !== t[t.length - 1]) out.add(k);
  return out;
}

/** The chat's session on `to`, when it has been there before and can go on in it. OpenCode and Gemini always start a new
 *  one: reopened they keep the wall they began in, whatever mode is picked. */
export const sessionOn = (t: Thread | null, to: Provider): string | null => to === "opencode" || to === "antigravity" ? null : t?.filter((k) => k.startsWith(`${to}:`)).at(-1) ?? null;

const handsOver = (r: Activity) => r.kind === "prompt" && carriedTo(r.full ?? r.text) !== null;

/** Whose each row is: `texts` are the person's messages (null: another row), `first` the one the chat began with. */
export function spokenWith(texts: readonly (string | null)[], first: Provider): Provider[] {
  let p = first;
  return texts.map((t) => (p = (t !== null && carriedTo(t)) || p));
}

/** One session's rows, cut where the chat came to it; `head`: those before the first hand-over. */
function stretches(rows: readonly Activity[]): { head: Activity[]; stays: Activity[][] } {
  const head: Activity[] = [];
  const stays: Activity[][] = [];
  for (const r of rows) {
    if (handsOver(r)) stays.push([]);
    (stays.at(-1) ?? head).push(r);
  }
  return { head, stays };
}

/** Rows a listed session holds at most (crates/core `MAX_ACTIVITY`): one with fewer has its first ones too. */
const LISTED = 300;

/**
 * The whole chat's rows in the order they happened: each stay in a session is its rows from one hand-over to the next.
 * Counted from the end, since a long session's first rows may not be loaded. Rows before the first hand-over are the
 * session's first stay, or for a cut one the stay before the earliest known.
 */
export function joinRows(parts: Thread, rows: Record<string, readonly Activity[] | undefined>): Activity[] {
  const left = new Map<string, ReturnType<typeof stretches>>();
  const out: Activity[][] = [];
  for (let i = parts.length - 1; i >= 0; i--) {
    const k = parts[i];
    if (!left.has(k)) left.set(k, stretches(rows[k] ?? []));
    const s = left.get(k)!;
    const first = !parts.slice(0, i).includes(k);
    if (first) out.push([...s.head.splice(0), ...s.stays.splice(0).flat()]);
    else out.push(s.stays.pop() ?? ((rows[k]?.length ?? 0) >= LISTED ? s.head.splice(0) : []));
  }
  return out.reverse().flat();
}

/** What the chat was allowed on the provider it left, and what that became on the other. */
export interface LeftMode {
  was: string;
  became: string;
}

/**
 * The mode the other CLI goes on in. To GPT: the nearest one (Claude's Bypass has no sandbox, Codex's "never ask" keeps
 * one). To Claude: Ask, since the others' modes don't say whether it may edit without asking, unless the chat left Claude
 * in Accept edits and its mode wasn't touched since (`left`). To OpenCode or Gemini, which never ask: Build (inside coool's
 * walls) only where the chat could edit without asking already, else Plan. One set to read only stays so, and so does an
 * OpenCode or Gemini chat whose mode isn't known (it ended): it may have been in Plan.
 */
export function modeOn(from: Provider, to: Provider, mode: string | null, readOnly = false, left?: LeftMode | null): string {
  const walled = (p: Provider) => p === "opencode" || p === "antigravity";
  const plan = readOnly || mode === "plan" || mode === "read-only" || (walled(from) && !mode);
  const edits = !plan && (walled(from) ? mode === "build" || (from === "antigravity" && mode === "default") : from === "codex" ? mode === "on-request" || mode === "never" : mode === "acceptEdits" || mode === "bypassPermissions");
  if (walled(to)) return !edits ? "plan" : to === "opencode" ? "build" : "default";
  if (to === "codex") return plan ? "read-only" : from === "claude" && mode === "acceptEdits" ? "on-request" : from === "claude" && mode === "bypassPermissions" ? "never" : "untrusted";
  if (plan) return "plan";
  return left && left.became === mode && (left.was === "acceptEdits" || left.was === "bypassPermissions") ? "acceptEdits" : "default";
}
