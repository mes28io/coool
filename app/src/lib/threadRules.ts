// A chat that moved between Claude and GPT (CHAT_SPEC "Moving a chat between Claude and GPT") is several sessions, one
// per CLI, in the order the person used them (app/src-tauri/src/moved.rs): `[claude:a, codex:b, claude:a]`. Pure, so
// node can test it.

import { carriedTo } from "./carried.ts";
import type { Activity, Provider } from "./types";

export type Thread = readonly string[];

/** The two families as the person knows them. */
export const FAMILY: Partial<Record<Provider, string>> = { claude: "Claude", codex: "GPT" };

export const threadOf = (list: readonly Thread[], key: string | null): Thread | null => (key ? (list.find((t) => t.includes(key)) ?? null) : null);

/** The session a chat is in now: `key` itself unless its chat moved on. */
export const currentOf = (list: readonly Thread[], key: string): string => threadOf(list, key)?.at(-1) ?? key;

/** Sessions whose chat goes on in another one: lists show the chat once. */
export function leftBehind(list: readonly Thread[]): Set<string> {
  const out = new Set<string>();
  for (const t of list) for (const k of t) if (k !== t[t.length - 1]) out.add(k);
  return out;
}

/** The chat's session on `to`, when it has been there before. */
export const sessionOn = (t: Thread | null, to: Provider): string | null => t?.filter((k) => k.startsWith(`${to}:`)).at(-1) ?? null;

const handsOver = (r: Activity) => r.kind === "prompt" && carriedTo(r.full ?? r.text) !== null;

/** Where the last hand-over in `texts` is (-1: none). */
export function lastHandOver(texts: readonly (string | null)[]): number {
  for (let i = texts.length - 1; i >= 0; i--) if (texts[i] !== null && carriedTo(texts[i]!) !== null) return i;
  return -1;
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
 * one). To Claude: Ask, since Codex's approval policy doesn't say whether it may edit at all, unless the chat left Claude
 * in Accept edits and its mode wasn't touched since (`left`). One set to read only stays so.
 */
export function modeOn(to: Provider, mode: string | null, readOnly = false, left?: LeftMode | null): string {
  if (to === "codex") return mode === "plan" ? "read-only" : mode === "acceptEdits" ? "on-request" : mode === "bypassPermissions" ? "never" : "untrusted";
  if (readOnly || mode === "read-only") return "plan";
  return left && left.became === mode && (left.was === "acceptEdits" || left.was === "bypassPermissions") ? "acceptEdits" : "default";
}
