// The chats that moved between Claude and GPT, as the backend keeps them (app/src-tauri/src/moved.rs), and the rows of
// the sessions such a chat has left.

import { useEffect, useMemo } from "react";
import { create } from "zustand";
import { useStore } from "../store";
import { api } from "./backend";
import { currentOf, joinRows, leftBehind, threadOf, type Thread } from "./threadRules";
import { sessionKey, type Activity, type Provider, type Session } from "./types";

interface Threads {
  list: Thread[];
  /** Left just now, while the new session has no id yet. */
  leaving: string[];
  /** Rows of left sessions, read once. */
  rows: Record<string, Activity[]>;
}
export const useThreads = create<Threads>(() => ({ list: [], leaving: [], rows: {} }));

function tell() {
  const { list, leaving } = useThreads.getState();
  const gone = leftBehind(list);
  for (const k of leaving) gone.add(k);
  useStore.getState().setBehind(gone);
}

/** One after the other: each answer is the whole list. */
let turn: Promise<unknown> = Promise.resolve();
const inTurn = (f: () => Promise<void>) => (turn = turn.then(f, f)) as Promise<void>;

export const loadThreads = () =>
  inTurn(async () => {
    useThreads.setState({ list: await api().threadList().catch(() => []) });
    tell();
  });

/** Lists stop showing `key` at once; `back` undoes it (the other CLI couldn't start). */
export function leave(key: string, back = false) {
  useThreads.setState((s) => {
    const { [key]: _old, ...rows } = s.rows;
    return { leaving: [...s.leaving.filter((k) => k !== key), ...(back ? [] : [key])], rows };
  });
  tell();
}

export const joinThread = (from: string, to: string) => inTurn(() => join(from, to));

async function join(from: string, to: string) {
  const list = await api()
    .threadAdd(from, to)
    // Kept for this run at least.
    .catch(() => [...useThreads.getState().list.filter((t) => !t.includes(from)), [...(threadOf(useThreads.getState().list, from) ?? [from]), to]]);
  useThreads.setState((s) => {
    const { [to]: _old, ...rows } = s.rows;
    return { list, leaving: s.leaving.filter((k) => k !== from && k !== to), rows };
  });
  tell();
}

export const inThread = (key: string) => threadOf(useThreads.getState().list, key) !== null;
export const currentKey = (key: string) => currentOf(useThreads.getState().list, key);

const split = (key: string): [Provider, string] => [key.slice(0, key.indexOf(":")) as Provider, key.slice(key.indexOf(":") + 1)];

/** Rows a left session is shown with at most (the agent can look up all of it). */
const KEPT = 600;

/** A session's rows: as listed, else from its transcript. Rejects when that is gone. */
export async function rowsOf(key: string): Promise<Activity[]> {
  const s = useStore.getState().allSessions.find((x) => sessionKey(x) === key);
  if (s && s.loaded !== false && s.activity.length) return s.activity;
  const had = useThreads.getState().rows[key];
  if (had) return had;
  const [provider, sessionId] = split(key);
  const r = await api().historyEarlier({ provider, sessionId, keep: 0, limit: KEPT });
  useThreads.setState((st) => ({ rows: { ...st.rows, [key]: r.entries } }));
  return r.entries;
}

/** Everything in the chat of `key` so far, for the live chat's history; just the session's own rows when it never moved. */
export async function threadRows(key: string, own?: Activity[]): Promise<Activity[]> {
  const parts = threadOf(useThreads.getState().list, key) ?? [key];
  const rows: Record<string, Activity[]> = {};
  // One at a time: a long session no longer listed is read from its whole transcript.
  for (const k of new Set(parts)) rows[k] = k === key && own ? own : await rowsOf(k).catch(() => []);
  return joinRows(parts, rows);
}

/** A listed session's timeline with the stays in its chat's other sessions in between. */
export function useThreadRows(session: Session, own: Activity[]): Activity[] {
  const key = sessionKey(session);
  const list = useThreads((s) => s.list);
  const read = useThreads((s) => s.rows);
  const all = useStore((s) => s.allSessions);
  const parts = useMemo(() => threadOf(list, key), [list, key]);
  useEffect(() => {
    if (parts) for (const k of new Set(parts)) if (k !== key) void rowsOf(k).catch(() => {});
  }, [parts, key]);
  return useMemo(() => {
    if (!parts) return own;
    const rows: Record<string, Activity[]> = { [key]: own };
    for (const k of parts) rows[k] ??= read[k] ?? all.find((x) => sessionKey(x) === k)?.activity ?? [];
    return joinRows(parts, rows);
  }, [parts, key, own, read, all]);
}
