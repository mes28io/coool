// Comment threads over the canvas (APP_SPEC "Presence and comments"). Markers are numbered circles kept at a fixed
// screen size; a thread on a node follows it. The Comment tool turns clicks on the canvas into a composer card; a
// marker opens the thread card (messages, reply, resolve / reopen, delete). Everything is an op, so Rust owns it.

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useRef, useState } from "react";
import { create } from "zustand";
import { absOf, drawList } from "../../lib/design/doc";
import { hitsAt } from "../../lib/design/geometry";
import { lockedOrHidden, toPage } from "../../lib/design/panelRules";
import { agentTint, cardSide } from "../../lib/design/presence";
import { sendOps, setUi, type DocEntry, type PanelUi } from "../../lib/design/store";
import type { Comment } from "../../lib/design/types";
import { ago } from "../../lib/format";
import { useStore } from "../../store";
import { ICheck, IClose, IComment, ITrash } from "../icons";
import { cx } from "../primitives";
import { camOf, Pinned } from "./camPlace";

interface CommentState {
  showResolved: boolean;
  /** The thread whose card is open. */
  open: string | null;
  /** A comment being written: where it goes (node-relative x, y when `node`), and the page point it shows at. */
  draft: { node: string | null; x: number; y: number; px: number; py: number; page: string } | null;
  draftText: string;
}
export const useCommentUi = create<CommentState>(() => ({ showResolved: false, open: null, draft: null, draftText: "" }));
const patch = (p: Partial<CommentState>) => useCommentUi.setState(p);

const col = (tint: number) => `var(${["--design-agent-claude", "--design-agent-codex", "--design-agent-opencode"][tint % 3]})`;
const initial = (by: string) => (by.trim()[0] ?? "?").toUpperCase();

const ringFocus = "outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]";

