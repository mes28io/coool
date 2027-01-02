// Moving a chat to another provider's models and back, in place (CHAT_SPEC "Moving a chat between models").
// Picking a model only marks it: the chat moves with the person's next message, so a change of mind costs nothing. Each
// CLI keeps its own conversation: a first move starts one, a move back continues the one it had. What happened
// meanwhile goes along with the message (lib/carried.ts), and the agent can look up everything else itself (the
// `earlier_chat` and `project_notes` tools, app/src-tauri/src/moved.rs).

import { create } from "zustand";
import { useStore } from "../store";
import { newChat, resumeSession } from "./actions";
import { attachTo, useAttach } from "./attach";
import { api } from "./backend";
import { carryWithNext } from "./carried";
import { handoffOf, moveReady, type CarrySource } from "./carryOn";
import { useChats } from "./chat";
import { nameWhenKnown } from "./compare";
import { ladderStatusNow } from "./ladder";
import { FAMILY, modeOn, sessionOn, threadOf, type LeftMode } from "./threadRules";
import { joinThread, leave, rowsOf, threadRows, useThreads } from "./threads";
import type { ReopenPick } from "./reopen";
import { standInId } from "./standIn";
import { draftOf, offerDraft, setDraft } from "./drafts";
import { promptText } from "./chat";
import { sessionKey, type Activity, type Provider, type Session } from "./types";

/** What the person picked for the next message, by the composer's key. `model` "": that CLI's default. */
export interface Going {
  provider: Provider;
  model: string;
}
const useGoing = create<{ on: Record<string, Going> }>(() => ({ on: {} }));
export const useGoingTo = (key: number | string): Going | undefined => useGoing((s) => s.on[key]);

/** Marks the move (null: stay). The box's attachments go along: they are kept by the number of the chat it draws. */
export function goTo(key: number | string, to: Going | null, from: number, next: number) {
  const drafts = useAttach.getState().drafts[from] ?? [];
  if (from !== next && drafts.length) {
    for (const d of drafts) useAttach.getState().put(next, d);
    useAttach.getState().clear(from);
  }
  attachTo(to ? from : next, to ? next : null);
  useGoing.setState((s) => {
    const on = { ...s.on };
    if (to) on[key] = to;
    else delete on[key];
    return { on };
  });
}

/** Undoes a picked move for a box that has no model menu of its own (Design mode's). */
export function stay(chat: number) {
  const to = useGoing.getState().on[chat];
  if (to) goTo(chat, null, standInId(to.provider, `move:${chat}`), chat);
}

/** Helpers and background commands that end with the CLI they run in. */
function stillRunning(src: CarrySource): number {
  const s = useStore.getState().sessions.find((x) => x.provider === src.provider && x.id === src.sessionId);
  if (!s || s.status === "ended") return 0;
  return s.agents.filter((a) => !a.finished).length + (s.shells ?? []).filter((x) => x.background).length;
}

// What a chat was allowed when it left a provider, by its session there; gone with the app, then it asks again.
const leftModes = new Map<string, LeftMode>();

/** The mode the chat would go on in with `to` (lib/threadRules.ts `modeOn`). */
export function nextMode(src: Pick<CarrySource, "provider" | "sessionId" | "permissionMode" | "chat">, to: Provider): string {
  const from = src.sessionId ? `${src.provider}:${src.sessionId}` : null;
  const before = sessionOn(threadOf(useThreads.getState().list, from), to);
  const readOnly = !!src.chat && !!useStore.getState().chatInfos[src.chat.id]?.read_only;
  return modeOn(src.provider, to, src.permissionMode, readOnly, before ? leftModes.get(before) : null);
}

/** Waits until no chat runs on session `key` (its CLI was told to stop when the chat left it). */
async function closed(provider: Provider, id: string): Promise<boolean> {
  const open = () => Object.values(useChats.getState().chats).find((c) => c.running && c.provider === provider && c.sessionId === id);
  const first = open();
  if (first && first.state !== "idle") return false;
  if (first) await api().chatStop(first.id).catch(() => {});
  for (let i = 0; open() && i < 60; i++) await new Promise((ok) => setTimeout(ok, 100));
  return !open();
}

const toast = (t: string) => useStore.getState().toast(t, "error");

// The chats being moved now, with the chat each goes on as (null: not started yet): one move at a time, until that one
// has opened or failed.
const moving = new Map<string, number | null>();

function onTheMove(key: string): boolean {
  const id = moving.get(key);
  if (id === undefined || id === null) return id === null;
  const c = useChats.getState().chats[id];
  return !!c && c.running && !c.openFailed && !(c.sessionId && c.ready);
}

/** Moves the chat to `to`'s CLI, in the same pane; the id it goes on with, undefined when it stays (the reason was said). */
export async function moveChat(src: CarrySource, to: Provider, pick: ReopenPick, leaf?: string): Promise<number | undefined> {
  const key = src.sessionId ? `${src.provider}:${src.sessionId}` : `chat:${src.chat?.id}`;
  if (onTheMove(key)) return void toast("This chat is being moved already. One moment.");
  moving.set(key, null);
  let id: number | undefined;
  try {
    return (id = await move(src, to, pick, leaf));
  } finally {
    if (id === undefined) moving.delete(key);
    else moving.set(key, id);
  }
}

