// What's typed in each chat's composer and not sent yet, by chat id (a terminal session's composer: `pty:<id>`). The composer unmounts when the person switches
// project or chat, so its text lives here and is there again when they come back (lib/keep.ts keeps it past a reload,
// an unexpected end or a quit). Also how a prompt that never reached an agent is handed to a new chat ("New chat in this folder").

const drafts = new Map<number | string, string>();

/** Every box with something typed in it. */
export const allDrafts = () => [...drafts];

const watchers = new Set<(chat: number | string, text: string) => void>();

export function setDraft(chat: number | string, text: string) {
  const before = drafts.get(chat) ?? "";
  if (text.trim()) drafts.set(chat, text);
  else drafts.delete(chat);
  if ((drafts.get(chat) ?? "") !== before) for (const w of watchers) w(chat, drafts.get(chat) ?? "");
}

/** Every change to a chat's draft, whoever made it (the Code composer and Design mode's floating chat share one draft). Returns the unsubscribe. */
export function onDraftChange(f: (chat: number | string, text: string) => void): () => void {
  watchers.add(f);
  return () => watchers.delete(f);
}

/** Puts a message that failed to send back, but only into an empty draft: what the person typed since is never overwritten. */
export function restoreDraft(chat: number | string, text: string) {
  if (!draftOf(chat).trim()) setDraft(chat, text);
}

export function draftOf(chat: number | string): string {
  return drafts.get(chat) ?? "";
}

/**
 * Puts `text` in a chat's composer for the person to read and send (never sent from here), after what is typed there
 * already. An open composer takes it at once (`coool-draft`); a closed one finds it when it opens.
 */
export function offerDraft(chat: number, text: string) {
  const cur = draftOf(chat).trimEnd();
  setDraft(chat, cur ? `${cur}\n\n${text}` : text);
  if (typeof window !== "undefined") window.dispatchEvent(new CustomEvent("coool-draft", { detail: { chat } }));
}

const fills = new Set<(chat: number | string, text: string) => void>();

/** Puts `text` in a chat's composer, open or not (a rewind hands back the rewound turn's prompt to edit and retry). */
export function fillDraft(chat: number | string, text: string) {
  setDraft(chat, text);
  for (const f of fills) f(chat, text);
}

/** An open composer follows `fillDraft`. Returns the unsubscribe. */
export function onFillDraft(f: (chat: number | string, text: string) => void): () => void {
  fills.add(f);
  return () => fills.delete(f);
}
