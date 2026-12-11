// A chat that hits its plan's usage limit (CHAT_SPEC "Usage limits"): the notice's words and buttons, and the
// sidebar's word for an armed chat. Pure (the clock is an argument), tested in limitRules.test.ts. The backend
// (crates/core/src/chat/limit.rs) decides when a resume fires; these only say what the person sees.

import type { Provider } from "./types";

/** What coool sends when an armed limit resets (crates/core/src/chat/limit.rs `CONTINUE_TEXT`). */
export const CONTINUE_TEXT = "The usage limit has reset. Continue where you left off.";
/** A resume more than this late never fires by itself (limit.rs `OVERDUE_MS`). */
export const OVERDUE_MS = 24 * 3_600_000;
/** limit.rs `MARGIN_MS`: an armed resume fires this long after the reset. */
export const MARGIN_MS = 75_000;

export type LimitPhase = "ask" | "armed" | "dismissed" | "sent" | "expired" | "superseded" | "ended";
export type ResetSource = "cli" | "usage" | "unknown";
export type ResumeState = "armed" | "cancelled" | "dismissed" | "sent" | "expired";
/** Which of the CLI's own signals a limit was recognised from (never the text of an answer or a tool's output). */
export type LimitSignal = "rate_limit_event" | "api_error" | "failed_result" | "codex_error_info" | "codex_error";

/** The `limit` and `limit_resume` events (CHAT_SPEC "Usage limits"). */
export type LimitEvent =
  | { type: "limit"; provider: Provider; window: string | null; resets_ms: number | null; reset_source: ResetSource; text: string; signal?: LimitSignal | null }
  | { type: "limit_resume"; limit_seq: number; state: ResumeState; at_ms: number | null; auto: boolean };

/** `ChatInfo.limit` (limit.rs `LimitStatus`): the chat's latest limit, its reset filled from coool's usage reading. */
export interface LimitStatus {
  seq: number;
  ts: number;
  provider: Provider;
  window: string | null;
  resets_ms: number | null;
  reset_source: ResetSource;
  phase: LimitPhase;
  fire_at_ms: number | null;
  auto: boolean;
  auto_count: number;
  /** The CLI's own signal the limit came from (limit.rs `LimitSignal`); without one it is never resumed by the setting. */
  signal?: LimitSignal | null;
}

/** The timeline item a `limit` event makes; later `limit_resume` events move its phase. */
export interface LimitItem {
  kind: "limit";
  key: string;
  /** The `limit` event's seq (what the choices name). */
  seq: number;
  ts: number;
  provider: Provider;
  window: string | null;
  resetsMs: number | null;
  resetSource: ResetSource;
  text: string;
  phase: LimitPhase;
  fireAtMs: number | null;
  auto: boolean;
}

/** A choice on the notice, as `chat_limit` takes it. */
export type LimitAction =
  | { action: "arm"; limit_seq: number }
  | { action: "try_later"; limit_seq: number }
  | { action: "cancel"; limit_seq: number }
  | { action: "dismiss"; limit_seq: number }
  | { action: "resume_now"; limit_seq: number };

/** What a `limit_resume` event does to its item's phase. */
export function resumePhase(cur: LimitPhase, state: ResumeState): LimitPhase {
  switch (state) {
    case "armed":
      return "armed";
    case "cancelled":
      return "ask";
    case "dismissed":
      return "dismissed";
    case "sent":
      return "sent";
    case "expired":
      return "expired";
  }
  return cur;
}

/** A prompt (not a steering note) arrived: an open limit no longer resumes (the person took over), unless it is coool's own continue message. */
export function promptPhase(cur: LimitPhase, text: string, cooolSending: boolean): LimitPhase {
  if (cooolSending && text === CONTINUE_TEXT) return cur;
  return cur === "ask" || cur === "armed" || cur === "expired" ? "superseded" : cur;
}

