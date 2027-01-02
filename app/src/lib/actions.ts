// User-level chat flows shared by the sheet, palette, session view and cards.
// Every flow fails soft when the backend has no chat commands yet
// (NotAvailable): it falls back to the PTY flow and says so.

import { create } from "zustand";
import { designChat, modeOwner, useStore } from "../store";
import { keyMode } from "./design/chatModes";
import { api, isNotAvailable } from "./backend";
import { useChats, type PermissionAnswer } from "./chat";
import { getChatDefaults, seenModelsNow } from "./prefs";
import { chatLadderOf, ladderOptions, launchedLadderNow, noteLaunched, setChatLadder, type ChatLadder } from "./ladder";
import { restartLadder, parseRestart } from "./restartRules";
import { contextOptions, noteContextLaunched } from "./agentContext";
import { estimateSize } from "./termlite";
import { draftOf, setDraft } from "./drafts";
import { onItsWay } from "./keep";
import { startMode } from "./startModes";
import { reopensFromOwnRecord } from "./providers";
import type { Activity, Provider, RememberOption, ResetOutcome, Session } from "./types";
import { sessionKey } from "./types";
import { inThread, threadRows } from "./threads";
import type { Attachment } from "./attachRules";

const toast = (t: string, tone: "info" | "error" = "info") => useStore.getState().toast(t, tone);

function place(target: { kind: "chat"; id: number } | { kind: "pty"; id: number }, leaf?: string) {
  const st = useStore.getState();
  if (leaf) st.setPaneTarget(leaf, target);
  else st.open(target);
}

/** New chat (default for anything coool starts). Falls back to a terminal session. */
/** `draft`: text put in the new chat's composer, not sent. */
/** `context`: this chat's coool context, over Settings' default (APP_SPEC "coool context"). */
/** `attachments`: sent with the first prompt (the New session sheet's tray). `started`: the new chat's id, once it exists. */
/** `account`: Claude Platform (APP_SPEC "Claude Platform"): a key's id or "subscription"; absent: the folder's default. */
/** `fresh`: a chat of its own (the New session sheet), in Code mode unless it was asked for in an empty Design mode; else it carries the
 *  chat on screen on (/clear, a fork, a handoff) and keeps its Code / Design mode. */
/** `fork`: a native fork of session `from` (through the turn whose fork point is `at`), CHAT_SPEC "Carrying a chat on". */
export async function newChat(a: { provider: Provider; cwd: string; prompt?: string; draft?: string; leaf?: string; model?: string | null; permissionMode?: string | null; ladder?: ChatLadder; context?: boolean; attachments?: Attachment[]; account?: string | null; fork?: { from: string; at: string | null }; started?: (id: number) => void; background?: boolean; fresh?: boolean; from?: number }): Promise<boolean> {
  const st0 = useStore.getState();
  const design = st0.appMode === "design" && (!a.fresh || designChat(st0) === null);
  try {
    // Settings > General: what a new chat starts with, unless the caller chose.
    const d = getChatDefaults()[a.provider];
    const model = a.model === undefined ? d.model : a.model;
    // OpenCode starts in plan unless build was chosen (lib/startModes.ts).
    const mode = startMode(a.provider, a.permissionMode === undefined ? d.mode : a.permissionMode);
    // Settings > Ladder (or the sheet's own choice): the tier table from the models this CLI reported.
    const ladder = ladderOptions(a.provider, model ?? null, seenModelsNow(), a.ladder);
    const context = contextOptions(a.context);
    const fork = a.fork ? { resume: a.fork.from, fork: { at: a.fork.at } } : {};
    const id = await api().startChat({ provider: a.provider, cwd: a.cwd, model: model ?? null, permission_mode: mode ?? null, ladder, context, account: a.account ?? null, ...fork });
    noteLaunched(id, ladder);
    noteContextLaunched(id, !!context);
    // The sheet's own choice is this chat's from now on (its chip shows it; a resume keeps it once the session is known).
    if (a.ladder) setChatLadder({ id, provider: a.provider, sessionId: null }, a.ladder);
    // The mode it was started in, until its CLI says (a chat that never opens keeps it: "New chat in this folder").
    useChats.getState().ensure({ id, provider: a.provider, cwd: a.cwd, session_id: null, model: model ?? null, permission_mode: mode ?? null, state: "idle", running: true });
    if (a.draft) setDraft(id, a.draft);
    if (design && (!a.background || a.fresh)) useStore.getState().setChatAppMode(id, "design");
    // `background` (the sheet's ⇧⌘↵, a compare set): listed in the sidebar, not opened.
    if (!a.background) place({ kind: "chat", id }, a.leaf);
    a.started?.(id);
    if (a.prompt?.trim() || a.attachments?.length) {
      const there = onItsWay(id, a.prompt?.trim() ?? "", a.attachments, { from: a.from });
      await api().chatSend(id, a.prompt?.trim() ?? "", a.attachments).finally(there);
    }
    return true;
  } catch (e) {
    if (!isNotAvailable(e)) throw e;
    toast("Chat sessions aren't available in this build yet, so this one opened in the terminal.");
    const { rows, cols } = estimateSize();
    const id = await api().spawnSession({ provider: a.provider, cwd: a.cwd, args: a.prompt?.trim() ? [a.prompt.trim()] : [], rows, cols });
    const st = useStore.getState();
    st.setMode({ kind: "pty", id }, "terminal");
    if (!a.background) place({ kind: "pty", id }, a.leaf);
    return true;
  }
}

