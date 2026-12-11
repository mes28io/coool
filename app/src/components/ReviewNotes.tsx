// Review notes on diff lines (APP_SPEC "Changes" > Review notes): the gutter's "+", the note field and the saved note
// drawn under their lines (DiffView.tsx places them), and the chips in the chat's composer (ChatComposer.tsx, and the
// ended-chat composer in SessionView). The notes live in lib/reviewNotes.ts; their text in lib/reviewRules.ts.

import { AnimatePresence, motion } from "motion/react";
import { useLayoutEffect, useMemo, useRef, useState } from "react";
import { closeDraft, clearNotes, removeNote, requestSend, saveNote, openDraft, useReviewNotes, type ReviewDraft, type ReviewKey } from "../lib/reviewNotes";
import { anchorOf, firstWords, formatReviewNotes, noteLabel, sortNotes, type ReviewAnchor, type ReviewNote } from "../lib/reviewRules";
import type { FileChange } from "../lib/changesRules";
import { IClose, IPencil, IPlus } from "./icons";
import { Button, cx, ease, Kbd } from "./primitives";

/** Selected lines: a light wash over the line's own colour (added, removed or none), and a bar at their left edge. */
const WASH = "color-mix(in oklab, var(--text) 10%, transparent)";
export const SEL_BG: React.CSSProperties = { backgroundImage: `linear-gradient(${WASH}, ${WASH})`, boxShadow: "inset 2px 0 0 var(--text)" };

/** The "+" in a diff line's gutter, shown while the line is hovered. Press and drag for several lines. */
export function GutterPlus({ onDown }: { onDown: () => void }) {
  return (
    <button
      type="button"
      tabIndex={-1}
      aria-label="Add a review note on this line (drag for several)"
      onMouseDown={(e) => {
        if (e.button !== 0) return;
        e.preventDefault();
        e.stopPropagation();
        onDown();
      }}
      className="absolute left-[2px] top-[2px] z-[1] flex size-[15px] items-center justify-center rounded-[4px] bg-fg text-bg opacity-0 shadow-card transition-opacity duration-100 group-hover/ln:opacity-100 [.reduce-motion_&]:transition-none"
      data-review-plus
    >
      <IPlus size={10} strokeWidth={2.4} />
    </button>
  );
}

const sideText = (a: ReviewAnchor) => (a.side === "old" ? "old lines" : a.quote.some((l) => l.k === "-") ? "new lines, with removed" : "");

/** The open note field, under its lines: ↵ saves, ⇧↵ new line, Esc cancels, ⌘↵ saves and sends every note with the composer's text. */
export function NoteField({ k, draft }: { k: ReviewKey; draft: ReviewDraft }) {
  const notes = useReviewNotes(k);
  const [text, setText] = useState(() => (draft.edit ? (notes.find((n) => n.id === draft.edit)?.text ?? "") : ""));
  const ta = useRef<HTMLTextAreaElement>(null);
  useLayoutEffect(() => {
    const el = ta.current;
    if (!el) return;
    el.focus({ preventScroll: true });
    el.setSelectionRange(el.value.length, el.value.length);
    el.scrollIntoView({ block: "nearest" });
  }, []);
  const save = (send = false) => {
    saveNote(k, draft.anchor, text, draft.edit);
    closeDraft(k);
    if (send) requestSend(k);
  };
  const side = sideText(draft.anchor);
  return (
    <div className="mx-2 my-1.5 rounded-[10px] border border-[color-mix(in_oklab,var(--dim)_45%,var(--border))] bg-raised px-2.5 pb-2 pt-1.5 font-sans leading-[18px] shadow-card" data-review-field={draft.edit ?? "new"} onMouseDown={(e) => e.stopPropagation()}>
      <div className="flex items-center gap-1.5 text-small text-faint">
        <span className="truncate font-mono text-mono-small">{noteLabel(draft.anchor)}</span>
        {side && <span className="shrink-0">· {side}</span>}
      </div>
      <textarea
        ref={ta}
        rows={2}
        value={text}
        onChange={(e) => setText(e.target.value)}
        placeholder="Note for the agent on these lines"
        onKeyDown={(e) => {
          if (e.nativeEvent.isComposing) return;
          if (e.key === "Escape") {
            e.preventDefault();
            e.stopPropagation();
            closeDraft(k);
          } else if (e.key === "Enter" && !e.shiftKey) {
            e.preventDefault();
            e.stopPropagation();
            save(e.metaKey || e.ctrlKey);
          }
        }}
        className="selectable mt-1 block max-h-[160px] min-h-[38px] w-full resize-none bg-transparent text-base text-fg outline-none placeholder:text-faint [field-sizing:content]"
        data-review-input
      />
      <div className="mt-1.5 flex items-center gap-1">
        <span className="flex min-w-0 flex-1 items-center gap-1 truncate text-small text-faint">
          <Kbd className="h-[18px]">↵</Kbd> save <Kbd className="ml-1.5 h-[18px]">⌘↵</Kbd> save and send <Kbd className="ml-1.5 h-[18px]">esc</Kbd>
        </span>
        <Button variant="ghost" className="h-[26px] px-2 text-small" onClick={() => closeDraft(k)}>
          Cancel
        </Button>
        <Button variant="primary" className="h-[26px] px-2.5 text-small" onClick={() => save()} disabled={!text.trim() && !draft.edit} data-review-save>
          {draft.edit && !text.trim() ? "Remove" : "Save"}
        </Button>
      </div>
    </div>
  );
}

