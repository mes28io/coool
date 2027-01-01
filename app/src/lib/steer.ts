// Steering: notes sent to the agent while a turn runs.
//
// Client calls (CHAT_SPEC "Steering"; if the backend lacks chat_steer the local fallback below is used):
//   chat_steer({ id, text, now }) -> noteId   now=false: deliver at the next step boundary;
//                                             now=true: interrupt the current step and deliver at once
//   chat_steer_cancel({ id, noteId })
// Events (the source of truth for note state, reconciled by note_id; see chat.ts):
//   { type: "steer", note_id, text, state: "queued"|"picked_up"|"interrupted"|"unused"|"cancelled", tool_id }
// plus user_message { steer, note_id } echoing a delivered note (handled in chat.ts).
// Fallback when chat_steer is not available: now=false keeps the note in the client and sends
// it as the next prompt when the turn ends; now=true interrupts (chat_interrupt), waits for the
// turn to end, then sends the note as a prompt.

import { useStore } from "../store";
import { chatCall } from "./actions";
import { api, isNotAvailable } from "./backend";
import { onItsWay, putBack } from "./keep";
import { type Chat, useChats } from "./chat";
import type { Attachment } from "./attachRules";
import { PROVIDER_CAPS } from "./providers";

let missing = false;
let n = 0;

export const steerIsLocal = () => missing;

const toolNow = (chat: Chat): string | null => {
  for (let i = chat.items.length - 1; i >= 0; i--) {
    const it = chat.items[i];
    if (it.kind === "prompt") return null;
    if (it.kind === "tool" && !it.parent) return it.id;
  }
  return null;
};

/** Run `f` once the chat's turn has ended. */
function whenIdle(id: number, f: () => void) {
  let done = false;
  const look = () => {
    const c = useChats.getState().chats[id];
    if (done || (c && c.state !== "idle" && c.running)) return;
    done = true;
    off();
    setTimeout(f, 50);
  };
  const off = useChats.subscribe(look);
  // It may have ended already.
  look();
}

/**
 * A note for the running turn, with any attachments. Both CLIs take a whole message mid-turn, so the attachments go
 * in with the note at the next step (images as images). Without chat_steer (the fallback), the note and its
 * attachments are held and sent as the next message when the turn ends; the strip says which. A note the backend
 * refused (the chat ended, a restart took too long) is kept as "wasn't used", with Send now / Discard, never dropped.
 * False: nothing to send.
 */
export async function steer(chat: Chat, text: string, now: boolean, atts: Attachment[] = []): Promise<boolean> {
  const t = text.trim();
  if (!t && !atts.length) return false;
  const st = useChats.getState();
  const extra = atts.length ? { attachments: atts } : {};
  // A provider that can't steer (PROVIDER_CAPS: OpenCode, Antigravity) takes the fallback: held until the turn ends.
  if (!missing && PROVIDER_CAPS[chat.provider].steer) {
    try {
      const id = await api().chatSteer(chat.id, t, now, atts);
      // The events decide the state (a `now` note acts like a queued one while an approval is pending).
      st.noteAdd(chat.id, { id, text: t, state: "queued", toolId: null, ts: Date.now(), ...extra });
      return true;
    } catch (e) {
      if (!isNotAvailable(e)) {
        useStore.getState().toast(String(e), "error");
        st.noteAdd(chat.id, { id: `kept:${++n}`, text: t, state: "unused", toolId: null, ts: Date.now(), local: true, ...extra });
        return true;
      }
      missing = true;
    }
  }
  const id = `local:${++n}`;
  if (!now) {
    st.noteAdd(chat.id, { id, text: t, state: "queued", toolId: null, ts: Date.now(), local: true, ...extra });
    return true;
  }
  st.noteAdd(chat.id, { id, text: t, state: "interrupted", toolId: toolNow(chat), ts: Date.now(), local: true, ...extra });
  await chatCall(chat.id, () => api().chatInterrupt(chat.id));
  whenIdle(chat.id, () => {
    sendHeld(chat.id, t, atts);
    // On its way as a message now: no longer this page's to keep.
    st.noteSet(chat.id, id, { local: false });
  });
  return true;
}

/** The notes' text and attachments as one message. */
const joined = (notes: { text: string; attachments?: Attachment[] }[]) => ({ text: notes.map((x) => x.text).filter(Boolean).join("\n\n"), atts: notes.flatMap((x) => x.attachments ?? []) });

/** Withdraw a note. False when the backend refused (the note stays queued and a toast says why). */
export async function cancelNote(chat: Chat, noteId: string): Promise<boolean> {
  const note = chat.notes.find((x) => x.id === noteId);
  if (!note) return true;
  if (note.local) {
    useChats.getState().noteDrop(chat.id, noteId);
    return true;
  }
  try {
    await api().chatSteerCancel(chat.id, noteId);
    useChats.getState().noteDrop(chat.id, noteId); // the `cancelled` event removes it too
    return true;
  } catch (e) {
    const msg = e instanceof Error ? e.message : String(e);
    useStore.getState().toast(chat.provider === "codex" ? "Codex already has this note" : /taken in|already|not queued|no such/i.test(msg) ? "The agent already took this note in" : msg, "info");
    return false;
  }
}

/** Codex can withdraw a note only while coool holds it: while an approval or a question is pending. */
export const canCancel = (chat: Chat, n: { local?: boolean }) => chat.provider !== "codex" || !!n.local || !!chat.pendingPermission || !!chat.pendingQuestion;

/**
 * Deliver a queued note immediately: withdraw it and send it again with now=true. (If the agent took it in meanwhile,
 * the withdrawal fails and it stays delivered; if the new note can't be sent, it is kept as unused.)
 */
export async function noteNow(chat: Chat, noteId: string) {
  const note = chat.notes.find((x) => x.id === noteId);
  if (!note) return;
  if (!(await cancelNote(chat, noteId))) return;
  await steer(chat, note.text, true, note.attachments);
}

/** Sends what was held; if it can't be sent it goes to the chat's box. */
function sendHeld(chat: number, text: string, atts: Attachment[]) {
  const there = onItsWay(chat, text, atts);
  void chatCall(chat, () => api().chatSend(chat, text, atts)).then((ok) => {
    if (!ok) putBack(String(chat), { text, atts });
    there();
  });
}

/** Notes the turn ended without using: send them now as the next prompt, or discard. */
export function sendUnused(chat: Chat) {
  const un = chat.notes.filter((x) => x.state === "unused");
  if (!un.length) return;
  for (const x of un) useChats.getState().noteDrop(chat.id, x.id);
  const m = joined(un);
  sendHeld(chat.id, m.text, m.atts);
}
export function discardUnused(chat: Chat) {
  for (const x of chat.notes) if (x.state === "unused") useChats.getState().noteDrop(chat.id, x.id);
}

/** Fallback: notes held in the client are sent as one prompt when the turn has ended. */
export function flushLocal(chat: Chat) {
  const held = chat.notes.filter((x) => x.local && x.state === "queued");
  if (!held.length) return;
  for (const x of held) useChats.getState().noteDrop(chat.id, x.id);
  const m = joined(held);
  sendHeld(chat.id, m.text, m.atts);
}
