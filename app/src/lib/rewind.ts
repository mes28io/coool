// Rewind's client side (APP_SPEC "Checkpoints and rewind"): which chat a rewind is about, the confirmation's state,
// the actions, and each chat's checkpoints state (its rewinds fold the timeline). Rules: rewindRules.ts.

import { useEffect } from "react";
import { create } from "zustand";
import { useStore } from "../store";
import { api, type RewindTarget } from "./backend";
import { queueAgentNote } from "./changeNotes";
import { type Chat, useChats } from "./chat";
import { fillDraft } from "./drafts";
import { type CheckpointsState, filesOnlyNote, type RewindPlan, stillThere, undoable } from "./rewindRules";
import { undoTone } from "./rewindTone";

const toast = (t: string, tone: "info" | "error" = "info") => useStore.getState().toast(t, tone);

/** The chat's session and folder; null before it has a session. */
export function rewindTarget(chat: Chat): RewindTarget | null {
  if (!chat.sessionId || !chat.cwd) return null;
  const s = useStore.getState().sessions.find((x) => x.provider === chat.provider && x.id === chat.sessionId);
  return { provider: chat.provider, sessionId: chat.sessionId, cwd: chat.cwd, agents: (s?.agents ?? []).map((a) => a.id), chat: chat.id };
}

interface Ask {
  chatId: number;
  /** The prompt's time and full text (what the composer gets back). */
  at: number;
  text: string;
  plan: RewindPlan | null;
  error: string | null;
  busy: boolean;
}

export const useRewind = create<{ ask: Ask | null; states: Record<number, CheckpointsState> }>(() => ({ ask: null, states: {} }));

const setAsk = (f: (a: Ask) => Partial<Ask>) => useRewind.setState((s) => (s.ask ? { ask: { ...s.ask, ...f(s.ask) } } : s));

/** "Rewind to here" on a turn: shows what would happen, then asks. */
export async function openRewind(chatId: number, at: number, text: string) {
  const c = useChats.getState().chats[chatId];
  const t = c && rewindTarget(c);
  if (!t) {
    toast("This chat has no transcript yet, so there's nothing to rewind.", "error");
    return;
  }
  useRewind.setState({ ask: { chatId, at, text, plan: null, error: null, busy: false } });
  try {
    const plan = await api().rewindPlan(t, at);
    if (useRewind.getState().ask?.at === at) setAsk(() => ({ plan }));
  } catch (e) {
    if (useRewind.getState().ask?.at === at) setAsk(() => ({ error: String(e).replace(/^Error: /, "") }));
  }
}

export const closeRewind = () => useRewind.setState({ ask: null });

/** Rewind (files and conversation) or only the files; then the composer gets the prompt back. */
export async function applyRewind(filesOnly: boolean) {
  const a = useRewind.getState().ask;
  const c = a && useChats.getState().chats[a.chatId];
  const t = c && rewindTarget(c);
  if (!a || !t || a.busy) return;
  setAsk(() => ({ busy: true, error: null }));
  try {
    const r = await api().rewindApply(t, a.at, filesOnly, filesOnly ? a.plan?.token_files : a.plan?.token);
    // The files changed while the confirmation was open: nothing was done; it shows what a rewind would do now.
    if (r.changed) {
      setAsk(() => ({ busy: false, plan: r.changed!, error: r.message }));
      return;
    }
    closeRewind();
    // Only the files went back (asked for, or the conversation was left as it is): the agent hears about it.
    if (filesOnly || (!r.ok && !r.conversation)) queueAgentNote(a.chatId, filesOnlyNote(r.turn, a.text, stillThere(a.plan, r)));
    else fillDraft(a.chatId, a.text);
    toast(r.message, r.ok ? "info" : "error");
    void refreshCheckpoints(a.chatId);
  } catch (e) {
    setAsk(() => ({ busy: false, error: String(e).replace(/^Error: /, "") }));
  }
}

/** "Undo rewind": the files the latest rewind not undone yet changed, back as they were before it. */
export async function undoRewind(chatId: number) {
  const c = useChats.getState().chats[chatId];
  const t = c && rewindTarget(c);
  if (!t) return;
  const which = undoable(useRewind.getState().states[chatId]?.rewinds ?? []);
  try {
    const r = await api().rewindUndo(t, which?.to);
    toast(r.message, undoTone(r));
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""), "error");
  }
  void refreshCheckpoints(chatId);
}

const watching = new Set<number>();
/** How many times in a row a chat's pending cut was looked at again (the wait grows: 3 s, then up to 30 s). */
const tries = new Map<number, number>();

export async function refreshCheckpoints(chatId: number) {
  const c = useChats.getState().chats[chatId];
  const t = c && rewindTarget(c);
  if (!t) return;
  try {
    const s = await api().checkpointsState(t);
    useRewind.setState((st) => ({ states: { ...st.states, [chatId]: s } }));
    // The agent hasn't answered a rewind's cut yet: look again until it has (its answer can change the record).
    if (!s.rewinds.some((r) => r.pending)) tries.delete(chatId);
    else if (!watching.has(chatId)) {
      const n = tries.get(chatId) ?? 0;
      tries.set(chatId, n + 1);
      watching.add(chatId);
      setTimeout(() => {
        watching.delete(chatId);
        void refreshCheckpoints(chatId);
      }, Math.min(30_000, 3000 * 2 ** Math.floor(n / 10)));
    }
  } catch {
    // A build without checkpoints: the card stays as it was.
  }
}

/** The chat's checkpoints state, read again when it gets a session and after each turn. */
export function useCheckpointsState(chat: Chat): CheckpointsState | undefined {
  const idle = chat.state === "idle";
  const prompts = chat.items.reduce((n, i) => n + (i.kind === "prompt" ? 1 : 0), 0);
  useEffect(() => {
    if (chat.sessionId && idle) void refreshCheckpoints(chat.id);
  }, [chat.id, chat.sessionId, idle, prompts]);
  return useRewind((s) => s.states[chat.id]);
}