/** A saved note under its lines: its text (click to edit), Edit and Remove on hover. */
export function NoteCard({ k, note }: { k: ReviewKey; note: ReviewNote }) {
  const edit = () => openDraft(k, note, note.id);
  const side = sideText(note);
  return (
    <div className="group/note mx-2 my-1.5 rounded-[10px] border border-line bg-raised px-2.5 pb-2 pt-1.5 font-sans leading-[18px] shadow-card" data-review-note={note.id}>
      <div className="flex h-[20px] items-center gap-1.5 text-small text-faint">
        <span className="truncate font-mono text-mono-small">{noteLabel(note)}</span>
        {side && <span className="shrink-0">· {side}</span>}
        <span className="ml-auto flex shrink-0 items-center gap-0.5 opacity-0 transition-opacity duration-100 focus-within:opacity-100 group-hover/note:opacity-100 [.reduce-motion_&]:transition-none">
          <button type="button" onClick={edit} className="flex size-[20px] items-center justify-center rounded-[5px] text-dim hover:bg-hover hover:text-fg" aria-label="Edit note" title="Edit" data-review-edit>
            <IPencil size={12} />
          </button>
          <button type="button" onClick={() => removeNote(k, note.id)} className="flex size-[20px] items-center justify-center rounded-[5px] text-dim hover:bg-hover hover:text-err-text" aria-label="Remove note" title="Remove" data-review-remove>
            <IClose size={11} />
          </button>
        </span>
      </div>
      <div className="selectable cursor-text whitespace-pre-wrap break-words text-base text-fg" onClick={() => !window.getSelection()?.toString() && edit()}>
        {note.text}
      </div>
    </div>
  );
}

/**
 * `c` in the Changes panel: a note on the lines selected with the mouse in one hunk, or else on the changed lines of
 * the hunk the keyboard is on (j / k). Null when neither.
 */
export function anchorFromKeys(root: HTMLElement, files: Pick<FileChange, "rel" | "hunks">[], focus: { f: number; h: number } | null): ReviewAnchor | null {
  const s = window.getSelection();
  if (s && !s.isCollapsed && s.anchorNode && root.contains(s.anchorNode)) {
    const el = (n: Node | null) => (n instanceof Element ? n : (n?.parentElement ?? null));
    const a = el(s.anchorNode)?.closest("[data-line-index]");
    const b = el(s.focusNode)?.closest("[data-line-index]");
    const ha = a?.closest("[data-hunk-index]");
    const fa = a?.closest("[data-change-file]");
    if (a && b && ha && ha === b.closest("[data-hunk-index]") && fa) {
      const f = files.find((x) => x.rel === fa.getAttribute("data-change-file"));
      const h = f?.hunks[Number(ha.getAttribute("data-hunk-index"))];
      const side = a.getAttribute("data-line-side");
      const pick = side === "-" || side === "+" ? side : null;
      if (f && h) return anchorOf(f.rel, h, Number(a.getAttribute("data-line-index")), Number(b.getAttribute("data-line-index")), pick);
    }
  }
  if (!focus || focus.h < 0) return null;
  const f = files[focus.f];
  const h = f?.hunks[focus.h];
  if (!f || !h) return null;
  const changed = h.lines.flatMap((l, i) => (l.k === " " ? [] : [i]));
  return changed.length ? anchorOf(f.rel, h, changed[0], changed[changed.length - 1]) : null;
}