/** Sessions being reopened: a second ask gets the same chat, never another CLI on the same conversation. */
const reopening = new Map<string, Promise<number>>();
const liveChat = (s: Session) => Object.values(useChats.getState().chats).find((c) => c.running && c.provider === s.provider && c.sessionId === s.id)?.id;

/** Resume an ended (or external, stopped) session as a chat; terminal as fallback or on request. */
export async function resumeSession(s: Session, leaf?: string, opts?: { terminal?: boolean; permissionMode?: string | null; /** Started where it is shown already, if anywhere: nothing opens or comes to the front. */ quiet?: boolean; /** Its earlier messages come from the caller (lib/switchModel.ts). */ rows?: Activity[] }): Promise<number | undefined> {
  const st = useStore.getState();
  try {
    if (!opts?.terminal) {
      try {
        const key = sessionKey(s);
        if (opts?.quiet && (reopening.has(key) || liveChat(s) !== undefined)) return undefined;
        const going = reopening.get(key) ?? liveChat(s);
        if (going !== undefined) {
          const id = await going;
          place({ kind: "chat", id }, leaf);
          return id;
        }
        // The session's own Ladder choice (the composer chip) applies from this start on; else the default.
        const own = chatLadderOf({ id: -1, provider: s.provider, sessionId: s.id });
        const ladder = ladderOptions(s.provider, s.model || null, seenModelsNow(), own);
        const context = contextOptions();
        const start = api().startChat({ provider: s.provider, cwd: s.cwd, resume: s.id, model: s.model || null, permission_mode: opts?.permissionMode ?? null, ladder, context });
        reopening.set(key, start);
        const id = await start.finally(() => reopening.delete(key));
        noteLaunched(id, ladder);
        noteContextLaunched(id, !!context);
        useChats.getState().ensure({ id, provider: s.provider, cwd: s.cwd, session_id: s.id, model: s.model || null, state: "idle", running: true });
        // A reopened OpenCode chat's earlier turns come first in its own events (coool's record): no Earlier of its own.
        if (!reopensFromOwnRecord(s.provider)) useChats.getState().setEarlier(id, opts?.rows ?? s.activity);
        // A chat that moved between models shows all of it (lib/threads.ts).
        if (!opts?.rows && inThread(key)) void threadRows(key, reopensFromOwnRecord(s.provider) ? [] : undefined).then((rows) => rows.length && useChats.getState().setEarlier(id, rows));
        if (!opts?.quiet) st.setMode({ kind: "session", key: sessionKey(s) }, "activity");
        // Its Code / Design mode: resumed from the screen, what is on screen stays; from elsewhere, what it was left in.
        const now = useStore.getState();
        st.setChatAppMode(id, modeOwner(now).key === sessionKey(s) ? now.appMode : keyMode(now.chatModes, sessionKey(s)));
        if (!opts?.quiet) place({ kind: "chat", id }, leaf);
        return id;
      } catch (e) {
        if (!isNotAvailable(e)) throw e;
        if (opts?.quiet) return undefined;
        toast("Chat sessions aren't available in this build yet, so this resumed in the terminal.");
      }
    }
    const { rows, cols } = estimateSize();
    const id = await api().resumeSession({ provider: s.provider, sessionId: s.id, cwd: s.cwd, rows, cols });
    st.setMode({ kind: "pty", id }, "terminal");
    st.setMode({ kind: "session", key: sessionKey(s) }, "terminal");
    place({ kind: "pty", id }, leaf);
  } catch (e) {
    toast(String(e), "error");
  }
}

/** Chats whose restart is under way (the header's button shows it; a second press waits for the first). */
export const useRestarting = create<{ on: Record<number, true>; set: (id: number, on: boolean) => void }>((set) => ({
  on: {},
  set: (id, on) =>
    set((s) => {
      const next = { ...s.on };
      if (on) next[id] = true;
      else delete next[id];
      return { on: next };
    }),
}));

/** Restart chat `id` (CHAT_SPEC "Restart"): its CLI stops and starts again on the same conversation, in the same chat
 *  (tab, pane and history stay). Asks first while a turn runs. `message` ("continue") is sent once it is back. */
export function askRestart(id: number, message = "") {
  const c = useChats.getState().chats[id];
  if (!c) return;
  if (c.running && c.state !== "idle") {
    useStore.getState().setSheet({ kind: "restart", chat: id, provider: c.provider, message });
    return;
  }
  void restartChat(id, message);
}

