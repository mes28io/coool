// When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"; app/src-tauri/src/life.rs): what the
// notice and Settings > About say, and the open tabs kept so a relaunch (or a reloaded page) can put them back.
// Pure: no store, no backend.

import type { Node, Tab } from "../store";

/** `life_status`'s notice: shown once, until dismissed. */
export interface LifeNotice {
  /** `relaunched`: the chat host reopened coool; `reopened`: opened by hand after an unclean end; `page`: the page was reloaded. */
  kind: "relaunched" | "reopened" | "page";
  hang: boolean;
  when_ms: number;
}

export type SafeWhy = "asked" | "two_unclean" | "early";

export interface LastClose {
  when_ms: number;
  reason: string | null;
  version: string;
}

export interface LifeStatus {
  notice: LifeNotice | null;
  safe: SafeWhy | null;
  last: LastClose | null;
}

/** The calm notice's one line. `chats`: how many chats are alive again (not ended); "Your chats are back." only when there are some. */
export function noticeText(n: LifeNotice, chats = 0): string {
  // Only the page was reloaded: the app itself never closed.
  if (n.kind === "page") return "The window stopped responding and was reloaded.";
  const back = chats > 0 ? " Your chats are back." : "";
  if (n.hang) return `coool stopped responding and was reopened.${back}`;
  if (n.kind === "relaunched") return `coool closed unexpectedly and reopened.${back}`;
  return `coool closed unexpectedly last time.${back}`;
}

/** The safe start's notice. */
export function safeText(w: SafeWhy): string {
  if (w === "two_unclean") return "Opened in safe start after two unexpected closes";
  if (w === "early") return "Opened in safe start: coool closed right after it opened last time";
  return "Opened in safe start";
}

/** What a safe start held back (the notice's second line). */
export const SAFE_SKIPS = "Usage checks, capability probes, voice, Remote and your last tabs wait until you start normally.";

/** Settings > About: "Last unexpected close: <when> · <reason>". */
export function lastCloseLine(l: LastClose, now: number = Date.now()): string {
  const when = whenText(l.when_ms, now);
  const why = l.reason ? reasonText(l.reason) : "no crash record (force-quit, killed, or power)";
  return `${when} · ${why}`;
}

/** A record's first line, shortened for one line in Settings. */
export function reasonText(summary: string): string {
  const s = summary.replace(/^coool \S+ /, "");
  if (/^stopped responding/.test(s)) return "the window stopped responding";
  const m = /^panicked in thread '([^']+)'/.exec(s);
  if (m) return `crashed (thread ${m[1]})`;
  return s.length > 80 ? s.slice(0, 79) + "…" : s;
}

export function whenText(ms: number, now: number): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" });
  const day = new Date(now);
  const sameDay = d.toDateString() === day.toDateString();
  if (sameDay) return `today ${time}`;
  const y = new Date(now - 86_400_000);
  if (d.toDateString() === y.toDateString()) return `yesterday ${time}`;
  return `${d.toLocaleDateString(undefined, { month: "short", day: "numeric" })} ${time}`;
}

// ---------- the open tabs, kept for a relaunch

/** localStorage key of the kept tabs. */
export const TABS_KEY = "coool.lastTabs";

export interface KeptTabs {
  tabs: Tab[];
  active: string | null;
  saved_ms: number;
}

/** What is kept of a pane: a session (stable across launches). A live terminal or a chat not yet tied to its
 *  session has no meaning after a relaunch: that pane comes back empty. */
function keepNode(n: Node): Node {
  if (n.type === "leaf") return n.target?.kind === "session" ? n : { ...n, target: null };
  return { ...n, a: keepNode(n.a), b: keepNode(n.b) };
}

function hasSession(n: Node): boolean {
  return n.type === "leaf" ? n.target?.kind === "session" : hasSession(n.a) || hasSession(n.b);
}

/** The tabs as kept: sessions only; a tab with no session left is dropped. */
export function keepTabs(tabs: Tab[], active: string | null, now: number): KeptTabs {
  const kept = tabs.map((t) => ({ ...t, root: keepNode(t.root) })).filter((t) => hasSession(t.root));
  return { tabs: kept, active: kept.some((t) => t.id === active) ? active : (kept[0]?.id ?? null), saved_ms: now };
}

/** The tabs to put back: the kept ones whose sessions still exist, or null. `known`: the session keys the backend has. */
export function restoreTabs(raw: string | null, known: Set<string>): KeptTabs | null {
  if (!raw) return null;
  let k: KeptTabs;
  try {
    k = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!k || !Array.isArray(k.tabs)) return null;
  const prune = (n: Node): Node => (n.type === "leaf" ? (n.target?.kind === "session" && !known.has(n.target.key) ? { ...n, target: null } : n) : { ...n, a: prune(n.a), b: prune(n.b) });
  const tabs = k.tabs.map((t) => ({ ...t, root: prune(t.root) })).filter((t) => hasSession(t.root));
  if (!tabs.length) return null;
  return { tabs, active: tabs.some((t) => t.id === k.active) ? k.active : tabs[0].id, saved_ms: k.saved_ms };
}
