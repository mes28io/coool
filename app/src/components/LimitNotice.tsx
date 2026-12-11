// The usage-limit notice in a chat's timeline (CHAT_SPEC "Usage limits"): when the plan's limit resets, with
// Resume at reset / Dismiss; once armed, "Will resume at 21:19" with Cancel. The words and buttons come from
// lib/limitRules.ts; the backend records each choice as a `limit_resume` event and fires the resume itself.

import { useState } from "react";
import { api } from "../lib/backend";
import { chatCall } from "../lib/actions";
import { useClock } from "../lib/clock";
import { limitNotice, text24, type LimitItem } from "../lib/limitRules";
import { useStore } from "../store";
import { IClock } from "./icons";
import { ContinueButton } from "./CarryOn";
import { Button, cx } from "./primitives";

export function LimitNotice({ item, chatId }: { item: LimitItem; chatId: number }) {
  // The chat's row has the reset filled from coool's usage reading when the CLI gave none.
  const fallback = useStore((s) => {
    const l = s.chatInfos[chatId]?.limit;
    return l && l.seq === item.seq ? l.resets_ms : null;
  });
  // Re-rendered when the words change (each minute of "in 1 h 54 min"), not every second.
  const n = useClock((now) => JSON.stringify(limitNotice(item, now, fallback)));
  const notice = JSON.parse(n) as ReturnType<typeof limitNotice>;
  const [busy, setBusy] = useState(false);
  const backend = api();
  const act = (action: (typeof notice.buttons)[number]["action"]) => {
    if (!backend.chatLimit || busy) return;
    setBusy(true);
    void chatCall(chatId, () => backend.chatLimit!(chatId, { action, limit_seq: item.seq })).finally(() => setBusy(false));
  };
  const open = notice.buttons.length > 0 && !!backend.chatLimit;
  return (
    <div
      data-limit={item.phase}
      data-limit-seq={item.seq}
      className={cx("flex flex-col gap-2 rounded-[10px] border px-3.5 py-2.5", item.phase === "armed" ? "border-line" : open ? "border-[color-mix(in_oklab,var(--busy)_35%,var(--border))]" : "border-hairline")}
    >
      <div className="flex items-start gap-2.5">
        <IClock size={16} className={cx("mt-[3px] shrink-0", item.phase === "armed" ? "text-accent-text" : "text-busy-text")} />
        <div className="flex min-w-0 flex-1 flex-col gap-0.5">
          <span className="selectable text-base text-fg tnum" data-limit-text>
            {notice.text}
          </span>
          {notice.detail && <span className="text-small text-dim">{notice.detail}</span>}
          {item.text && <span className="selectable text-small text-faint">{text24(item.text)}</span>}
        </div>
      </div>
      {open && (
        // Room for more choices on the same limit (another agent may continue the chat): one row of buttons.
        <div className="flex flex-wrap items-center gap-2 pl-[26px]" data-limit-actions>
          {notice.buttons.map((b) => (
            <Button key={b.action} variant={b.primary ? "primary" : "outline"} disabled={busy} onClick={() => act(b.action)} data-limit-action={b.action}>
              {b.label}
            </Button>
          ))}
          <ContinueButton chatId={chatId} item={item} />
        </div>
      )}
    </div>
  );
}
