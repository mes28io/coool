// The floating chat (APP_SPEC "Design mode" > Modes): a small card over the canvas that talks to the SAME chat as the
// focused pane, through the composer's own send path. It shows the agent's state and last reply, takes a line of text
// (Enter sends), takes pasted, dropped and picked files like the composer (lib/attach.ts), attaches the selection (details and a
// snapshot picture) and pins as a preamble, and answers approvals and questions
// with the chat's own cards. Drag it by the grip; collapse it to a pill.

import { AnimatePresence, motion } from "motion/react";
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import { chatCall } from "../../lib/actions";
import { draftOf, restoreDraft } from "../../lib/drafts";
import { onItsWay } from "../../lib/keep";
import { useDraftSync } from "../../lib/useDraftSync";
import { addFiles, htmlDrop, pickFiles, readyAttachments, useAttach, useDrafts, type Draft } from "../../lib/attach";
import { api } from "../../lib/backend";
import { pendingPermission, pendingQuestion, useChatShell, type Chat, type ChatItem } from "../../lib/chat";
import { stay } from "../../lib/switchModel";
import { attachmentCount, fileChip, layerChip, pinChip, snapshotName, snapshotTarget, stripPreamble, withDesignContext, type CtxNode } from "../../lib/design/chatContext";
import { assetsFor, renderNodePng } from "../../lib/design/render";
import { clampFloat, defaultFloat, homeFloat, type Size } from "../../lib/design/modeRules";
import { useDesignShell } from "../../lib/design/shell";
import type { Doc, Pin } from "../../lib/design/types";
type Box = { x: number; y: number; w: number; h: number };
import { PROVIDER_SHORT } from "../../lib/providers";
import { steer } from "../../lib/steer";
import { toolRow } from "../../lib/toolNames";
import { Approval, QuestionCard } from "../Chat";
import { IArrowUp, IChevron, IClip, IClose, ICode, IImage, IStop } from "../icons";
import { Markdown } from "../Markdown";
import { Shimmer } from "../Shimmer";
import { plainReply } from "../../lib/design/replyText";
import { cx, ease, ProviderMark, type UiStatus } from "../primitives";

