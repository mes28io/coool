// Carrying a chat on somewhere else (CHAT_SPEC "Carrying a chat on"): the limit notice's "Continue in Codex" button,
// the line at the top of a chat that was continued or forked ("Continued from …", "Forked into …"), and a finished
// turn's "Fork" button. The actions are lib/carryOn.ts.

import { useState } from "react";
import { useStore } from "../store";
import { checkGit, continueOnOther, forkItems, sourceOfChat } from "../lib/carryOn";
import { openLinked, useChatLinks, useLinkTitle, type LinkEnd } from "../lib/chatLinks";
import { type Chat, type ChatItem, useChats } from "../lib/chat";
import { carryReady, otherProvider, PROVIDER_NAME } from "../lib/handoff";
import { useLadderStatus } from "../lib/ladder";
import { clock, type LimitItem } from "../lib/limitRules";
import { PROVIDER_CAPS, PROVIDERS, planUsage } from "../lib/providers";
import { onContext, showMenu } from "../lib/contextMenu";
import { IBranch, IReturn } from "./icons";
import { Button, cx } from "./primitives";

/** "Continue in Codex" in the usage-limit notice's row: only when the other agent is installed, signed in and has room. */
export function ContinueButton({ chatId, item }: { chatId: number; item: LimitItem }) {
  const to = otherProvider(item.provider);
  const st = useLadderStatus();
  const usage = useStore((s) => planUsage(s.usage, to ?? item.provider));
  const busy = useChats((s) => {
    const c = s.chats[chatId];
    return !!c && c.running && c.state !== "idle";
  });
  const [going, setGoing] = useState(false);
  if (!to) return null;
  const ready = carryReady(to, st?.[to], usage, Date.now());
  if (!ready.ok || item.phase === "sent" || item.phase === "superseded") return null;
  const go = () => {
    const src = sourceOfChat(chatId);
    if (!src || going) return;
    setGoing(true);
    const reset = item.resetsMs ? ` (resets ${clock(item.resetsMs)})` : "";
    void continueOnOther(src, `${PROVIDER_NAME[item.provider]} hit its ${item.window ? `${item.window} ` : ""}usage limit${reset}.`).finally(() => setGoing(false));
  };
  return (
    <Button
      variant="outline"
      disabled={going || busy}
      onClick={go}
      title={`A new ${PROVIDER_NAME[to]} chat in this folder, with a handoff coool writes from this chat in its composer: you read it, edit it if you like, then send.`}
      data-limit-action="continue"
    >
      Continue in {PROVIDER_NAME[to]}
    </Button>
  );
}

const FROM_WORD = { continue: "Continued from", fork: "Forked from", summary: "Forked from" } as const;
const TO_WORD = { continue: "Continued in", fork: "Forked into", summary: "Forked into" } as const;

function LinkRow({ end, dir }: { end: LinkEnd; dir: "from" | "to" }) {
  const { title, provider } = useLinkTitle(end);
  const known = PROVIDERS.find((p) => p === provider);
  const name = known ? PROVIDER_NAME[known] : "another agent";
  const words = dir === "from" ? FROM_WORD[end.kind] : TO_WORD[end.kind];
  return (
    <button
      type="button"
      onClick={() => openLinked(end)}
      className="-mx-1 flex min-w-0 max-w-full items-center gap-1.5 rounded-[6px] px-1 text-left text-small text-faint transition-colors duration-150 hover:bg-hover hover:text-fg"
      title={`Open that chat${end.kind === "summary" ? " (it started from a summary coool wrote, not the conversation itself)" : ""}`}
      data-chat-link={dir}
      data-chat-link-kind={end.kind}
    >
      {dir === "from" ? <IReturn size={13} className="shrink-0" /> : <IBranch size={13} className="shrink-0" />}
      <span className="shrink-0">{words}</span>
      <span className="min-w-0 truncate font-medium text-dim">{title || `a ${name} chat`}</span>
      <span className="shrink-0">· {name}{end.kind === "summary" ? " · from a summary" : ""}</span>
    </button>
  );
}

/** At the top of a chat: where it was continued or forked from, and where it was carried on. Nothing when neither. */
export function ChatLinksLine({ chat }: { chat: Pick<Chat, "id" | "provider" | "sessionId"> }) {
  const key = chat.sessionId ? `${chat.provider}:${chat.sessionId}` : null;
  const { from, to } = useChatLinks(key, chat.id);
  if (!from && !to.length) return null;
  return (
    <div className="flex flex-col items-start gap-0.5 px-1" data-chat-links>
      {from && <LinkRow end={from} dir="from" />}
      {to.map((e, i) => (
        <LinkRow key={`${e.key ?? e.chat}:${i}`} end={e} dir="to" />
      ))}
    </div>
  );
}

/** A finished turn's fork: a quiet button that shows on hover, and the same in the row's right-click menu. */
export function TurnFork({ chat, item, className }: { chat: Chat; item: Extract<ChatItem, { kind: "turn" }>; className?: string }) {
  const menu = async () => {
    const src = sourceOfChat(chat.id);
    if (!src) return;
    await checkGit(src);
    void showMenu(forkItems(src, item));
  };
  if (!chat.sessionId || !PROVIDER_CAPS[chat.provider].fork) return null;
  return (
    <button
      type="button"
      onClick={() => void menu()}
      onContextMenu={onContext(() => {
        const src = sourceOfChat(chat.id);
        return src ? forkItems(src, item) : [];
      })}
      className={cx("flex shrink-0 items-center gap-1 rounded-[6px] px-1 text-small text-faint opacity-0 transition-opacity duration-150 hover:bg-hover hover:text-fg focus-visible:opacity-100 group-hover/turn:opacity-100", className)}
      title={item.forkAt ? "Fork from here: a second chat that shares the conversation up to this turn" : "Fork from here: a second chat that starts from a summary of the conversation up to this turn"}
      data-turn-fork={item.forkAt ? "native" : "summary"}
    >
      <IBranch size={12} />
      Fork
    </button>
  );
}