export function CommentsLayer({ cwd, entry, ui, panelKey, camKey, page }: { cwd: string; entry: DocEntry; ui: PanelUi; panelKey: string; camKey: string; page: string }) {
  const root = useRef<HTMLDivElement>(null);
  const { showResolved, open, draft } = useCommentUi();
  const doc = entry.doc;
  const all = doc.comments ?? [];
  const here = all.filter((c) => c.page === page);
  const resolved = here.filter((c) => c.resolved).length;
  const shown = here.filter((c) => showResolved || !c.resolved || c.id === open);
  const tool = ui.tool === "comment";
  const latest = useRef({ doc, page, camKey });
  latest.current = { doc, page, camKey };

  // The Comment tool: a press on the canvas places a composer. Caught on the stage in the capture phase so the canvas
  // never sees it (wheel and pinch still reach the canvas to pan and zoom).
  useEffect(() => {
    if (!tool) return;
    const stage = root.current?.closest("[data-design-stage]");
    if (!stage) return;
    const down = (e: Event) => {
      const pe = e as PointerEvent;
      const t = pe.target as HTMLElement | null;
      const canvas = t?.closest?.("[data-design-canvas]") as HTMLElement | null;
      if (!canvas || pe.button !== 0) return;
      pe.preventDefault();
      pe.stopPropagation();
      const r = canvas.getBoundingClientRect();
      const { doc: d, page: pg, camKey: ck } = latest.current;
      const [px, py] = toPage(camOf(ck), pe.clientX - r.left, pe.clientY - r.top);
      const hit = hitsAt(drawList(d, pg), px, py).find((id) => !lockedOrHidden(d, id)) ?? null;
      const o = hit ? absOf(d, hit) : { x: 0, y: 0 };
      patch({ open: null, draft: { node: hit, x: px - o.x, y: py - o.y, px, py, page: pg } });
    };
    stage.addEventListener("pointerdown", down, true);
    return () => stage.removeEventListener("pointerdown", down, true);
  }, [tool]);

  // Leaving the tool, the page or the file puts the composer away; a click elsewhere closes the open card.
  useEffect(() => {
    if (!tool && useCommentUi.getState().draft) patch({ draft: null, draftText: "" });
  }, [tool]);
  useEffect(() => {
    patch({ open: null, draft: null });
  }, [page, entry.rel]);
  useEffect(() => {
    if (!open) return;
    const down = (e: PointerEvent) => {
      const t = e.target as HTMLElement | null;
      if (!t?.closest?.("[data-comment-card], [data-comment-marker]")) patch({ open: null });
    };
    window.addEventListener("pointerdown", down, true);
    return () => window.removeEventListener("pointerdown", down, true);
  }, [open]);
  useEffect(() => {
    if (open && !all.some((c) => c.id === open)) patch({ open: null });
  }, [all, open]);

  const onPlace = (sx: number, sy: number, el: HTMLElement) => {
    const w = root.current?.clientWidth ?? 0;
    const h = root.current?.clientHeight ?? 0;
    el.style.setProperty("--flip", cardSide(sx, w) === "left" ? "1" : "0");
    el.style.setProperty("--up", sy + 380 > h && sy > 380 ? "1" : "0");
  };

  const posOf = (c: Comment) => {
    if (c.node && doc.nodes[c.node]) {
      const o = absOf(doc, c.node);
      return { x: o.x + c.x, y: o.y + c.y };
    }
    return { x: c.x, y: c.y };
  };

  return (
    <div ref={root} className="pointer-events-none absolute inset-0 overflow-hidden" data-comments-layer>
      {tool && <style>{`[data-design-canvas][data-design-tool-active="comment"]{cursor:crosshair !important}`}</style>}
      {(tool || resolved > 0) && (
        <div className="pointer-events-auto absolute left-3 top-3 z-10 flex items-center gap-1 rounded-[10px] border border-hairline bg-panel/90 p-1 text-[12px] shadow-pop backdrop-blur" data-comments-control>
          {tool && (
            <span className="flex items-center gap-1.5 px-2 text-dim" data-comments-hint>
              <IComment size={13} /> Click the canvas to comment. Your agent sees it.
            </span>
          )}
          {resolved > 0 && (
            <button
              type="button"
              aria-pressed={showResolved}
              onClick={() => patch({ showResolved: !showResolved })}
              data-comments-show-resolved
              className={cx("inline-flex h-6 items-center gap-1.5 rounded-[7px] px-2 text-dim transition-colors duration-150 hover:bg-hover hover:text-fg active:bg-press", ringFocus, showResolved && "bg-hover text-fg")}
            >
              <ICheck size={12} /> {showResolved ? "Hide" : "Show"} resolved ({resolved})
            </button>
          )}
        </div>
      )}

      {shown.map((c) => {
        const p = posOf(c);
        const n = all.indexOf(c) + 1;
        const isOpen = open === c.id;
        return (
          <Pinned key={c.id} camKey={camKey} x={p.x} y={p.y} onPlace={onPlace} className={cx("pointer-events-none", isOpen ? "z-20" : "z-10")} data-comment-pin={c.id}>
            <Marker comment={c} n={n} open={isOpen} onClick={() => patch({ open: isOpen ? null : c.id, draft: null })} />
            <AnimatePresence>{isOpen && <ThreadCard key="card" comment={c} n={n} cwd={cwd} rel={entry.rel} />}</AnimatePresence>
          </Pinned>
        );
      })}

      {draft && draft.page === page && (
        <Pinned camKey={camKey} x={draft.px} y={draft.py} onPlace={onPlace} className="pointer-events-none z-30" data-comment-draft>
          <span className="pointer-events-none absolute -top-[24px] left-0 inline-flex size-6 items-center justify-center rounded-[12px_12px_12px_3px] bg-[var(--status-running)] text-white shadow-[0_2px_6px_rgb(0_0_0/0.3)]" aria-hidden>
            <IComment size={12} />
          </span>
          <AnimatePresence>
            <Composer key="composer" onCancel={() => patch({ draft: null, draftText: "" })} onSend={(text) => send(cwd, entry.rel, draft, text, () => { patch({ draft: null, draftText: "" }); setUi(panelKey, { tool: "move" }); })} />
          </AnimatePresence>
        </Pinned>
      )}
    </div>
  );
}

async function send(cwd: string, rel: string, d: NonNullable<CommentState["draft"]>, text: string, done: () => void) {
  const op = d.node ? { op: "comment", node: d.node, x: round(d.x), y: round(d.y), text } : { op: "comment", page: d.page, x: round(d.x), y: round(d.y), text };
  if (await sendOps(cwd, rel, [op], "Comment")) done();
}
const round = (n: number) => Math.round(n * 10) / 10;

