// One unsent message per chat, shared by the Code composer and Design mode's floating chat (both stay mounted):
// the text starts from the chat's draft, is saved as it changes, and follows the other box's edits with the cursor at the end.

import { useEffect, type RefObject } from "react";
import { onDraftChange, setDraft } from "./drafts";

export function useDraftSync(chat: number | string, text: string, setText: (t: string) => void, field: RefObject<HTMLTextAreaElement | null>) {
  useEffect(() => setDraft(chat, text), [chat, text]);
  useEffect(
    () =>
      onDraftChange((c, t) => {
        if (c !== chat) return;
        // A box showing only blanks and a draft that is empty are the same thing: leave the typed spaces.
        if (t === text || (!t.trim() && !text.trim())) return;
        setText(t);
        requestAnimationFrame(() => field.current?.setSelectionRange(t.length, t.length));
      }),
    [chat, text, setText, field],
  );
}
