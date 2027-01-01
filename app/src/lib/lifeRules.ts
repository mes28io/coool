// When coool closes unexpectedly (APP_SPEC "When coool closes unexpectedly"; app/src-tauri/src/life.rs): what the
// notice and Settings > About say, and the open tabs kept so a relaunch (or a reloaded page) can put them back.
// Pure: no store, no backend.

import type { Node, Tab } from "../store";
import type { Provider } from "./types";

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
  /** This run of the app: the same after only the page was reloaded (chat and terminal numbers still hold). */
  run?: string | null;
  /** A self-test's run. */
  test?: boolean;
}

/** A chat the last quit cut off in the middle of a turn. */
export interface CutChat {
  provider: Provider;
  session: string;
  permission_mode: string;
}

/** What coool writes in such a chat to go on. */
export const CARRY_ON = "coool restarted and this chat was stopped in the middle of its work. Please carry on from where you were. Anything that ran in the background was stopped too; if everything was already done, just say so.";

export const carriedText = (n: number): string => (n === 1 ? "The restart stopped a working chat. It is carrying on." : `The restart stopped ${n} working chats. They are carrying on.`);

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
  /** Everything that was open, for the same run of the app. */
  run?: string | null;
  all?: { tabs: Tab[]; active: string | null };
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
export function keepTabs(tabs: Tab[], active: string | null, now: number, run: string | null = null): KeptTabs {
  const kept = tabs.map((t) => ({ ...t, root: keepNode(t.root) })).filter((t) => hasSession(t.root));
  return { tabs: kept, active: active === null || kept.some((t) => t.id === active) ? active : (kept[0]?.id ?? null), saved_ms: now, ...(run ? { run, all: { tabs, active } } : {}) };
}

/** Whether everything that was kept is there again (the session list fills in over the first seconds of a launch). */
export function allBack(raw: string | null, back: KeptTabs | null, live: LiveNow): boolean {
  try {
    const k: KeptTabs | null = JSON.parse(raw ?? "null");
    if (!k) return true;
    const want = k.run && k.run === live.run && k.all ? k.all.tabs : k.tabs;
    return JSON.stringify(want ?? []) === JSON.stringify(back?.tabs ?? []);
  } catch {
    return true;
  }
}

type Shown = NonNullable<Extract<Node, { type: "leaf" }>["target"]>;
const leavesOf = (n: Node): Extract<Node, { type: "leaf" }>[] => (n.type === "leaf" ? [n] : [...leavesOf(n.a), ...leavesOf(n.b)]);

/**
 * The tabs that come back, then those opened meanwhile (which one is in front stays as it is then). A pane whose
 * conversation is open already is left out of its tab, the others stay. `same`: what makes two panes the same one (a
 * chat or a terminal and its session).
 */
export function mergeTabs(back: KeptTabs, now: { tabs: Tab[]; active: string | null }, same: (t: Shown) => string = (t) => JSON.stringify(t)): { tabs: Tab[]; active: string | null } {
  if (!now.tabs.length) return { tabs: back.tabs, active: back.active };
  const open = new Set(now.tabs.flatMap((t) => leavesOf(t.root).flatMap((l) => (l.target ? [same(l.target)] : []))));
  const rest = (n: Node): Node | null => {
    if (n.type === "leaf") return n.target && open.has(same(n.target)) ? null : n;
    const [a, b] = [rest(n.a), rest(n.b)];
    return a && b ? { ...n, a, b } : (a ?? b);
  };
  const tabs = back.tabs.flatMap((t) => {
    const root = rest(t.root);
    if (!root || !filled(root)) return [];
    const ls = leavesOf(root);
    return [{ ...t, id: now.tabs.some((n) => n.id === t.id) ? `${t.id}-back` : t.id, root, focus: ls.some((l) => l.id === t.focus) ? t.focus : ls[0].id }];
  });
  return { tabs: [...tabs, ...now.tabs], active: now.active };
}

/** The sessions the kept tabs show. */
export function keptSessions(raw: string | null): string[] {
  let k: Partial<KeptTabs> & { all?: { tabs?: Tab[] } } | null = null;
  try {
    k = raw ? JSON.parse(raw) : null;
  } catch {}
  const tabs = [k?.tabs, k?.all?.tabs].flatMap((t) => (Array.isArray(t) ? t : []));
  return [...new Set(tabs.flatMap((t) => leavesOf(t.root).flatMap((l) => (l.target?.kind === "session" ? [l.target.key] : []))))];
}

/** What the backend has now: its run, its chats and its terminals. */
export interface LiveNow {
  run: string | null;
  chats: Set<number>;
  ptys: Set<number>;
}

const filled = (n: Node): boolean => (n.type === "leaf" ? !!n.target : filled(n.a) || filled(n.b));

/**
 * The tabs to put back: the kept ones whose sessions still exist, or null. `known`: the session keys the backend has.
 * When only the page was reloaded (`live.run` is the run that kept them), chats and terminals come back too.
 */
export function restoreTabs(raw: string | null, known: Set<string>, live?: LiveNow): KeptTabs | null {
  if (!raw) return null;
  let k: KeptTabs;
  try {
    k = JSON.parse(raw);
  } catch {
    return null;
  }
  if (!k || !Array.isArray(k.tabs)) return null;
  if (live?.run && k.run === live.run && Array.isArray(k.all?.tabs)) {
    const here = (t: NonNullable<Extract<Node, { type: "leaf" }>["target"]>) => (t.kind === "session" ? known.has(t.key) : t.kind === "chat" ? live.chats.has(t.id) : live.ptys.has(t.id));
    const only = (n: Node): Node => (n.type === "leaf" ? (n.target && !here(n.target) ? { ...n, target: null } : n) : { ...n, a: only(n.a), b: only(n.b) });
    const tabs = k.all.tabs.map((t) => ({ ...t, root: only(t.root) })).filter((t) => filled(t.root));
    const active = k.all.active;
    return tabs.length ? { tabs, active: active === null || tabs.some((t) => t.id === active) ? active : tabs[0].id, saved_ms: k.saved_ms } : null;
  }
  const prune = (n: Node): Node => (n.type === "leaf" ? (n.target?.kind === "session" && !known.has(n.target.key) ? { ...n, target: null } : n) : { ...n, a: prune(n.a), b: prune(n.b) });
  const tabs = k.tabs.map((t) => ({ ...t, root: prune(t.root) })).filter((t) => hasSession(t.root));
  if (!tabs.length) return null;
  return { tabs, active: k.active === null || tabs.some((t) => t.id === k.active) ? k.active : tabs[0].id, saved_ms: k.saved_ms };
}
