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