function Marker({ comment: c, n, open, onClick }: { comment: Comment; n: number; open: boolean; onClick: () => void }) {
  const first = c.thread[0]?.by ?? "?";
  const at = agentTint(first);
  const label = `Comment ${n} by ${first}${c.resolved ? " (resolved)" : ""}: ${c.thread[0]?.text.slice(0, 60) ?? ""}`;
  return (
    <button
      type="button"
      onClick={onClick}
      aria-label={label}
      title={label}
      data-comment-marker={c.id}
      data-comment-open={open || undefined}
      data-comment-resolved={c.resolved || undefined}
      className={cx(
        "group pointer-events-auto absolute -top-[24px] left-0 inline-flex size-6 items-center justify-center rounded-[12px_12px_12px_3px] text-[11px] font-semibold text-white shadow-[0_2px_6px_rgb(0_0_0/0.28),0_0_0_1.5px_rgb(255_255_255/0.9)] transition-[transform,opacity,box-shadow] duration-150 hover:scale-110 active:scale-100",
        ringFocus,
        c.resolved && "opacity-60 hover:opacity-100",
        open && "scale-110 shadow-[0_3px_10px_rgb(0_0_0/0.35),0_0_0_2px_var(--status-running)]",
      )}
      style={{ background: c.resolved ? "var(--faint)" : at === null ? "var(--status-running)" : col(at) }}
    >
      {c.resolved ? <ICheck size={12} /> : initial(first)}
      <span className="absolute -right-1.5 -top-1.5 inline-flex h-[14px] min-w-[14px] items-center justify-center rounded-full bg-bg px-[3px] text-[9px] font-semibold leading-none text-fg shadow-[0_0_0_1px_var(--hairline)]">{n}</span>
    </button>
  );
}

const cardWrap = "pointer-events-auto absolute left-[32px] top-[-28px] w-[300px]";
const cardWrapStyle = { transform: "translate(calc(var(--flip, 0) * (-100% - 40px)), calc(var(--up, 0) * (-100% + 32px)))" } as const;
const cardInner = "overflow-hidden rounded-[14px] border border-line bg-raised shadow-pop";
const pop = {
  initial: { opacity: 0, scale: 0.97, y: 4 },
  animate: { opacity: 1, scale: 1, y: 0 },
  exit: { opacity: 0, scale: 0.98, transition: { duration: 0.12 } },
  transition: { type: "spring", stiffness: 620, damping: 40 },
} as const;

function Avatar({ by }: { by: string }) {
  const t = agentTint(by);
  return (
    <span className="inline-flex size-5 shrink-0 items-center justify-center rounded-full text-[10px] font-semibold text-white" style={{ background: t === null ? "var(--faint)" : col(t) }} aria-hidden>
      {initial(by)}
    </span>
  );
}

function ThreadCard({ comment: c, n, cwd, rel }: { comment: Comment; n: number; cwd: string; rel: string }) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [sure, setSure] = useState(false);
  const list = useRef<HTMLDivElement>(null);
  useEffect(() => {
    list.current?.scrollTo({ top: list.current.scrollHeight });
  }, [c.thread.length]);
  useEffect(() => {
    if (!sure) return;
    const t = setTimeout(() => setSure(false), 3000);
    return () => clearTimeout(t);
  }, [sure]);

  const reply = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setBusy(true);
    const ok = await sendOps(cwd, rel, [{ op: "comment", reply: c.id, text: t }], "Reply");
    setBusy(false);
    if (ok) setText("");
  };
  const resolve = async () => {
    const next = !c.resolved;
    const ok = await sendOps(cwd, rel, [{ op: "comment", id: c.id, resolve: next }], next ? "Resolve comment" : "Reopen comment");
    if (ok && next) {
      patch({ open: null });
      useStore.getState().toast(`Thread ${n} resolved. Show resolved brings it back.`, "info");
    }
  };
  const del = async () => {
    if (!sure) return setSure(true);
    if (await sendOps(cwd, rel, [{ op: "comment", id: c.id, delete: true }], "Delete comment")) patch({ open: null });
  };
  const small = cx("inline-flex h-6 items-center gap-1 rounded-[7px] px-1.5 text-[11.5px] font-medium text-dim transition-colors duration-150 hover:bg-hover hover:text-fg active:bg-press", ringFocus);

  return (
    <div className={cardWrap} style={cardWrapStyle}>
      <motion.div {...pop} style={{ transformOrigin: "top left" }} className={cardInner} data-comment-card={c.id} role="dialog" aria-label={`Comment thread ${n}`}>
        <div className="flex h-9 items-center gap-1 border-b border-hairline px-2.5">
          <span className="text-[12px] font-semibold text-fg">Thread {n}</span>
          {c.resolved && <span className="rounded-full bg-hover px-1.5 py-px text-[10.5px] text-dim">Resolved</span>}
          <span className="flex-1" />
          <button type="button" onClick={resolve} className={small} data-comment-resolve>
            <ICheck size={12} /> {c.resolved ? "Reopen" : "Resolve"}
          </button>
          <button type="button" onClick={del} className={cx(small, sure && "text-[var(--status-needs-text)]")} data-comment-delete title="Delete this thread">
            <ITrash size={12} /> {sure ? "Delete thread?" : ""}
          </button>
          <button type="button" onClick={() => patch({ open: null })} className={cx(small, "px-1")} aria-label="Close thread" title="Close">
            <IClose size={11} />
          </button>
        </div>
        <div ref={list} className="selectable flex max-h-[240px] flex-col gap-3 overflow-y-auto px-3 py-2.5" data-comment-messages>
          {c.thread.map((m, i) => (
            <div key={i} className="flex gap-2" data-comment-message>
              <Avatar by={m.by} />
              <div className="min-w-0 flex-1">
                <div className="flex items-baseline gap-1.5">
                  <span className="text-[12px] font-semibold text-fg">{m.by}</span>
                  <span className="text-[11px] text-faint">{ago(m.at * 1000)}</span>
                </div>
                <div className="whitespace-pre-wrap break-words text-[13px] leading-snug text-fg">{m.text}</div>
              </div>
            </div>
          ))}
        </div>
        <div className="border-t border-hairline p-2">
          <textarea
            value={text}
            onChange={(e) => setText(e.target.value)}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void reply();
              } else if (e.key === "Escape") patch({ open: null });
            }}
            rows={1}
            placeholder="Reply…"
            aria-label="Reply to this thread"
            data-comment-reply
            className="block max-h-[110px] min-h-[30px] w-full resize-none rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2.5 py-[6px] text-[13px] leading-snug text-fg outline-none ring-1 ring-inset ring-transparent placeholder:text-faint focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
            style={{ fieldSizing: "content" } as React.CSSProperties}
          />
          <div className="mt-1 flex items-center justify-between px-0.5 text-[10.5px] text-faint">
            <span>Enter to send, Shift+Enter for a new line</span>
            {busy && <span>Sending…</span>}
          </div>
        </div>
      </motion.div>
    </div>
  );
}