export async function restartChat(id: number, message = ""): Promise<boolean> {
  const r = useRestarting.getState();
  if (r.on[id]) return false;
  r.set(id, true);
  const taken = () => message.trim() && parseRestart(draftOf(id).trim())?.message?.trim() === message.trim() && setDraft(id, "");
  try {
    // Its Ladder as a new chat on the same provider and model would get it now (APP_SPEC "Ladder 3.1").
    const c = useChats.getState().chats[id];
    const launched = launchedLadderNow(id);
    const ladder = c ? restartLadder(launched, chatLadderOf({ id, provider: c.provider, sessionId: c.sessionId }), (own) => ladderOptions(c.provider, c.model ?? null, seenModelsNow(), own)) : null;
    await api().chatRestart(id, message.trim() || null, ladder);
    taken();
    // What it now runs with, as far as the page can tell (the backend keeps a chat with Ladder off, off).
    if (ladder && launched) noteLaunched(id, ladder);
    return true;
  } catch (e) {
    if (isNotAvailable(e)) {
      useChats.getState().local(id, { level: "warn", text: "Restart isn't available in this build yet. Stop the chat, then send a message to resume it." });
      return false;
    }
    // The backend no longer holds the chat (it ended a while ago): resume its session in this pane instead.
    const c = useChats.getState().chats[id];
    const s = c?.sessionId ? useStore.getState().sessions.find((x) => x.provider === c.provider && x.id === c.sessionId) : undefined;
    if (/no such chat/i.test(String(e)) && s) {
      const st = useStore.getState();
      const tab = st.tabs.find((t) => t.id === st.activeTab);
      const nid = await resumeSession(s, tab?.focus);
      if (nid !== undefined && message.trim() && (await chatCall(nid, () => api().chatSend(nid, message.trim())))) taken();
      return nid !== undefined;
    }
    toast(String(e), "error");
    return false;
  } finally {
    useRestarting.getState().set(id, false);
  }
}

/** Secondary action: continue a chat's session in the real CLI. */
export async function openChatInTerminal(chat: number, s: Session | null) {
  const st = useStore.getState();
  const handoff = useChats.getState().setHandoff;
  handoff(chat, true);
  try {
    const pty = await api().openInTerminal(chat);
    // The backend links the terminal to the session before answering; keep
    // the handoff a moment longer so the linked snapshot lands first.
    setTimeout(() => handoff(chat, false), 3000);
    if (s) {
      st.notePty(sessionKey(s), pty);
      st.setMode({ kind: "session", key: sessionKey(s) }, "terminal");
    } else {
      st.setMode({ kind: "pty", id: pty }, "terminal");
      st.open({ kind: "pty", id: pty });
    }
  } catch (e) {
    handoff(chat, false);
    if (isNotAvailable(e)) {
      useChats.getState().local(chat, { level: "warn", text: "Open in terminal isn't available in this build yet." });
      if (s?.status === "ended") return resumeSession(s, undefined, { terminal: true });
      return;
    }
    toast(String(e), "error");
  }
}

/** Wrap a chat command: NotAvailable becomes an inline notice, other errors a toast. */
export async function chatCall(chat: number, f: () => Promise<unknown>): Promise<boolean> {
  try {
    await f();
    return true;
  } catch (e) {
    if (isNotAvailable(e)) useChats.getState().local(chat, { level: "warn", text: `${e.message}.` });
    else toast(String(e), "error");
    return false;
  }
}

/** Ask the backend for a fresh plan-usage reading; it arrives with a later `sessions` payload. Rejects if the command fails. */
export function usageRefresh(provider: Provider): Promise<void> {
  return api().usageRefresh(provider);
}

/** Spend one Codex reset credit (CHAT_SPEC "Reset credits"). Rejects with the CLI's message if it fails. */
export function usageResetCodex(idempotencyKey: string): Promise<ResetOutcome> {
  return api().usageResetCodex(idempotencyKey);
}

/** Answer a question card: per question, the picked labels and/or typed text; null declines. */
export function answerQuestion(chat: number, requestId: string, answers: string[][] | null) {
  useChats.getState().answerQuestion(chat, requestId, answers ?? "declined");
  void chatCall(chat, () => (answers ? api().chatRespondQuestion(chat, requestId, answers) : api().chatRespondPermission(chat, requestId, false, false))).then((ok) => {
    // Refused (e.g. the turn ended meanwhile): let the card be answered again if it is still open.
    if (!ok) useChats.getState().answerQuestion(chat, requestId, "answered");
  });
}

/** Allow once, deny, or allow and apply one of the request's remember options. */
export function answerPermission(chat: number, requestId: string, a: Exclude<PermissionAnswer, "answered" | "always">, remember?: never): void;
export function answerPermission(chat: number, requestId: string, a: "always", remember: RememberOption): void;
export function answerPermission(chat: number, requestId: string, a: Exclude<PermissionAnswer, "answered">, remember?: RememberOption) {
  if (a === "always" && !remember) return;
  // A second click while the card fades out (or Allow on the card and in Mission control) answers nothing: the CLI
  // already has the answer, and asking again only raised "no pending permission request".
  const done = useChats.getState().chats[chat]?.items.some((i) => i.kind === "permission" && i.requestId === requestId && i.answer);
  if (done) return;
  useChats.getState().answer(chat, requestId, a, remember);
  void chatCall(chat, () => api().chatRespondPermission(chat, requestId, a !== "deny", false, a === "always" ? remember!.id : null));
}
