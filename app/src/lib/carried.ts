// What coool tells a model that takes a chat over from another provider's (CHAT_SPEC "Moving a chat between models"): a block after the person's message. The agent reads it; the chat, titles and the phone never show it
// (crates/core/src/tags.rs looks for the same words). At the end, so a message cut short still starts with the
// person's own words.

import type { Provider } from "./types";

const SAYS = "Added by coool, not typed by the person.";
const OPEN = '<coool-carried to="';
const BLOCK = /^<coool-carried to="(claude|codex|opencode|antigravity)">\s+Added by coool, not typed by the person\./;

/** A message as the person wrote it, and the provider it handed the chat to (null: none). */
export function splitCarried(t: string): { text: string; to: Provider | null } {
  const at = t.lastIndexOf(OPEN);
  if (at < 0) return { text: t, to: null };
  const m = BLOCK.exec(t.slice(at, at + 120));
  const before = t.slice(0, at);
  if (!m || !(before.endsWith("\n\n") || before.endsWith(" "))) return { text: t, to: null };
  const text = before.replace(/[ \n]+$/, "");
  // Only attachments were sent: coool's own tag is all there is.
  return { text: /^\[Code mode[^\]\n]*\]$/.test(text) ? "" : text, to: m[1] as Provider };
}

export const carriedTo = (t: string): Provider | null => splitCarried(t).to;

/** `text` with the block after it. A slash command stays as it is (null: the block waits for the next message). */
export function withCarried(text: string, to: Provider, body: string): string | null {
  if (text.startsWith("/")) return null;
  // Nothing quoted in it can look like the block's own start or end.
  const safe = body.replace(/coool-carried/gi, "coool carried").trim();
  // Codex takes a message that starts with "<" for one of its own wrappers.
  return `${text.trim() ? text : "[Code mode]"}\n\n${OPEN}${to}">\n${SAYS}\n\n${safe}\n</coool-carried>`;
}

// ---------- waiting for the next message ----------

const waiting = new Map<number, { to: Provider; body: string }>();

export const carryWithNext = (chat: number, to: Provider, body: string) => void waiting.set(chat, { to, body });

/** Sends `text` to `chat`, with what waits for its first message. Kept for another try when the send fails. */
export async function sendCarrying(chat: number, text: string, send: (text: string) => Promise<void>): Promise<void> {
  const w = waiting.get(chat);
  const out = w && withCarried(text, w.to, w.body);
  if (!w || !out) return send(text);
  waiting.delete(chat);
  try {
    await send(out);
  } catch (e) {
    waiting.set(chat, w);
    throw e;
  }
}
