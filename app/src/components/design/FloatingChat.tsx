// The floating chat (APP_SPEC "Design mode" > Modes): a small card over the canvas that talks to the SAME chat as the
// focused pane, through the composer's own send path. It shows the agent's state and last reply, takes a line of text
// (Enter sends), takes pasted, dropped and picked files like the composer (lib/attach.ts), attaches the selection (details and a
// snapshot picture) and pins as a preamble, and answers approvals and questions
// with the chat's own cards. Drag it by the grip; collapse it to a pill.

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { chatCall } from "../../lib/actions";
import { draftOf, restoreDraft } from "../../lib/drafts";
import { useDraftSync } from "../../lib/useDraftSync";
import { addFiles, htmlDrop, pickFiles, readyAttachments, useAttach, useDrafts, type Draft } from "../../lib/attach";
import { api } from "../../lib/backend";
import { pendingPermission, pendingQuestion, useChatShell, type Chat, type ChatItem } from "../../lib/chat";
import { attachmentCount, fileChip, layerChip, pinChip, snapshotName, snapshotTarget, stripPreamble, withDesignContext, type CtxNode } from "../../lib/design/chatContext";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import { clampFloat, defaultFloat, type Size } from "../../lib/design/modeRules";
import { useDesignShell } from "../../lib/design/shell";
import type { Doc, Pin } from "../../lib/design/types";
type Box = { x: number; y: number; w: number; h: number };
import { PROVIDER_SHORT } from "../../lib/providers";
import { steer } from "../../lib/steer";
import { toolRow } from "../../lib/toolNames";
import { Approval, QuestionCard } from "../Chat";
import { IArrowUp, IChevron, IClip, IClose, ICode, IImage, IStop } from "../icons";
import { Markdown } from "../Markdown";
import { cx, ease, StatusDot, type UiStatus } from "../primitives";

const W = 320;

/** What the agent is doing, in words: its running step, else thinking. */
function stepText(c: Chat): string {
  for (let i = c.items.length - 1; i >= 0; i--) {
    const it = c.items[i];
    if (it.kind === "tool" && it.endTs === null && !it.stopped) {
      const r = toolRow({ name: it.name, input: it.input, summary: it.summary, ok: null });
      return `${r.label}${r.detail ? ` ${r.detail}` : ""}`.trim();
    }
    if (it.kind === "prompt" || it.kind === "turn") break;
  }
  return "Thinking…";
}

interface Turn {
  key: string;
  who: "you" | "agent";
  text: string;
  streaming: boolean;
}
/** The last few turns: your prompts and the agent's replies (its consecutive text pieces joined). */
function turnsOf(items: ChatItem[], max = 6): Turn[] {
  const out: Turn[] = [];
  for (const it of items) {
    if (it.kind === "prompt" && !it.byCoool) out.push({ key: it.key, who: "you", text: stripPreamble(it.text), streaming: false });
    else if (it.kind === "text" && it.parent === null) {
      const last = out[out.length - 1];
      if (last?.who === "agent") {
        last.text += `\n\n${it.text}`;
        last.streaming = it.streaming;
      } else out.push({ key: it.key, who: "agent", text: it.text, streaming: it.streaming });
    }
  }
  return out.slice(-max);
}

