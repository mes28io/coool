// The one calm notice after coool closed unexpectedly, stopped responding, or opened in safe start
// (APP_SPEC "When coool closes unexpectedly"; lib/life.ts). "Details" shows the record (local only, never uploaded),
// with "Copy details"; a safe start offers "Start normally".

import { useState } from "react";
import { AnimatePresence, motion } from "motion/react";
import { api } from "../lib/backend";
import { useLife } from "../lib/life";
import { noticeText, SAFE_SKIPS, safeText } from "../lib/lifeRules";
import { useStore } from "../store";
import { IClose } from "./icons";

export function LifeNotice() {
  const status = useLife((s) => s.status);
  const closed = useLife((s) => s.closed);
  const dismiss = useLife((s) => s.dismiss);
  const startNormally = useLife((s) => s.startNormally);
  // Chats alive again (not ended): only then does the notice say they are back.
  const chats = useStore((s) => s.sessions.reduce((n, x) => n + (x.status === "ended" ? 0 : 1), 0));
  const [details, setDetails] = useState<string | null>(null);
  const [copied, setCopied] = useState(false);
  const show = !!status && !closed && (!!status.notice || !!status.safe);
  const toggleDetails = () => {
    if (details !== null) return setDetails(null);
    void api()
      .lifeDetails()
      .then((d) => setDetails(d || "No record."));
  };
  const copy = () => {
    void api()
      .lifeDetails()
      .then((d) => navigator.clipboard.writeText(d))
      .then(() => {
        setCopied(true);
        setTimeout(() => setCopied(false), 1500);
      });
  };
  return (
    <AnimatePresence>
      {show && status && (
        <motion.div
          key="life"
          initial={{ opacity: 0, y: -8 }}
          animate={{ opacity: 1, y: 0 }}
          exit={{ opacity: 0, y: -8, transition: { duration: 0.16 } }}
          transition={{ type: "spring", stiffness: 480, damping: 36 }}
          className="fixed left-1/2 top-[52px] z-[61] w-[min(520px,calc(100vw-32px))] -translate-x-1/2 rounded-[12px] border border-line bg-raised p-3 text-base shadow-pop"
          role="status"
          data-life-notice={status.safe ? "safe" : status.notice?.kind}
        >
          <div className="flex items-start gap-2">
            <div className="min-w-0 flex-1">
              {status.notice && <div className="text-fg" data-life-text>{noticeText(status.notice, chats)}</div>}
              {status.safe && (
                <div className={status.notice ? "mt-1.5" : ""}>
                  <div className="text-fg" data-life-safe>{safeText(status.safe)}</div>
                  <div className="mt-0.5 text-small text-dim">{SAFE_SKIPS}</div>
                </div>
              )}
            </div>
            <button type="button" aria-label="Dismiss" data-life-dismiss className="flex size-[22px] shrink-0 items-center justify-center rounded-[6px] text-faint hover:bg-hover hover:text-fg" onClick={dismiss}>
              <IClose size={11} />
            </button>
          </div>
          <div className="mt-2 flex items-center gap-1">
            {status.safe && (
              <button type="button" data-life-start-normally className="rounded-[7px] bg-fg px-2.5 py-1 text-small font-medium text-bg hover:opacity-90" onClick={() => void startNormally()}>
                Start normally
              </button>
            )}
            {status.last && (
              <button type="button" data-life-details className="rounded-[7px] px-2 py-1 text-small font-medium text-dim hover:bg-hover hover:text-fg" onClick={toggleDetails}>
                {details === null ? "Details" : "Hide details"}
              </button>
            )}
            {details !== null && (
              <button type="button" data-life-copy className="rounded-[7px] px-2 py-1 text-small font-medium text-dim hover:bg-hover hover:text-fg" onClick={copy}>
                {copied ? "Copied" : "Copy details"}
              </button>
            )}
          </div>
          {details !== null && (
            <pre className="selectable mt-2 max-h-[240px] overflow-auto whitespace-pre-wrap break-words rounded-[8px] bg-bg p-2 font-mono text-[11px] leading-[16px] text-dim" data-life-record>
              {details}
            </pre>
          )}
        </motion.div>
      )}
    </AnimatePresence>
  );
}
