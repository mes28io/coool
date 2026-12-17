// Rewind (APP_SPEC "Checkpoints and rewind"): the confirmation that says what a rewind to before a turn does, and
// the fold that stands in the timeline for the turns a rewind took out (readable, greyed).

import { AnimatePresence, motion } from "motion/react";
import { sheetRef } from "../lib/overlays";
import { useEffect, useState } from "react";
import { promptText, type ChatItem } from "../lib/chat";
import { clockTime } from "../lib/format";
import { applyRewind, closeRewind, undoRewind, useRewind } from "../lib/rewind";
import { fileWord, planLines, type RewindFile, type RewoundNotice, rewindNote, UNDO_TITLE, undoable } from "../lib/rewindRules";
import { IAlert, IBack, IChevron } from "./icons";
import { Button, cx } from "./primitives";

/** The confirmation for chat `chatId` (each pane draws its own; only the asked one shows). */
export function RewindSheet({ chatId }: { chatId: number }) {
  const ask = useRewind((s) => (s.ask?.chatId === chatId ? s.ask : null));
  useEffect(() => {
    if (!ask) return;
    const k = (e: KeyboardEvent) => e.key === "Escape" && closeRewind();
    window.addEventListener("keydown", k);
    return () => window.removeEventListener("keydown", k);
  }, [ask]);
  return (
    <AnimatePresence>
      {ask && (
        <motion.div key="rewind" ref={sheetRef} className="fixed inset-0 z-50 flex items-start justify-center pt-[12vh]" initial={{ opacity: 0 }} animate={{ opacity: 1 }} exit={{ opacity: 0, transition: { duration: 0.14 } }} transition={{ duration: 0.18 }} data-rewind-sheet>
          <div className="absolute inset-0 bg-[var(--backdrop)] backdrop-blur-[2px]" onMouseDown={() => !ask.busy && closeRewind()} />
          <motion.div
            initial={{ opacity: 0, y: 12, scale: 0.985 }}
            animate={{ opacity: 1, y: 0, scale: 1 }}
            exit={{ opacity: 0, y: 8, scale: 0.99, transition: { duration: 0.14 } }}
            transition={{ type: "spring", stiffness: 460, damping: 36 }}
            className="relative w-[540px] max-w-[calc(100vw-32px)] overflow-hidden rounded-[18px] border border-line bg-raised shadow-pop"
          >
            <Body ask={ask} />
          </motion.div>
        </motion.div>
      )}
    </AnimatePresence>
  );
}

// `ask` comes from the sheet so the exit animation, which runs after the store let go of it, still has it.
function Body({ ask }: { ask: NonNullable<ReturnType<typeof useRewind.getState>["ask"]> }) {
  const p = ask.plan;
  const l = p ? planLines(p) : null;
  const moving = p?.files.filter((f) => f.action !== "leave") ?? [];
  const kept = p?.files.filter((f) => f.action === "leave") ?? [];
  const canFull = !!p && !p.conversation_blocked && !p.files_blocked;
  const canFiles = !!p && !p.files_blocked && moving.length > 0;
  return (
    <div>
      <div className="px-4 pb-3 pt-4">
        <div className="flex items-center gap-2 text-title font-semibold tracking-[-0.01em]">
          <IBack size={15} className="text-dim" />
          {p ? `Rewind to before turn ${p.turn}?` : "Rewind to here?"}
        </div>
        <div className="mt-1.5 line-clamp-2 rounded-[10px] bg-[color-mix(in_oklab,var(--dim)_8%,transparent)] px-2.5 py-1.5 text-small text-dim" title={ask.text}>
          {ask.text}
        </div>
        {!p && !ask.error && <div className="mt-3 text-base text-faint">Looking at the checkpoints…</div>}
        {l && (
          <div className="mt-3 flex flex-col gap-1.5 text-base">
            <div className="text-fg">{l.leave}</div>
            <div className={p!.files_blocked ? "text-err-text" : "text-fg"}>{l.files}</div>
            {moving.length > 0 && <FileList files={moving} />}
            {l.outside && (
              <div className="flex items-start gap-1.5 rounded-[10px] border border-[color-mix(in_oklab,var(--status-needs)_30%,var(--border))] px-2.5 py-1.5 text-small text-fg" data-rewind-outside>
                <IAlert size={13} className="mt-[2px] shrink-0 text-[var(--status-needs)]" />
                {l.outside}
              </div>
            )}
            {l.held && (
              <div className="rounded-[10px] bg-[color-mix(in_oklab,var(--dim)_8%,transparent)] px-2.5 py-1.5 text-small text-dim" data-rewind-held>
                {l.held}
              </div>
            )}
            {l.kept && <Kept files={kept} line={l.kept} />}
            {p!.conversation_blocked && (
              <div className="rounded-[10px] bg-[color-mix(in_oklab,var(--dim)_8%,transparent)] px-2.5 py-1.5 text-small text-dim" data-rewind-blocked>
                {p!.conversation_blocked} The agent can't forget the later turns here: you can restore the files only, and it will still remember them.
              </div>
            )}
          </div>
        )}
        {ask.error && <div className="mt-3 text-small text-err-text">{ask.error}</div>}
      </div>
      <div className="flex items-center gap-2 border-t border-hairline bg-panel/60 px-4 py-3">
        <span className="min-w-0 flex-1 text-micro text-faint">The files as they are now are kept first. Undo rewind puts back the files this changes, unless you change them again; it doesn't bring back turns the agent forgot.</span>
        <Button variant="ghost" onClick={closeRewind} disabled={ask.busy}>
          Cancel
        </Button>
        <Button variant="outline" onClick={() => void applyRewind(true)} disabled={!canFiles || ask.busy} title="Only the files go back; the agent still remembers the later turns (coool tells it the files were restored)." data-rewind-files-only>
          Restore files only
        </Button>
        <Button variant="danger" onClick={() => void applyRewind(false)} disabled={!canFull || ask.busy} data-rewind-confirm>
          {ask.busy ? "Rewinding…" : "Rewind"}
        </Button>
      </div>
    </div>
  );
}

