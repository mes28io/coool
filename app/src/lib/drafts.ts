// What's typed in each chat's composer and not sent yet, by chat id (a terminal session's composer: `pty:<id>`). The composer unmounts when the person switches
// project or chat, so its text lives here and is there again when they come back (until the app quits). Also how a
// prompt that never reached an agent is handed to a new chat ("New chat in this folder").

const drafts = new Map<number | string, string>();

export function setDraft(chat: number | string, text: string) {
  if (text.trim()) drafts.set(chat, text);
  else drafts.delete(chat);
}

export function draftOf(chat: number | string): string {
  return drafts.get(chat) ?? "";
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
