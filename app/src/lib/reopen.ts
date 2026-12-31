// The message box of an ended chat is the composer every chat has (attachments, mode, model, voice); its first message
// reopens the chat and is sent. Until then there may be no coool chat behind it: a stand-in gives the composer one to
// draw, under a negative id of its own (attachments are kept by that id), never sent to the backend.

import { type Chat, emptyChat } from "./chat";
import { standInId } from "./standIn";
import type { Session } from "./types";

/** What was picked in the box before the chat is open again; it starts with that. */
export interface ReopenPick {
  model?: string;
  permissionMode?: string;
}

export interface Reopen {
  /** Where its unsent text and review notes are kept. */
  key: number | string;
  placeholder: string;
  /** Opens the chat again; its id, or undefined when it couldn't (the reason was shown). */
  open: (pick: ReopenPick) => Promise<number | undefined>;
}

export function standInChat(s: Pick<Session, "provider" | "id" | "model" | "tokens">, cwd: string): Chat {
  return {
    // Claude Code starts a reopened chat in its default mode, which asks; the others say theirs once open.
    ...emptyChat(standInId(s.provider, s.id), { provider: s.provider, cwd, session_id: s.id, model: s.model || null, permission_mode: s.provider === "claude" ? "default" : null }),
    context: s.tokens?.context ?? 0,
  };
}
