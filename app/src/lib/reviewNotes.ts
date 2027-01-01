// Review notes on diff lines, by chat (APP_SPEC "Changes" > Review notes; CHAT_SPEC "Composer" > Review notes). The
// person writes them on lines of the Changes panel's diffs (or a pending edit's diff in the timeline); they show inline
// there and as chips in that chat's composer, and go with the next message sent from it (lib/reviewRules.ts builds the
// text). Like lib/drafts.ts they survive tab, chat and project switches, and lib/keep.ts keeps them past a reload or a quit.
//
// Keyed by the chat's id, or for an ended session with no coool chat behind it `ended:<provider>:<session id>` (the
// key the ended-chat composer in SessionView uses for its draft too).

import { useEffect, useRef } from "react";
import { create } from "zustand";
import type { ReviewAnchor, ReviewNote } from "./reviewRules";

export type ReviewKey = number | string;

/** The note field that is open: on which lines, and which note it edits (null: a new one). */
export interface ReviewDraft {
  anchor: ReviewAnchor;
  edit: string | null;
}

interface State {
  notes: Record<string, ReviewNote[]>;
  draft: Record<string, ReviewDraft | null>;
  /** Bumped by ⌘↵ in a note field: the chat's composer sends (its text and every note). */
  send: Record<string, number>;
}

const NONE: ReviewNote[] = [];
const k = (key: ReviewKey) => String(key);
let seq = 0;

export const useReview = create<State>(() => ({ notes: {}, draft: {}, send: {} }));

/** The key notes for a pane's chat live under. */
export function reviewKey(chatId: number | null | undefined, ended?: { provider: string; sessionId: string } | null): ReviewKey | null {
  if (chatId != null) return chatId;
  return ended ? `ended:${ended.provider}:${ended.sessionId}` : null;
}

export const useReviewNotes = (key: ReviewKey | null) => useReview((s) => (key === null ? NONE : (s.notes[k(key)] ?? NONE)));
export const useReviewDraft = (key: ReviewKey | null) => useReview((s) => (key === null ? null : (s.draft[k(key)] ?? null)));
export const reviewNotesOf = (key: ReviewKey): ReviewNote[] => useReview.getState().notes[k(key)] ?? NONE;

export function saveNote(key: ReviewKey, anchor: ReviewAnchor, text: string, edit: string | null = null): string | null {
  const t = text.trim();
  // Saving an emptied note removes it.
  if (!t) {
    if (edit) removeNote(key, edit);
    return null;
  }
  const id = edit ?? `rn${Date.now().toString(36)}${(++seq).toString(36)}`;
  useReview.setState((s) => {
    const cur = s.notes[k(key)] ?? [];
    const next = edit && cur.some((n) => n.id === edit) ? cur.map((n) => (n.id === edit ? { ...n, text: t } : n)) : [...cur, { ...anchor, id, text: t, at: Date.now() }];
    return { notes: { ...s.notes, [k(key)]: next } };
  });
  return id;
}

export function removeNote(key: ReviewKey, id: string) {
  useReview.setState((s) => ({ notes: { ...s.notes, [k(key)]: (s.notes[k(key)] ?? []).filter((n) => n.id !== id) } }));
}

/** Clears the chat's notes (only `ids` when given: the ones that went with a message, not any written meanwhile). */
export function clearNotes(key: ReviewKey, ids?: string[]) {
  const drop = ids ? new Set(ids) : null;
  useReview.setState((s) => ({ notes: { ...s.notes, [k(key)]: drop ? (s.notes[k(key)] ?? []).filter((n) => !drop.has(n.id)) : [] } }));
}

export function openDraft(key: ReviewKey, anchor: ReviewAnchor, edit: string | null = null) {
  useReview.setState((s) => ({ draft: { ...s.draft, [k(key)]: { anchor, edit } } }));
}

export function closeDraft(key: ReviewKey) {
  useReview.setState((s) => ({ draft: { ...s.draft, [k(key)]: null } }));
}

/** ⌘↵ in a note field: asks the chat's composer to send. */
export function requestSend(key: ReviewKey) {
  useReview.setState((s) => ({ send: { ...s.send, [k(key)]: (s.send[k(key)] ?? 0) + 1 } }));
}

/** A composer answers `requestSend` for its key. */
export function useReviewSend(key: ReviewKey | null, send: () => void) {
  const n = useReview((s) => (key === null ? 0 : (s.send[k(key)] ?? 0)));
  const seen = useRef(n);
  const fn = useRef(send);
  fn.current = send;
  useEffect(() => {
    if (n === seen.current) return;
    seen.current = n;
    fn.current();
  }, [n]);
}
