// Settle, snooze and archive in the sidebar (APP_SPEC "Sidebar", "Clearing Recent"), the pure part: what each chat's
// place is right now (Recent, settled, snoozed, archived), when a mark wakes, auto-settle, the snooze times, the undo
// stack and the bounds of the stored map. lib/triage.ts keeps the marks and wires them; tests: triageRules.test.ts.

export const MINUTE = 60_000;
export const HOUR = 60 * MINUTE;
export const DAY = 24 * HOUR;

/** At most this many marks are kept (the oldest by `at` go first). */
export const MARKS_CAP = 400;
/** A "back" mark (returned to Recent) only guards against auto-settle; older than this it is dropped. */
export const BACK_TTL = 30 * DAY;
/** Settings > General: settle ended or idle chats by themselves after this many days (0: off). */
export const AUTO_CHOICES = [0, 3, 7, 14] as const;
export type AutoDays = (typeof AUTO_CHOICES)[number];
export const AUTO_DEFAULT: AutoDays = 7;
/** How long the Undo toast stays. */
export const UNDO_MS = 5000;
/** Rows the Settled and Snoozed lines show per page. */
export const FOLD_PAGE = 20;

/** Enough to list a chat that is in neither the store nor the loaded History rows. */
export interface Snap {
  t: string;
  /** Project path. */
  p: string;
  c: string;
  /** Provider. */
  v: string;
}

export type MarkKind = "settled" | "archived" | "snoozed" | "back";

export interface Mark {
  k: MarkKind;
  /** When it was made. */
  at: number;
  /** The chat's activity time (last event) when made, moved forward while the mark holds (see `follow`). */
  act: number;
  /** Its last prompt when made (store sessions; undefined for a History row): a new one wakes the mark. */
  prompt?: string | null;
  /** Snoozed: when it comes back (null: when it needs the person). */
  until?: number | null;
  /** Snoozed until it needs the person: a turn was running when last looked at (its end wakes the mark). */
  busy?: boolean;
  snap: Snap;
}

export type Marks = Record<string, Mark>;

/** What is known about a chat now. */
export interface Facts {
  needs: boolean;
  busy: boolean;
  /** Activity time (last real event). */
  act: number;
  /** Last prompt (undefined: not known, a History row). */
  prompt?: string | null;
  /** When its last turn failed (coool chats), if it did. */
  failedAt?: number | null;
}

export type Place = "recent" | "settled" | "auto" | "archived" | "snoozed";

/** History's last time can run a little past the last event the store saw (trailing metadata entries). */
const SLACK = 10 * MINUTE;

/** A new prompt, or (when prompts are not known on both sides) activity well past the mark's. */
function newTurn(m: Mark, f: Facts): boolean {
  if (m.prompt !== undefined && f.prompt !== undefined) return (f.prompt ?? "") !== (m.prompt ?? "");
  return f.act > m.act + SLACK;
}

/**
 * Whether a mark ends now. Any mark: it needs the person (an approval, a question), a turn failed after it was made,
 * or the person started a new turn. Snoozed: also its time came, or (until it needs me) a turn finished.
 */
export function wakes(m: Mark, f: Facts, now: number): boolean {
  if (m.k === "back") return false;
  if (f.needs) return true;
  if (f.failedAt != null && f.failedAt > m.at) return true;
  if (newTurn(m, f)) return true;
  if (m.k === "snoozed") {
    if (m.until != null) return now >= m.until;
    return !f.busy && (!!m.busy || f.act > m.act);
  }
  return false;
}

/** The mark kept up to date while it holds: its activity time moves forward, the running flag follows. */
export function follow(m: Mark, f: Facts): Mark {
  const act = Math.max(m.act, f.act);
  const busy = m.k === "snoozed" && m.until == null ? f.busy : m.busy;
  const prompt = m.prompt === undefined && f.prompt !== undefined ? f.prompt : m.prompt;
  return act === m.act && busy === m.busy && prompt === m.prompt ? m : { ...m, act, busy, prompt };
}

/** An ended or idle chat with no activity for `days` days settles by itself; working and needs-you chats never do. */
export function autoSettles(f: Facts, since: number, now: number, days: number): boolean {
  return days > 0 && !f.busy && !f.needs && now - since >= days * DAY;
}