async function move(src: CarrySource, to: Provider, pick: ReopenPick, leaf?: string): Promise<number | undefined> {
  const was = FAMILY[src.provider];
  const name = FAMILY[to];
  const can = moveReady(to, ladderStatusNow(), useStore.getState().usage);
  if (src.busy) return void toast(`${was} is still working here. Stop it or let it finish, then send this to ${name}.`);
  const jobs = stillRunning(src);
  if (jobs) return void toast(`${was} still has ${jobs === 1 ? "a job" : `${jobs} jobs`} running here. Let ${jobs === 1 ? "it" : "them"} finish or stop ${jobs === 1 ? "it" : "them"} first.`);
  if (!can.ok) return void toast(`Can't go on with ${name}: ${can.why}.`);

  // Something was said, but its CLI hasn't named the conversation yet: there is nothing to go back to or look up.
  if (!src.sessionId && src.chat?.items.length) return void toast(`${was} is still starting. Try again in a moment.`);
  const from = src.sessionId ? `${src.provider}:${src.sessionId}` : null;
  const thread = threadOf(useThreads.getState().list, from);
  const before = sessionOn(thread, to);
  // Its conversation may have been deleted meanwhile: then it starts anew, with everything.
  const back = before && (await rowsOf(before).then(() => true, () => false)) ? before : null;
  const said = from && (src.chat?.items.length || src.earlier.length);
  const h = said ? await handoffOf(src, back ? "back" : "switch", { to, back }) : null;
  const notes = said && to !== "claude" && !back ? await api().threadNotes(src.cwd).catch(() => null) : null;
  const rows: Activity[] = from ? await threadRows(from) : [];
  const mode = pick.permissionMode ?? nextMode(src, to);
  const model = pick.model || null;

  if (back && !(await closed(to, back.slice(to.length + 1)))) return void toast(`${name}'s side of this chat is still open. Try again in a moment.`);
  // A message from the phone may have started a turn while the chat was being read.
  const working = () => !!src.chat && ((c) => !!c && c.running && c.state !== "idle")(useChats.getState().chats[src.chat.id]);
  if (working()) return void toast(`${was} just started on something here. Let it finish, then send this to ${name}.`);

  if (from) leave(from);
  let id: number | undefined;
  try {
    if (back) {
      const listed = useStore.getState().allSessions.find((s) => sessionKey(s) === back);
      const s = { ...(listed ?? { provider: to, id: back.slice(to.length + 1), cwd: src.cwd, activity: [] }), ...(model ? { model } : {}) } as Session;
      id = await resumeSession(s, leaf, { permissionMode: mode, rows });
    } else await newChat({ provider: to, cwd: src.cwd, model, permissionMode: mode, leaf, started: (x) => (id = x) });
  } catch (e) {
    toast(String(e).replace(/^Error: /, ""));
  }
  if (id === undefined) {
    if (from) leave(from, true);
    return undefined;
  }
  const chat = id;
  if (rows.length) useChats.getState().setEarlier(chat, rows);
  if (h) carryWithNext(chat, to, notes ? `${h.text}\n## Claude Code's saved notes for this project\n\nBackground from earlier work, true when written${to === "codex" ? "; \`project_notes\` opens one" : ""}.\n\n${notes}` : h.text);
  // What was open beside the chat stays beside it.
  useStore.getState().handPanels(from ?? `chat:${src.chat?.id}`, back ?? `chat:${chat}`);
  onceOpen(
    chat,
    (sid) => {
      if (from) {
        void joinThread(from, `${to}:${sid}`);
        leftModes.set(from, { was: src.permissionMode ?? "", became: mode });
        if (src.title) nameWhenKnown(chat, to, src.title);
      }
      // The conversation left is on disk; its process would only wait for messages that never come. Not in the middle
      // of something that reached it just now, though.
      if (src.chat?.running && !working()) void api().chatStop(src.chat.id).catch(() => {});
    },
    () => {
      // It couldn't open: the chat stays where it was, with the message back in its box.
      if (!from) return;
      const c = useChats.getState().chats[chat];
      const text = c?.openFailed?.unsent.map((u) => promptText(u.text)).join("\n\n") || draftOf(chat);
      leave(from, true);
      useStore.getState().handPanels(back ?? `chat:${chat}`, from);
      const live = src.chat && useChats.getState().chats[src.chat.id]?.running ? src.chat.id : null;
      if (live !== null) offerDraft(live, text);
      else setDraft(src.chat ? src.chat.id : `ended:${from}`, text);
      if (leaf) useStore.getState().setPaneTarget(leaf, live !== null ? { kind: "chat", id: live } : { kind: "session", key: from });
      toast(`${name} couldn't open this chat, so it stays with ${was}. Your message is back in the box.`);
    },
  );
  return chat;
}

/** Once the new chat's CLI has opened its conversation; `failed` when it couldn't or ended before. */
function onceOpen(chat: number, open: (session: string) => void, failed: () => void) {
  const look = () => {
    const c = useChats.getState().chats[chat];
    if (c?.openFailed || (c && !c.running)) setTimeout(failed, 300); // a message on its way is refused first
    else if (c?.sessionId && c.ready) open(c.sessionId);
    else return false;
    return true;
  };
  if (look()) return;
  const off = useChats.subscribe(() => look() && off());
}