export function FloatingChat({ chatId, rel, doc, page, selection, pins, onOpenCode, avoid }: { chatId: number; rel: string | null; doc: Doc | null; page: string; selection: string[]; pins: Pin[]; onOpenCode: () => void; avoid?: Box | null }) {
  const chat = useChatShell(chatId);
  const shell = useDesignShell();
  const wrap = useRef<HTMLDivElement>(null);
  const card = useRef<HTMLDivElement>(null);
  const field = useRef<HTMLTextAreaElement>(null);
  const [canvas, setCanvas] = useState<Size>({ w: 0, h: 0 });
  const [cardSize, setCardSize] = useState<Size>({ w: W, h: 120 });
  const [text, setText] = useState(() => draftOf(chatId));
  useDraftSync(chatId, text, setText, field);
  const [more, setMore] = useState(false);
  // Chips removed for the next message only.
  const [skip, setSkip] = useState({ selection: false, pins: false });
  const [drag, setDrag] = useState<{ x: number; y: number } | null>(null);
  const drafts = useDrafts(chatId);
  const over = useAttach((s) => s.over?.chat === chatId);
  // The selection the snapshot chip was removed for (a new selection brings the chip back).
  const [snapOff, setSnapOff] = useState<string | null>(null);
  const [sending, setSending] = useState(false);

  useLayoutEffect(() => {
    const el = wrap.current;
    if (!el) return;
    const on = () => setCanvas({ w: el.clientWidth, h: el.clientHeight });
    on();
    const ro = new ResizeObserver(on);
    ro.observe(el);
    return () => ro.disconnect();
  }, []);
  useLayoutEffect(() => {
    const el = card.current;
    if (!el) return;
    const on = () => setCardSize({ w: el.offsetWidth, h: el.offsetHeight });
    on();
    const ro = new ResizeObserver(on);
    ro.observe(el);
    return () => ro.disconnect();
  }, [shell.chatCollapsed]);

  const collapsed = shell.chatCollapsed;
  const pos = drag ?? clampFloat(shell.chatPos ?? defaultFloat(cardSize, canvas, undefined, avoid), cardSize, canvas);

  // ---- state ----
  const name = chat ? PROVIDER_SHORT[chat.provider] : "the agent";
  const perm = pendingPermission(chat);
  const ask = pendingQuestion(chat);
  const needs = !!perm || !!ask;
  const ended = !chat || !chat.running || !!chat.openFailed;
  const working = !!chat?.running && chat.state !== "idle" && !needs;
  const status: UiStatus = ended ? "ended" : needs ? "needs" : working ? "busy" : "idle";
  const line = !chat ? "Not connected" : ended ? "This chat has ended" : needs ? "Waiting for your answer" : working ? stepText(chat) : `${name} is ready`;
  const turns = useMemo(() => (chat ? turnsOf(chat.items) : []), [chat?.items]); // eslint-disable-line react-hooks/exhaustive-deps
  const reply = [...turns].reverse().find((t) => t.who === "agent");

  // The reply's clamp: one line, "More" opens the turns.
  const body = useRef<HTMLDivElement>(null);
  const [overflows, setOverflows] = useState(false);
  useLayoutEffect(() => {
    const el = body.current;
    if (el && !more) setOverflows(el.scrollHeight > el.clientHeight + 2);
  }, [reply?.text, more, collapsed]);
  const scroller = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (more && scroller.current) scroller.current.scrollTop = scroller.current.scrollHeight;
  }, [more, turns.length, reply?.text]);

  // ---- context chips ----
  const selNodes: CtxNode[] = skip.selection || !doc ? [] : selection.filter((i) => doc.nodes[i]).map((id) => nodeCtx(doc, id));
  const selKey = selNodes.map((n) => n.id).join(",");
  const snapNode = rel && snapOff !== selKey ? snapshotTarget(selNodes) : null;
  const sendPins = skip.pins ? [] : pins;
  const firstPage = doc?.pages[0]?.id;
  const pageName = doc && page && page !== firstPage ? doc.pages.find((p) => p.id === page)?.name : null;
  const ctx = { rel, page: pageName, selection: selNodes, pins: sendPins, snapshot: !!snapNode };
  const files = drafts.filter((d) => d.state !== "error");
  const errors = drafts.filter((d) => d.state === "error");
  const nAtt = attachmentCount(drafts, !!snapNode);

  const grow = () => {
    const el = field.current;
    if (!el) return;
    el.style.height = "0px";
    el.style.height = `${Math.min(el.scrollHeight, 108)}px`;
  };
  useLayoutEffect(grow, [text, collapsed]);

  const send = async (now = false) => {
    const t = text.trim();
    const { atts, reading } = readyAttachments(chatId);
    if ((!t && !atts.length && !snapNode) || !chat || ended || needs || reading || sending) return;
    // A slash command goes to the CLI as typed; anything else carries the canvas context.
    const out = t.startsWith("/") ? t : withDesignContext(t, ctx);
    const kept = useAttach.getState().drafts[chatId] ?? [];
    const snap = t.startsWith("/") ? null : snapNode;
    setSending(true);
    setText("");
    setSkip({ selection: false, pins: false });
    setSnapOff(null);
    useAttach.getState().clear(chatId);
    const restore = () => {
      restoreDraft(chatId, t);
      for (const d of kept) useAttach.getState().put(chatId, d);
    };
    try {
      const list = [...atts];
      if (snap && doc) {
        // A picture of the selected layer, stored like any attached file; if it can't be drawn the message still goes.
        try {
          const png = await renderNodePng(doc, snap.id, 1, 2048, (src) => assetsFor(chat.cwd).load(src));
          list.push(await api().attachBytes(snapshotName(snap), png));
        } catch {
          /* no picture; the text and details still go */
        }
      }
      const run = chat.running && chat.state !== "idle" ? steer(chat, out, now, list) : chatCall(chat.id, () => api().chatSend(chat.id, out, list));
      if (!(await run)) restore();
    } finally {
      setSending(false);
    }
  };
  const interrupt = () => void chatCall(chatId, () => api().chatInterrupt(chatId));

  // ---- dragging by the grip (or the pill) ----
  const startDrag = (e: React.PointerEvent, onClick?: () => void) => {
    if (e.button !== 0) return;
    const start = { x: e.clientX, y: e.clientY, px: pos.x, py: pos.y, moved: false };
    const move = (m: PointerEvent) => {
      if (!start.moved && Math.hypot(m.clientX - start.x, m.clientY - start.y) < 4) return;
      start.moved = true;
      setDrag(clampFloat({ x: start.px + m.clientX - start.x, y: start.py + m.clientY - start.y }, { w: card.current?.offsetWidth ?? W, h: card.current?.offsetHeight ?? 0 }, { w: wrap.current?.clientWidth ?? 0, h: wrap.current?.clientHeight ?? 0 }));
    };
    const up = (m: PointerEvent) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      if (start.moved) {
        const p = clampFloat({ x: start.px + m.clientX - start.x, y: start.py + m.clientY - start.y }, { w: card.current?.offsetWidth ?? W, h: card.current?.offsetHeight ?? 0 }, { w: wrap.current?.clientWidth ?? 0, h: wrap.current?.clientHeight ?? 0 });
        shell.setChatPos(p);
        setDrag(null);
      } else onClick?.();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const ring = "outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]";
  const iconBtn = cx("inline-flex size-6 shrink-0 items-center justify-center rounded-[6px] text-dim transition-colors duration-150 hover:bg-hover hover:text-fg active:bg-press", ring);
  const nSel = selNodes.length;
  const nPins = sendPins.length;
  const place = { left: pos.x, top: pos.y };

  return (
    <div ref={wrap} className="pointer-events-none absolute inset-0 z-20 overflow-hidden" data-design-chat-layer>
      <AnimatePresence initial={false} mode="popLayout">
        {collapsed ? (
          <motion.div
            key="pill"
            ref={card}
            style={place}
            initial={{ opacity: 0, scale: 0.96 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.96, transition: { duration: 0.12 } }}
            transition={{ duration: 0.16, ease }}
            className="pointer-events-auto absolute flex h-9 cursor-grab items-center gap-2 rounded-full border border-hairline bg-raised pl-3 pr-3.5 shadow-pop active:cursor-grabbing"
            data-design-chat="pill"
            onPointerDown={(e) => startDrag(e, () => shell.setChatCollapsed(false))}
            title="Open the chat (drag to move it)"
          >
            <StatusDot status={status} size={7} />
            <span className="text-small font-medium text-fg">Ask {name}</span>
          </motion.div>
        ) : (
          <motion.div
            key="card"
            ref={card}
            style={{ ...place, width: W }}
            initial={{ opacity: 0, scale: 0.97 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.97, transition: { duration: 0.12 } }}
            transition={{ duration: 0.16, ease }}
            className="pointer-events-auto absolute flex flex-col rounded-[12px] border border-hairline bg-raised shadow-pop"
            data-design-chat="card"
            data-chat-drop={chatId}
            {...htmlDrop(chatId)}
            data-design-chat-state={status}
          >
            <div className="flex h-9 shrink-0 items-center gap-1 border-b border-hairline pl-1 pr-1.5">
              <span title="Drag to move" onPointerDown={(e) => startDrag(e)} className="flex h-6 w-5 shrink-0 cursor-grab items-center justify-center rounded-[6px] text-faint transition-colors duration-150 hover:bg-hover hover:text-dim active:cursor-grabbing" data-design-chat-grip>
                <svg width="8" height="12" viewBox="0 0 8 12" fill="currentColor" aria-hidden>
                  {[2, 6, 10].flatMap((y) => [1.5, 6.5].map((x) => <circle key={`${x}${y}`} cx={x} cy={y} r="1" />))}
                </svg>
              </span>
              <StatusDot status={status} size={7} className="ml-0.5" />
              <span className="min-w-0 flex-1 truncate pl-1 text-small text-dim" title={line} data-design-chat-status>
                {line}
              </span>
              <button type="button" title="Open this chat in Code mode" aria-label="Open in Code mode" onClick={onOpenCode} className={iconBtn} data-design-chat-code>
                <ICode size={14} />
              </button>
              <button type="button" title="Collapse the chat" aria-label="Collapse the chat" onClick={() => shell.setChatCollapsed(true)} className={iconBtn} data-design-chat-collapse>
                <IChevron size={13} className="rotate-90" />
              </button>
            </div>

            {(reply || more) && (
              <div className="relative border-b border-hairline">
                {more ? (
                  <div ref={scroller} className="scroll flex flex-col gap-2 overflow-y-auto px-3 py-2.5" style={{ maxHeight: Math.max(120, canvas.h * 0.4) }} data-design-chat-turns>
                    {turns.map((t) => (
                      <div key={t.key} className={cx("text-small leading-[1.45]", t.who === "you" ? "self-end rounded-[10px] bg-hover px-2.5 py-1 text-fg" : "text-fg/90")}>
                        {t.who === "you" ? <span className="whitespace-pre-wrap break-words">{t.text}</span> : <Markdown text={t.text} streaming={t.streaming} className="text-small" />}
                      </div>
                    ))}
                  </div>
                ) : (
                  <div ref={body} className={cx("selectable max-h-[2rem] overflow-hidden px-3 py-1.5 text-small leading-[1.45] text-fg/90", overflows && "pr-14")} style={overflows ? { maskImage: "linear-gradient(to right, #000 70%, transparent 88%)", WebkitMaskImage: "linear-gradient(to right, #000 70%, transparent 88%)" } : undefined} data-design-chat-reply>
                    {reply && <Markdown text={reply.text} streaming={reply.streaming} className="text-small" />}
                  </div>
                )}
                {(overflows || more) && (
                  <button type="button" onClick={() => setMore((v) => !v)} aria-expanded={more} className={cx("absolute right-2 top-1.5 rounded-[6px] bg-raised px-1.5 py-px text-[11px] font-medium text-dim transition-colors duration-150 hover:bg-hover hover:text-fg", ring)} data-design-chat-more>
                    {more ? "Less" : "More"}
                  </button>
                )}
              </div>
            )}

            {chat && needs && (
              <div className="scroll max-h-[260px] overflow-y-auto border-b border-hairline p-2" data-design-chat-ask>
                {perm ? <Approval item={perm} chat={chat} /> : ask ? <QuestionCard item={ask} chat={chat} /> : null}
                <button type="button" onClick={onOpenCode} className={cx("mt-1.5 rounded-[6px] px-1.5 py-0.5 text-[11.5px] text-dim transition-colors duration-150 hover:bg-hover hover:text-fg", ring)}>
                  Answer in Code mode
                </button>
              </div>
            )}

            {over && (
              <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-[12px] border border-dashed border-[var(--status-running)] bg-[color-mix(in_oklab,var(--status-running)_10%,var(--raised))] text-small font-medium text-fg" data-design-chat-veil>
                Drop to attach
              </div>
            )}

            {(nSel > 0 || nPins > 0 || skip.selection || skip.pins || files.length > 0 || errors.length > 0 || snapNode) && (
              <div className="flex flex-wrap gap-1 px-2 pt-2" data-design-chat-chips data-design-chat-attachments={nAtt}>
                {nSel > 0 && <Chip label={layerChip(nSel)} title={selNodes.map((n) => n.name || n.id).join(", ")} onRemove={() => setSkip((s) => ({ ...s, selection: true }))} />}
                {nPins > 0 && <Chip label={pinChip(nPins)} title="The pins you dropped go with the message" onRemove={() => setSkip((s) => ({ ...s, pins: true }))} />}
                {snapNode && <Chip label="Snapshot" title={`A picture of ${snapNode.name || snapNode.id} goes with the message`} snapshot icon={<IImage size={11} />} onRemove={() => setSnapOff(selKey)} />}
                {files.map((d) => (
                  <FileChip key={d.id} d={d} onRemove={() => useAttach.getState().remove(chatId, d.id)} />
                ))}
                {errors.map((d) => (
                  <span key={d.id} className="inline-flex h-[22px] items-center rounded-full bg-[color-mix(in_oklab,var(--text)_8%,transparent)] px-2 text-[11.5px] text-dim" title={d.error} data-design-chat-refused>
                    {fileChip(d.name, 14)}: {d.error}
                  </span>
                ))}
                {(skip.selection || skip.pins) && (
                  <button type="button" onClick={() => setSkip({ selection: false, pins: false })} className={cx("rounded-[6px] px-1.5 text-[11px] text-faint transition-colors duration-150 hover:bg-hover hover:text-fg", ring)}>
                    Attach again
                  </button>
                )}
              </div>
            )}

            <div className="flex items-end gap-1.5 p-2">
              <button type="button" title="Attach images or files (or paste, or drop them here)" aria-label="Attach" disabled={ended} onClick={() => void pickFiles(chatId).catch(() => {})} className={cx(iconBtn, "mb-0.5 disabled:opacity-40")} data-design-chat-attach>
                <IClip size={15} />
              </button>
              <textarea
                ref={field}
                rows={1}
                value={text}
                disabled={ended}
                placeholder={ended ? "This chat has ended: open it in Code mode" : needs ? "Answer above first" : working ? `Steer ${name}…` : `Ask ${name}…`}
                aria-label={`Message ${name}`}
                onChange={(e) => setText(e.target.value)}
                onPaste={(e) => {
                  // A pasted screenshot or file is attached, not typed.
                  const fs = [...(e.clipboardData?.files ?? [])];
                  if (!fs.length || ended) return;
                  e.preventDefault();
                  void addFiles(chatId, fs);
                }}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) {
                    e.preventDefault();
                    void send(e.metaKey || e.ctrlKey);
                  }
                }}
                data-design-chat-input
                className={cx("max-h-[108px] min-h-[28px] min-w-0 flex-1 resize-none rounded-[8px] bg-[color-mix(in_oklab,var(--text)_5.5%,transparent)] px-2.5 py-[5px] text-[12.5px] leading-[18px] text-fg outline-none ring-1 ring-inset ring-transparent transition-shadow placeholder:text-faint hover:bg-[color-mix(in_oklab,var(--text)_8%,transparent)] focus:ring-[color-mix(in_oklab,var(--status-running)_75%,transparent)] disabled:opacity-50")}
              />
              {working ? (
                <button type="button" title="Stop the turn" aria-label="Stop" onClick={interrupt} className={cx("inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] bg-[color-mix(in_oklab,var(--text)_10%,transparent)] text-fg transition-colors duration-150 hover:bg-[color-mix(in_oklab,var(--text)_16%,transparent)]", ring)} data-design-chat-stop>
                  <IStop size={13} />
                </button>
              ) : null}
              <button
                type="button"
                title="Send (↵)"
                aria-label="Send"
                disabled={(!text.trim() && !files.length && !snapNode) || ended || needs || sending}
                onClick={() => void send(false)}
                data-design-chat-send
                className={cx("inline-flex size-7 shrink-0 items-center justify-center rounded-[8px] bg-fg text-bg transition-[opacity,transform] duration-150 hover:opacity-85 active:scale-95 disabled:opacity-30 disabled:hover:opacity-30", ring)}
              >
                <IArrowUp size={14} />
              </button>
            </div>
          </motion.div>
        )}
      </AnimatePresence>
    </div>
  );
}