/** Where a chat is now. A mark that woke counts as gone (`reconcile` turns it into a "back" mark). */
export function placeOf(m: Mark | undefined, f: Facts, now: number, days: number): Place {
  if (m && m.k !== "back" && !wakes(m, f, now)) return m.k;
  const since = m ? Math.max(f.act, m.k === "back" ? m.at : now) : f.act;
  return autoSettles(f, since, now, days) ? "auto" : "recent";
}

/** Settled in the sense of the Settled line (by hand or by itself). */
export const isSettled = (p: Place) => p === "settled" || p === "auto";

/**
 * One pass over the marks with what is known now: woken marks become "back" marks (so a snooze that ends on an old
 * chat does not settle it again at once), holding marks follow the chat. Returns the same object when nothing changed.
 */
export function reconcile(marks: Marks, facts: ReadonlyMap<string, Facts>, now: number): Marks {
  let out: Marks | null = null;
  for (const [key, f] of facts) {
    const m = marks[key];
    if (!m || m.k === "back") continue;
    const next = wakes(m, f, now) ? { k: "back" as const, at: now, act: f.act, snap: m.snap } : follow(m, f);
    if (next !== m) (out ??= { ...marks })[key] = next;
  }
  // Snoozes whose time came, for chats nothing is known about right now (a History row not loaded).
  for (const [key, m] of Object.entries(marks))
    if (m.k === "snoozed" && m.until != null && now >= m.until && !facts.has(key)) (out ??= { ...marks })[key] = { k: "back", at: now, act: m.act, snap: m.snap };
  return out ?? marks;
}

/**
 * The map kept bounded: "back" marks older than BACK_TTL go; a mark whose chat is nowhere (`present` false) goes once
 * History has been read back past its activity time (`coveredSince`: the oldest History row loaded, 0 when all of it
 * is, null when History is not ready); then the newest `cap` by `at`.
 */
export function pruneMarks(marks: Marks, now: number, present: (key: string) => boolean, coveredSince: number | null, cap = MARKS_CAP): Marks {
  let changed = false;
  const kept: [string, Mark][] = [];
  for (const [key, m] of Object.entries(marks)) {
    const stale = m.k === "back" && now - m.at > BACK_TTL;
    const gone = coveredSince !== null && !present(key) && m.act >= coveredSince;
    if (stale || gone) changed = true;
    else kept.push([key, m]);
  }
  if (kept.length > cap) {
    kept.sort((a, b) => b[1].at - a[1].at);
    kept.length = cap;
    changed = true;
  }
  return changed ? Object.fromEntries(kept) : marks;
}

// ---------- snooze times ----------

export type SnoozeChoice = "hour" | "evening" | "morning" | "week" | "needs";

const at = (d: Date, h: number) => {
  const x = new Date(d);
  x.setHours(h, 0, 0, 0);
  return x;
};
const plusDays = (d: Date, n: number) => {
  const x = new Date(d);
  x.setDate(x.getDate() + n);
  return x;
};

/** When a snooze ends (local time): 1 hour, this evening 18:00, tomorrow 08:00, next Monday 08:00; null: until it needs me. */
export function snoozeUntil(c: SnoozeChoice, now: number): number | null {
  const d = new Date(now);
  switch (c) {
    case "hour":
      return now + HOUR;
    case "evening": {
      const e = at(d, 18).getTime();
      return e > now ? e : at(plusDays(d, 1), 18).getTime();
    }
    case "morning":
      return at(plusDays(d, 1), 8).getTime();
    case "week": {
      const ahead = ((8 - d.getDay()) % 7) || 7;
      return at(plusDays(d, ahead), 8).getTime();
    }
    case "needs":
      return null;
  }
}

/** The choices offered now ("This evening" only before 5 PM). */
export function snoozeChoices(now: number): { c: SnoozeChoice; label: string }[] {
  const evening = new Date(now).getHours() < 17;
  return [
    { c: "hour", label: "For 1 hour" },
    evening && { c: "evening" as const, label: "Until this evening" },
    { c: "morning", label: "Until tomorrow morning" },
    { c: "week", label: "Until next week" },
    { c: "needs", label: "Until it needs me" },
  ].filter((x): x is { c: SnoozeChoice; label: string } => !!x);
}