function FileList({ files }: { files: RewindFile[] }) {
  const shown = files.slice(0, 8);
  return (
    <div className="scroll max-h-[180px] overflow-y-auto rounded-[10px] border border-hairline py-1">
      {shown.map((f) => (
        <div key={f.git_path} className="flex h-[24px] items-center gap-2 px-2.5 text-small" data-rewind-file={f.action}>
          <span className={cx("min-w-0 flex-1 truncate font-mono text-mono-small", f.action === "delete" ? "text-dim line-through decoration-faint" : "text-fg")} title={f.rel}>
            {f.rel}
          </span>
          {f.outside && <span className="shrink-0 rounded-[5px] bg-[color-mix(in_oklab,var(--status-needs)_14%,transparent)] px-1.5 text-micro text-fg">changed outside</span>}
          {fileWord(f) ? (
            <span className="shrink-0 text-micro text-faint">{fileWord(f)}</span>
          ) : (
            <span className="shrink-0 font-mono text-mono-small tnum">
              <span className="text-done-text">+{f.added}</span> <span className="text-err-text">−{f.removed}</span>
            </span>
          )}
        </div>
      ))}
      {files.length > shown.length && <div className="px-2.5 pt-0.5 text-micro text-faint">and {files.length - shown.length} more</div>}
    </div>
  );
}

function Kept({ files, line }: { files: RewindFile[]; line: string }) {
  const [open, setOpen] = useState(false);
  return (
    <div className="text-small text-dim">
      <button type="button" className="flex items-center gap-1 hover:text-fg" onClick={() => setOpen(!open)}>
        <IChevron size={11} className={cx("transition-transform duration-200", open && "rotate-90")} />
        {line}
      </button>
      {open && (
        <ul className="mt-1 flex flex-col gap-0.5 pl-4">
          {files.map((f) => (
            <li key={f.git_path} className="truncate">
              <span className="font-mono text-mono-small text-fg">{f.rel}</span>: {f.why}
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

/** The turns a rewind took out, folded into one row; unfolded, they read greyed. */
export function RewoundFold({ item, chatId }: { item: RewoundNotice; chatId: number }) {
  const [open, setOpen] = useState(false);
  // Only the latest rewind not undone yet, while its files can still come back.
  const canUndo = useRewind((s) => undoable(s.states[chatId]?.rewinds ?? [])?.from === item.ts);
  const note = useRewind((s) => {
    const r = s.states[chatId]?.rewinds.find((x) => x.from === item.ts && !x.files_only);
    return r ? rewindNote(r) : null;
  });
  return (
    <div className="rounded-[12px] border border-dashed border-line" data-rewound={item.turns}>
      <div className="flex h-[34px] items-center gap-2 pl-3 pr-2 text-small text-dim">
        <IBack size={13} className="shrink-0" />
        <span className="font-medium text-fg">{item.text}</span>
        <span className="text-faint">· {clockTime(item.at)}</span>
        <span className="flex-1" />
        {canUndo && (
          <button type="button" className="rounded-[6px] px-1.5 py-0.5 hover:bg-hover hover:text-fg" title={`${UNDO_TITLE} The conversation stays rewound.`} onClick={() => void undoRewind(chatId)} data-rewind-undo>
            Undo rewind
          </button>
        )}
        <button type="button" className="flex items-center gap-1 rounded-[6px] px-1.5 py-0.5 hover:bg-hover hover:text-fg" onClick={() => setOpen(!open)} aria-expanded={open}>
          {open ? "Hide" : "Show"}
          <IChevron size={11} className={cx("transition-transform duration-200", open && "rotate-90")} />
        </button>
      </div>
      {note && (
        <div className="border-t border-dashed border-line px-3 py-1.5 text-small text-dim" data-rewind-note>
          {note}
        </div>
      )}
      {open && (
        <div className="flex flex-col gap-2 border-t border-dashed border-line px-3 py-2.5 opacity-60">
          {item.rewound.map((it) => (
            <Ghost key={it.key} it={it} />
          ))}
        </div>
      )}
    </div>
  );
}

function Ghost({ it }: { it: ChatItem }) {
  if (it.kind === "prompt")
    return (
      <div className="flex justify-end">
        <div className="max-w-[86%] whitespace-pre-wrap break-words rounded-[14px] rounded-br-[5px] border border-hairline px-3 py-2 text-base text-dim">{promptText(it.text)}</div>
      </div>
    );
  if (it.kind === "text") return <div className="whitespace-pre-wrap break-words text-base text-dim">{it.text.length > 1200 ? it.text.slice(0, 1199) + "…" : it.text}</div>;
  if (it.kind === "tool" && !it.parent) return <div className="truncate font-mono text-mono-small text-faint">· {it.name} {it.summary}</div>;
  return null;
}