/**
 * Above a composer: "3 review notes" (opens the list: file:lines and the first words, each removable), Clear, and
 * with nothing typed "Send notes". The text that would be sent is on `data-review-text` (self-tests read it).
 */
export function ReviewChips({ k, empty, canSend, onSend }: { k: ReviewKey; empty: boolean; canSend: boolean; onSend: () => void }) {
  const notes = useReviewNotes(k);
  const sorted = useMemo(() => sortNotes(notes), [notes]);
  const text = useMemo(() => formatReviewNotes(notes), [notes]);
  const [open, setOpen] = useState(false);
  const n = notes.length;
  return (
    <AnimatePresence initial={false}>
      {n > 0 && (
        <motion.div key="review" initial={{ height: 0, opacity: 0 }} animate={{ height: "auto", opacity: 1 }} exit={{ height: 0, opacity: 0 }} transition={{ duration: 0.2, ease }} className="overflow-hidden" data-review-chips={n} data-review-text={text}>
          <div className="px-3.5 pt-3">
            <div className="@container flex min-w-0 items-center gap-1.5">
              <button
                type="button"
                onClick={() => setOpen(!open)}
                aria-expanded={open}
                title="Notes on lines of the diff. They go after your next message."
                className={cx("inline-flex h-[24px] min-w-0 items-center gap-1 rounded-[8px] px-1.5 text-small text-fg transition-colors duration-150", open ? "bg-press" : "bg-[color-mix(in_oklab,var(--dim)_11%,transparent)] hover:bg-hover")}
                data-review-chip
              >
                <IPencil size={11} className="shrink-0 text-dim" />
                <span className="tnum min-w-0 truncate whitespace-nowrap">
                  {n} <span className="@max-[250px]:hidden">review </span>
                  {n === 1 ? "note" : "notes"}
                </span>
                <svg viewBox="0 0 10 10" className={cx("size-[9px] shrink-0 text-dim transition-transform duration-150 [.reduce-motion_&]:transition-none", open && "rotate-180")} aria-hidden>
                  <path d="M2 3.5 5 6.5 8 3.5" fill="none" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
                </svg>
              </button>
              {empty && (
                <button type="button" disabled={!canSend} onClick={onSend} title={canSend ? "Send the notes to the agent, without a message" : "Not now: the chat can't take a message"} className="inline-flex h-[24px] shrink-0 items-center whitespace-nowrap rounded-[8px] px-1.5 text-small font-medium text-dim hover:bg-hover hover:text-fg disabled:opacity-50 disabled:hover:bg-transparent disabled:hover:text-dim" data-review-send>
                  Send<span className="@max-[250px]:hidden">&nbsp;notes</span>
                </button>
              )}
              <span className="min-w-0 flex-1" />
              <button type="button" onClick={() => (clearNotes(k), setOpen(false))} className="inline-flex h-[24px] shrink-0 items-center rounded-[8px] px-1.5 text-small text-faint hover:bg-hover hover:text-fg" data-review-clear>
                Clear
              </button>
            </div>
            {open && (
              <div className="scroll mt-1.5 max-h-[168px] rounded-[10px] border border-hairline p-0.5" data-review-list>
                {sorted.map((x) => (
                  <div key={x.id} className="group/row flex h-[26px] items-center gap-2 rounded-[7px] pl-2 pr-0.5 text-small hover:bg-hover" data-review-row={x.id}>
                    <span className="max-w-[45%] shrink-0 truncate font-mono text-mono-small text-dim" title={noteLabel(x)}>
                      {noteLabel(x)}
                    </span>
                    <span className="min-w-0 flex-1 truncate text-fg" title={x.text}>
                      {firstWords(x.text)}
                    </span>
                    <button type="button" onClick={() => removeNote(k, x.id)} aria-label="Remove note" title="Remove" className="flex size-[20px] shrink-0 items-center justify-center rounded-[5px] text-faint opacity-0 hover:text-fg focus-visible:opacity-100 group-hover/row:opacity-100">
                      <IClose size={10} />
                    </button>
                  </div>
                ))}
              </div>
            )}
          </div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}