const W = 320;
const LINE = 20;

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
  // A move to the other provider's model picked in Code mode is off here: this box has no such menu.
  useLayoutEffect(() => stay(chatId), [chatId]);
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
  // Its own spot (not dragged anywhere) stays where it is until the selection needs the room; then it moves once.
  const lastAuto = useRef<{ x: number; y: number } | null>(null);
  const auto = defaultFloat(cardSize, canvas, undefined, avoid, lastAuto.current);
  // Only once the canvas is measured: a spot worked out for no room at all (the top-left corner) would stay for good.
  if (canvas.w > 0 && canvas.h > 0) lastAuto.current = auto;
  // The collapsed pill has a stable home (bottom centre, 16 px up) and its own saved spot; both are clamped, so it is never off-screen.
  const pos = drag ?? (collapsed ? (shell.pillPos ? clampFloat(shell.pillPos, cardSize, canvas) : homeFloat(cardSize, canvas)) : clampFloat(shell.chatPos ?? auto, cardSize, canvas));
  const measured = canvas.w > 0 && canvas.h > 0;

  // A window resize pulls saved spots back inside (a spot saved in a larger window is rewritten, not just hidden).
  useEffect(() => {
    const el = card.current;
    if (!el || !(canvas.w > 0) || !(canvas.h > 0)) return;
    const size = { w: el.offsetWidth, h: el.offsetHeight };
    const saved = collapsed ? shell.pillPos : shell.chatPos;
    if (!saved) return;
    const c = clampFloat(saved, size, canvas);
    if (c.x === saved.x && c.y === saved.y) return;
    if (collapsed) shell.setPillPos(c);
    else shell.setChatPos(c);
  }, [canvas.w, canvas.h, collapsed]); // eslint-disable-line react-hooks/exhaustive-deps

  // ---- state ----
  const name = chat ? PROVIDER_SHORT[chat.provider] : "the agent";
  const perm = pendingPermission(chat);
  const ask = pendingQuestion(chat);
  const needs = !!perm || !!ask;
  const ended = !chat || !chat.running || !!chat.openFailed;
  const working = !!chat?.running && chat.state !== "idle" && !needs;
  const status: UiStatus = ended ? "ended" : needs ? "needs" : working ? "busy" : "idle";
  const line = !chat ? "Not connected" : ended ? "This chat has ended" : needs ? "Waiting for your answer" : working ? stepText(chat) : "";
  const turns = useMemo(() => (chat ? turnsOf(chat.items) : []), [chat?.items]); // eslint-disable-line react-hooks/exhaustive-deps
  // The last reply shows only once the turn is over, until it is dismissed or the person starts typing.
  const last = turns[turns.length - 1];
  const reply = last?.who === "agent" && !last.streaming && last.text.trim() ? last : undefined;
  const [dismissed, setDismissed] = useState<string | null>(null);
  const showReply = !!reply && !working && !needs && dismissed !== reply.key && !text.trim();

  // The reply's clamp: three whole lines; a longer one fades out and a click opens the turns.
  const body = useRef<HTMLDivElement>(null);
  const [overflows, setOverflows] = useState(false);
  useLayoutEffect(() => {
    const el = body.current;
    if (el && !more) setOverflows(el.scrollHeight > el.clientHeight + 2);
  }, [reply?.text, more, collapsed, showReply]);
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
    const there = onItsWay(chatId, t, atts, { clear: true });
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
      there();
      setSending(false);
    }
  };
  const interrupt = () => void chatCall(chatId, () => api().chatInterrupt(chatId));

  // ---- dragging by the grip (or the pill) ----
  const collapsedNow = () => useDesignShell.getState().chatCollapsed;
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
        if (collapsedNow()) shell.setPillPos(p);
        else shell.setChatPos(p);
        setDrag(null);
      } else onClick?.();
    };
    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
  };

  const ring = "outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]";
  const iconBtn = cx("inline-flex size-6 shrink-0 items-center justify-center rounded-full text-faint transition-colors duration-150 hover:bg-hover hover:text-fg active:bg-press", ring);
  const nSel = selNodes.length;
  const nPins = sendPins.length;
  const place = { left: pos.x, top: pos.y };
  const canSend = !((!text.trim() && !files.length && !snapNode) || ended || needs || sending);

  // Drag from the card's own edge or any bare part of it (not its field, buttons or text).
  const edgeDrag = (e: React.PointerEvent) => {
    if ((e.target as HTMLElement).closest("button,textarea,a,[data-design-chat-ask],[data-design-chat-turns],[data-design-chat-chips]")) return;
    startDrag(e);
  };

  return (
    <div ref={wrap} className="pointer-events-none absolute inset-0 z-20 overflow-hidden" data-design-chat-layer>
      <AnimatePresence initial={false} mode="popLayout">
        {!measured ? null : collapsed ? (
          <motion.button
            key="pill"
            type="button"
            ref={card as React.Ref<HTMLButtonElement>}
            style={place}
            initial={{ opacity: 0, scale: 0.9 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.9, transition: { duration: 0.12 } }}
            transition={{ duration: 0.16, ease }}
            className={cx("pointer-events-auto absolute flex h-9 cursor-grab items-center gap-2 whitespace-nowrap rounded-full border border-line bg-raised px-3 text-[13px] font-medium leading-none text-fg shadow-float transition-[background-color,border-color] duration-150 hover:bg-[color-mix(in_oklab,var(--raised)_92%,var(--text))] active:cursor-grabbing", ring)}
            data-design-chat="pill"
            data-design-chat-state={status}
            aria-label={`Ask ${name}`}
            onPointerDown={(e) => startDrag(e, () => shell.setChatCollapsed(false))}
            title={`Ask ${name} (drag to move)`}
          >
            <ProviderMark provider={chat?.provider ?? "claude"} size={16} />
            <span>Ask {name}</span>
            {status === "busy" && (
              <motion.span
                aria-hidden
                className="pointer-events-none absolute inset-0 rounded-full border-[1.5px] border-[var(--status-running)]"
                animate={{ opacity: [0.55, 0, 0.55], scale: [1, 1.14, 1] }}
                transition={{ duration: 2.2, repeat: Infinity, ease: "easeInOut" }}
                data-design-chat-working
              />
            )}
            {status === "needs" && <span className="absolute right-[2px] top-[2px] size-[9px] rounded-full bg-[var(--status-running)] ring-2 ring-[var(--raised)]" data-design-chat-unseen />}
          </motion.button>
        ) : (
          <motion.div
            key="card"
            ref={card}
            style={{ ...place, width: `min(${W}px, calc(100% - 32px))`, maxHeight: "calc(100% - 32px)" }}
            initial={{ opacity: 0, scale: 0.97 }}
            animate={{ opacity: 1, scale: 1 }}
            exit={{ opacity: 0, scale: 0.97, transition: { duration: 0.12 } }}
            transition={{ duration: 0.16, ease }}
            className="group pointer-events-auto absolute flex min-h-0 flex-col gap-2 rounded-[16px] border border-line bg-raised p-2.5 shadow-float"
            data-design-chat="card"
            data-chat-drop={chatId}
            {...htmlDrop(chatId)}
            data-design-chat-state={status}
            onPointerDown={edgeDrag}
          >
            <div className="absolute right-2 top-2 z-10 flex items-center rounded-full bg-[color-mix(in_oklab,var(--raised)_88%,transparent)] px-0.5 opacity-0 backdrop-blur transition-opacity duration-150 focus-within:opacity-100 group-hover:opacity-100" data-design-chat-controls>
              <span title="Drag to move" onPointerDown={(e) => startDrag(e)} className="flex h-6 w-5 shrink-0 cursor-grab items-center justify-center rounded-full text-faint transition-colors duration-150 hover:text-dim active:cursor-grabbing" data-design-chat-grip>
                <svg width="8" height="12" viewBox="0 0 8 12" fill="currentColor" aria-hidden>
                  {[2, 6, 10].flatMap((y) => [1.5, 6.5].map((x) => <circle key={`${x}${y}`} cx={x} cy={y} r="1" />))}
                </svg>
              </span>
              {showReply && (
                <button type="button" title="Dismiss the reply" aria-label="Dismiss the reply" onClick={() => { setMore(false); setDismissed(reply!.key); }} className={iconBtn} data-design-chat-dismiss>
                  <IClose size={10} />
                </button>
              )}
              <button type="button" title="Open this chat in Code mode" aria-label="Open in Code mode" onClick={onOpenCode} className={iconBtn} data-design-chat-code>
                <ICode size={13} />
              </button>
              <button type="button" title="Collapse the chat" aria-label="Collapse the chat" onClick={() => shell.setChatCollapsed(true)} className={iconBtn} data-design-chat-collapse>
                <IChevron size={12} className="rotate-90" />
              </button>
            </div>

            <div className="scroll flex min-h-0 flex-col gap-2 overflow-y-auto" data-design-chat-body>
            {showReply && (
              <div className="relative px-1 pt-0.5">
                {more ? (
                  <div className="flex flex-col gap-1.5">
                    <div ref={scroller} className="scroll selectable flex flex-col gap-2 overflow-y-auto pr-1" style={{ maxHeight: Math.max(120, canvas.h * 0.4) }} data-design-chat-turns>
                      {turns.map((t) => (
                        <div key={t.key} className={cx("text-small leading-[1.5]", t.who === "you" ? "self-end rounded-[10px] bg-hover px-2.5 py-1 text-fg" : "text-fg/90")}>
                          {t.who === "you" ? <span className="whitespace-pre-wrap break-words">{t.text}</span> : <Markdown text={t.text} streaming={t.streaming} className="text-small" />}
                        </div>
                      ))}
                    </div>
                    <button type="button" onClick={() => setMore(false)} aria-expanded className={cx("self-start rounded-[6px] px-1 text-[11px] font-medium text-faint transition-colors duration-150 hover:text-fg", ring)} data-design-chat-more>
                      Show less
                    </button>
                  </div>
                ) : (
                  <button
                    type="button"
                    onClick={() => setMore(true)}
                    aria-expanded={false}
                    title={overflows ? "Show the whole reply" : undefined}
                    className={cx("block w-full rounded-[8px] text-left outline-none focus-visible:ring-2 focus-visible:ring-[color-mix(in_oklab,var(--status-running)_60%,transparent)]", overflows ? "cursor-pointer" : "cursor-text")}
                    data-design-chat-more
                  >
                    <div ref={body} className="overflow-hidden text-small text-fg/90" style={{ lineHeight: `${LINE}px`, maxHeight: LINE * 3, ...(overflows ? { maskImage: "linear-gradient(to bottom, #000 62%, transparent 100%)", WebkitMaskImage: "linear-gradient(to bottom, #000 62%, transparent 100%)" } : {}) }} data-design-chat-reply>
                      {reply ? plainReply(reply.text) : ""}
                    </div>
                  </button>
                )}
              </div>
            )}

            {working && (
              <div className="flex h-5 items-center gap-2 px-1" data-design-chat-status title={line}>
                <span className="size-1.5 shrink-0 rounded-full bg-[var(--status-running)] opacity-80" aria-hidden />
                <span className="min-w-0 flex-1 truncate text-small">
                  <Shimmer className="max-w-full">{line}</Shimmer>
                </span>
              </div>
            )}

            {chat && needs && (
              <div className="scroll max-h-[260px] overflow-y-auto rounded-[10px]" data-design-chat-ask>
                {perm ? <Approval item={perm} chat={chat} /> : ask ? <QuestionCard item={ask} chat={chat} /> : null}
                <button type="button" onClick={onOpenCode} className={cx("mt-1.5 rounded-[6px] px-1.5 py-0.5 text-[11.5px] text-dim transition-colors duration-150 hover:bg-hover hover:text-fg", ring)}>
                  Answer in Code mode
                </button>
              </div>
            )}

            </div>

            {over && (
              <div className="pointer-events-none absolute inset-0 z-10 flex items-center justify-center rounded-[16px] border border-dashed border-[var(--status-running)] bg-[color-mix(in_oklab,var(--status-running)_10%,var(--raised))] text-small font-medium text-fg" data-design-chat-veil>
                Drop to attach
              </div>
            )}

            {(nSel > 0 || nPins > 0 || skip.selection || skip.pins || files.length > 0 || errors.length > 0 || snapNode) && (
              <div className="flex flex-wrap gap-1 px-0.5" data-design-chat-chips data-design-chat-attachments={nAtt}>
                {nSel > 0 && <Chip label={layerChip(nSel)} title={selNodes.map((n) => n.name || n.id).join(", ")} onRemove={() => setSkip((s) => ({ ...s, selection: true }))} />}
                {nPins > 0 && <Chip label={pinChip(nPins)} title="The pins you dropped go with the message" onRemove={() => setSkip((s) => ({ ...s, pins: true }))} />}
                {snapNode && <Chip label="Snapshot" title={`A picture of ${snapNode.name || snapNode.id} goes with the message`} snapshot icon={doc ? <SnapThumb doc={doc} id={snapNode.id} cwd={chat?.cwd ?? ""} /> : <IImage size={11} />} onRemove={() => setSnapOff(selKey)} />}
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

            <div className="flex min-h-[44px] items-end gap-1 rounded-[12px] bg-[color-mix(in_oklab,var(--text)_5%,transparent)] p-1.5 ring-1 ring-inset ring-transparent transition-shadow focus-within:ring-[color-mix(in_oklab,var(--status-running)_55%,transparent)]">
              <button type="button" title="Attach images or files (or paste, or drop them here)" aria-label="Attach" disabled={ended} onClick={() => void pickFiles(chatId).catch(() => {})} className={cx(iconBtn, "size-8 disabled:opacity-40")} data-design-chat-attach>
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
                className="max-h-[108px] min-h-[32px] min-w-0 flex-1 resize-none bg-transparent px-1 py-[7px] text-[13px] leading-[18px] text-fg outline-none placeholder:text-faint disabled:opacity-50"
              />
              {working ? (
                <button type="button" title="Stop the turn" aria-label="Stop" onClick={interrupt} className={cx("inline-flex size-8 shrink-0 items-center justify-center rounded-full bg-[color-mix(in_oklab,var(--text)_10%,transparent)] text-fg transition-colors duration-150 hover:bg-[color-mix(in_oklab,var(--text)_16%,transparent)]", ring)} data-design-chat-stop>
                  <IStop size={12} />
                </button>
              ) : null}
              <button
                type="button"
                title="Send (↵)"
                aria-label="Send"
                disabled={!canSend}
                onClick={() => void send(false)}
                data-design-chat-send
                className={cx(
                  "inline-flex size-8 shrink-0 items-center justify-center rounded-full transition-[background-color,color,transform] duration-150",
                  canSend ? "bg-[var(--status-running)] text-white hover:brightness-110 active:scale-95" : "cursor-default bg-[color-mix(in_oklab,var(--text)_7%,transparent)] text-faint",
                  ring,
                )}
              >
                <IArrowUp size={15} />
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

/** The snapshot chip's picture: the selected layer as it will be sent, redrawn a moment after it changes. */
function SnapThumb({ doc, id, cwd }: { doc: Doc; id: string; cwd: string }) {
  const [src, setSrc] = useState<string | null>(null);
  const n = doc.nodes[id];
  const [shownId, setShownId] = useState(id);
  if (shownId !== id) {
    // Another layer: never keep the last one's picture while this one draws.
    setShownId(id);
    setSrc(null);
  }
  useEffect(() => {
    let live = true;
    const t = setTimeout(() => {
      renderNodePng(doc, id, 1, 96, (s) => assetsFor(cwd).load(s))
        .then((b64) => live && setSrc(`data:image/png;base64,${b64}`))
        .catch(() => live && setSrc(null));
    }, 150);
    return () => {
      live = false;
      clearTimeout(t);
    };
    // The node object changes with every edit of it; the rest of the document rarely changes its picture.
  }, [n, id, cwd]); // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <span className="-ml-1 inline-flex size-[18px] shrink-0 items-center justify-center overflow-hidden rounded-[5px] bg-[color-mix(in_oklab,var(--text)_8%,transparent)] ring-1 ring-inset ring-[var(--hairline)]" data-design-chat-snapshot-thumb>
      {src ? <img src={src} alt="" draggable={false} className="max-h-full max-w-full object-contain" /> : <IImage size={11} />}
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