/** What the layer is, as the message names it: id, name, type, box, text, children. */
function nodeCtx(doc: Doc, id: string): CtxNode {
  const n = doc.nodes[id];
  const children = Object.values(doc.nodes).filter((c) => c.parent === id).length;
  return { id, name: n.name ?? "", type: n.type, x: n.x, y: n.y, w: n.w, h: n.h, text: n.type === "text" ? n.text : undefined, children };
}

const CHIP = "inline-flex h-[22px] items-center gap-1 rounded-full bg-[color-mix(in_oklab,var(--status-running)_14%,transparent)] pl-2 pr-0.5 text-[11.5px] font-medium text-fg";
const X_BTN = "inline-flex size-[18px] items-center justify-center rounded-full text-dim outline-none transition-colors duration-150 hover:bg-hover hover:text-fg focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]";

/** An attached file: its thumbnail (images) or the paper clip, its name, a remove button. */
function FileChip({ d, onRemove }: { d: Draft; onRemove: () => void }) {
  return (
    <span title={d.name} className={CHIP} data-design-chat-file={d.name} data-state={d.state}>
      {d.thumb ? <img src={d.thumb} alt="" className="size-4 rounded-[3px] object-cover" /> : <IClip size={11} />}
      {d.state === "reading" ? "Reading…" : fileChip(d.name)}
      <button type="button" aria-label={`Remove ${d.name}`} title="Remove" onClick={onRemove} className={X_BTN}>
        <IClose size={9} />
      </button>
    </span>
  );
}

function Chip({ label, title, onRemove, snapshot, icon }: { label: string; title: string; onRemove: () => void; snapshot?: boolean; icon?: React.ReactNode }) {
  return (
    <span title={title} className={CHIP} {...(snapshot ? { "data-design-chat-snapshot": "" } : {})}>
      {icon}
      {label}
      <button type="button" aria-label={`Don't attach ${label}`} title="Leave this out of the next message" onClick={onRemove} className={X_BTN}>
        <IClose size={9} />
      </button>
    </span>
  );
}