const hm = (d: Date) => {
  const h = d.getHours() % 12 || 12;
  const m = d.getMinutes();
  return `${h}${m ? `:${String(m).padStart(2, "0")}` : ""}${d.getHours() < 12 ? "am" : "pm"}`;
};
const DAYS = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** A snoozed row's short wake time: "6pm" (today), "Mon" (this week), "Dec 18", or "on need". */
export function untilShort(until: number | null | undefined, now: number): string {
  if (until == null) return "on need";
  const d = new Date(until);
  const n = new Date(now);
  if (d.toDateString() === n.toDateString()) return hm(d);
  if (until - now < 6 * DAY) return d.toDateString() === plusDays(n, 1).toDateString() ? "tmrw" : DAYS[d.getDay()];
  return `${MONTHS[d.getMonth()]} ${d.getDate()}`;
}

/** The same in words for tooltips and toasts: "until 6pm", "until Mon 8am", "until it needs you". */
export function untilWords(until: number | null | undefined, now: number): string {
  if (until == null) return "until it needs you";
  const d = new Date(until);
  const s = untilShort(until, now);
  return /am$|pm$/.test(s) ? `until ${s}` : `until ${s === "tmrw" ? "tomorrow" : s} ${hm(d)}`;
}

// ---------- undo ----------

export interface UndoEntry {
  key: string;
  /** The mark before (null: none). */
  prev: Mark | null;
  /** The mark it set (null: removed). */
  next: Mark | null;
}

export const UNDO_MAX = 20;

export function pushUndo(stack: readonly UndoEntry[], e: UndoEntry, max = UNDO_MAX): UndoEntry[] {
  return [...stack.slice(Math.max(0, stack.length - max + 1)), e];
}

/** The last entry and the rest. An entry whose mark changed since (woke, or set again) is skipped: undoing it would undo something else. */
export function popUndo(stack: readonly UndoEntry[], marks: Marks): { entry: UndoEntry | null; rest: UndoEntry[] } {
  const rest = [...stack];
  while (rest.length) {
    const e = rest.pop()!;
    if ((marks[e.key] ?? null) === e.next) return { entry: e, rest };
  }
  return { entry: null, rest };
}

export function setMark(marks: Marks, key: string, m: Mark | null): Marks {
  const out = { ...marks };
  if (m) out[key] = m;
  else delete out[key];
  return out;
}

// ---------- the Settled line ----------

/**
 * How many chats the Settled line stands for: the ones listed, plus History's sessions older than the auto-settle
 * cutoff that are not loaded yet (`oldTotal`: History's count older than the cutoff; `oldLoaded`: how many of those are
 * already known here, listed or not).
 */
export function settledCount(listed: number, oldTotal: number | null, oldLoaded: number): number {
  return listed + Math.max(0, (oldTotal ?? 0) - oldLoaded);
}

// ---------- the menu ----------

type Act = () => void;
export type TriageEntry = { label: string; action: Act; accelerator?: string } | { label: string; items: TriageEntry[] } | "-";

/** The settle / snooze / archive items of a chat's right-click menu, for its place. Nothing for a chat that needs the person. */
export function triageItems(d: { place: Place; needs: boolean; now: number; a: { settle: Act; archive: Act; back: Act; snooze: (c: SnoozeChoice) => void } }): TriageEntry[] {
  if (d.needs) return [];
  const snooze: TriageEntry = { label: d.place === "snoozed" ? "Snooze again" : "Snooze", items: snoozeChoices(d.now).map((x) => ({ label: x.label, action: () => d.a.snooze(x.c) })) };
  switch (d.place) {
    case "recent":
      return [{ label: "Settle", action: d.a.settle, accelerator: "E" }, snooze, { label: "Archive", action: d.a.archive }];
    case "settled":
    case "auto":
      return [{ label: "Move back to Recent", action: d.a.back }, snooze, { label: "Archive", action: d.a.archive }];
    case "snoozed":
      return [{ label: "Wake now", action: d.a.back }, snooze, { label: "Settle", action: d.a.settle }, { label: "Archive", action: d.a.archive }];
    case "archived":
      return [{ label: "Unarchive", action: d.a.back }, { label: "Settle", action: d.a.settle }];
  }
}