/** "21:19" in the person's own clock. */
export function clock(ms: number): string {
  const d = new Date(ms);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}`;
}

/** The CLI's own words with their clock times in the app's one form: "resets 12:25am (local)" -> "resets 00:25 (local)". */
export function text24(text: string): string {
  return text.replace(/\b(\d{1,2})(?::(\d{2}))?\s?([ap])\.?m\.?(?![a-z])/gi, (all, h: string, m: string | undefined, ap: string) => {
    const hour = Number(h);
    if (hour < 1 || hour > 12 || (m !== undefined && Number(m) > 59)) return all;
    const h24 = (hour % 12) + (ap.toLowerCase() === "p" ? 12 : 0);
    return `${String(h24).padStart(2, "0")}:${m ?? "00"}`;
  });
}

/** "Mon 21:19" when it is not today (by local date), else "21:19". */
export function when(ms: number, now: number): string {
  const a = new Date(ms);
  const b = new Date(now);
  const same = a.getFullYear() === b.getFullYear() && a.getMonth() === b.getMonth() && a.getDate() === b.getDate();
  if (same) return clock(ms);
  const day = a.toLocaleDateString("en-GB", { weekday: "short" });
  // More than a week away: the date says more than the weekday.
  if (Math.abs(ms - now) > 6 * 24 * 3_600_000) return `${a.toLocaleDateString("en-GB", { day: "numeric", month: "short" })} ${clock(ms)}`;
  return `${day} ${clock(ms)}`;
}

/** "1 h 54 min", "12 min", "under a minute", "2 days 3 h". */
export function span(ms: number): string {
  const m = Math.max(0, Math.floor(ms / 60_000));
  if (ms < 60_000) return "under a minute";
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 48) return m % 60 ? `${h} h ${m % 60} min` : `${h} h`;
  const d = Math.floor(h / 24);
  return h % 24 ? `${d} days ${h % 24} h` : `${d} days`;
}

export interface NoticeButton {
  label: string;
  action: LimitAction["action"];
  primary?: boolean;
}

/** The time to show for an armed resume: the reset itself when it fires at the reset (plus the margin), else when it fires. */
export function shownAt(fireAt: number | null, reset: number | null): number | null {
  if (fireAt === null) return reset;
  return reset !== null && Math.abs(fireAt - MARGIN_MS - reset) < 1000 ? reset : fireAt;
}

/** What the notice says and offers, now. `reset`: the item's own reset, else the chat's (filled from usage). */
export function limitNotice(it: Pick<LimitItem, "seq" | "phase" | "resetsMs" | "fireAtMs" | "auto" | "window">, now: number, fallbackReset: number | null = null): { text: string; detail: string | null; buttons: NoticeButton[] } {
  const reset = it.resetsMs ?? fallbackReset;
  const head = "Usage limit reached.";
  const resetWords = reset === null ? null : reset > now ? `Resets at ${when(reset, now)} (in ${span(reset - now)}).` : `It reset at ${when(reset, now)}.`;
  switch (it.phase) {
    case "armed": {
      const at = shownAt(it.fireAtMs, reset);
      if (at === null) return { text: head, detail: null, buttons: [{ label: "Cancel", action: "cancel" }] };
      return { text: `Will resume at ${when(at, now)}.`, detail: it.auto ? "Resuming automatically (Settings > General)." : null, buttons: [{ label: "Cancel", action: "cancel" }] };
    }
    case "sent":
      return { text: head, detail: "coool resumed the chat after the reset.", buttons: [] };
    case "dismissed":
      return { text: [head, resetWords].filter(Boolean).join(" "), detail: null, buttons: [] };
    case "superseded":
      return { text: [head, resetWords].filter(Boolean).join(" "), detail: null, buttons: [] };
    case "ended":
      return { text: [head, resetWords].filter(Boolean).join(" "), detail: null, buttons: [] };
    case "expired":
      return { text: [head, resetWords].filter(Boolean).join(" "), detail: "It wasn't resumed: coool was closed or the Mac asleep for more than a day after the reset.", buttons: [{ label: "Resume now", action: "resume_now", primary: true }, { label: "Dismiss", action: "dismiss" }] };
    case "ask": {
      // The reset has gone by (a day or more too: nothing is armed by itself then): the person resumes by hand.
      if (reset !== null && reset <= now) return { text: [head, resetWords].join(" "), detail: null, buttons: [{ label: "Resume now", action: "resume_now", primary: true }, { label: "Dismiss", action: "dismiss" }] };
      if (reset === null) return { text: `${head} The reset time isn't known.`, detail: null, buttons: [{ label: "Try again in 30 min", action: "try_later", primary: true }, { label: "Dismiss", action: "dismiss" }] };
      return { text: [head, resetWords].join(" "), detail: null, buttons: [{ label: "Resume at reset", action: "arm", primary: true }, { label: "Dismiss", action: "dismiss" }] };
    }
  }
  return { text: head, detail: null, buttons: [] };
}

/** The sidebar's word for a chat waiting on its limit ("resumes 21:19"), or null when it isn't armed. */
export function limitStatusWord(l: LimitStatus | null | undefined, now: number): string | null {
  if (!l || l.phase !== "armed" || l.fire_at_ms === null) return null;
  return `resumes ${when(shownAt(l.fire_at_ms, l.resets_ms) ?? l.fire_at_ms, now)}`;
}

/** A chat stopped on its limit with nothing armed reads as limited (not failed), until the person acts. */
export function limitWaiting(l: LimitStatus | null | undefined): boolean {
  return !!l && (l.phase === "armed" || l.phase === "ask");
}