function Composer({ onSend, onCancel }: { onSend: (text: string) => Promise<void> | void; onCancel: () => void }) {
  const text = useCommentUi((s) => s.draftText);
  const [busy, setBusy] = useState(false);
  const ref = useRef<HTMLTextAreaElement>(null);
  useEffect(() => ref.current?.focus({ preventScroll: true }), []);
  const go = async () => {
    const t = text.trim();
    if (!t || busy) return;
    setBusy(true);
    await onSend(t);
    setBusy(false);
  };
  return (
    <div className={cardWrap} style={cardWrapStyle}>
      <motion.div {...pop} style={{ transformOrigin: "top left" }} className={cardInner} data-comment-card="new" role="dialog" aria-label="New comment">
        <div className="p-2">
          <textarea
            ref={ref}
            value={text}
            onChange={(e) => patch({ draftText: e.target.value })}
            onKeyDown={(e) => {
              e.stopPropagation();
              if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                e.preventDefault();
                void go();
              } else if (e.key === "Escape") onCancel();
            }}
            rows={2}
            placeholder="Add a comment…"
            aria-label="New comment"
            data-comment-reply
            className="block max-h-[140px] min-h-[52px] w-full resize-none rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2.5 py-[7px] text-[13px] leading-snug text-fg outline-none ring-1 ring-inset ring-transparent placeholder:text-faint focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)]"
          />
          <div className="mt-1.5 flex items-center justify-between gap-2 px-0.5">
            <span className="text-[10.5px] leading-snug text-faint">Enter to send. Your agent reads comments and can reply.</span>
            <span className="flex shrink-0 items-center gap-1">
              <button type="button" onClick={onCancel} className={cx("inline-flex h-6 items-center rounded-[7px] px-2 text-[11.5px] font-medium text-dim hover:bg-hover hover:text-fg active:bg-press", ringFocus)}>
                Cancel
              </button>
              <button type="button" disabled={!text.trim() || busy} onClick={() => void go()} data-comment-send className={cx("inline-flex h-6 items-center rounded-[7px] bg-fg px-2.5 text-[11.5px] font-medium text-bg transition-opacity duration-150 hover:opacity-85 active:scale-[0.98] disabled:opacity-40", ringFocus)}>
                {busy ? "Sending…" : "Send comment"}
              </button>
            </span>
          </div>
        </div>
      </motion.div>
    </div>
  );
}
