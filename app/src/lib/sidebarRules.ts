// The sidebar's Recent view (APP_SPEC "Sidebar"), the pure part: one flat list of sessions by latest activity, the
// store's sessions first-hand and then History's older ones, so a session that leaves the store (older than a day)
// stays in the list at its place in time. Ordering, de-duplication, the project badge and the short times.
// Tests: sidebarRules.test.ts.

/** Rows the Recent list shows at first, and how many more each "Show older" adds. */
export const RECENT_PAGE = 30;

// ---------- order ----------

/** When a row last moved up, and the state it moved on. */
export interface Stamp {
  sig: string;
  at: number;
}

/**
 * The time each store session sorts by. A session keeps its stamp until its signature (status, needs you, its last
 * prompt) changes: then it takes its current activity time and moves up. A transcript write alone never reorders
 * the list. Returns a new map holding only the given keys.
 */
export function stampOrder(prev: ReadonlyMap<string, Stamp>, items: { key: string; sig: string; at: number }[]): Map<string, Stamp> {
  const out = new Map<string, Stamp>();
  for (const it of items) {
    const old = prev.get(it.key);
    out.set(it.key, old && old.sig === it.sig ? old : { sig: it.sig, at: it.at });
  }
  return out;
}

const SCRATCH = ["/tmp", "/private/tmp", "/var/folders", "/private/var/folders"];

/** A folder under a temporary location (`/tmp`, `/private/tmp`, `/var/folders`, `/private/var/folders`, or `tmpDir`, the OS temp dir if given). */
export function isScratchPath(cwd: string, tmpDir = ""): boolean {
  const p = cwd.replace(/\/+/g, "/").replace(/(.)\/$/, "$1");
  const t = tmpDir.replace(/\/+/g, "/").replace(/(.)\/$/, "$1");
  return [...SCRATCH, ...(t.length > 1 ? [t] : [])].some((r) => p === r || p.startsWith(`${r}/`));
}

/** A past session Recent leaves out: its folder is temporary (a test's or helper's scratch) or no longer there. Only listing, nothing is deleted. */
export function hiddenFromRecent(r: { cwd: string; missing: boolean }): boolean {
  return r.missing || isScratchPath(r.cwd);
}

export type Entry<S, H> = { key: string; at: number } & ({ from: "store"; s: S } | { from: "history"; r: H });

/**
 * One list, newest first: the store's sessions and History's rows, a History row dropped when the store knows its
 * session (`known`: every session key the store has, hidden ones too, so a run the sidebar hides does not come back
 * through History). A History row in a temporary folder or whose folder is gone is left out (store sessions never are:
 * an open chat stays). Ties keep a fixed order (by key).
 */
export function mergeRecent<S, H extends { key: string; last_ms: number; cwd?: string; missing?: boolean }>(store: { key: string; at: number; s: S }[], history: H[], known: ReadonlySet<string>): Entry<S, H>[] {
  const out: Entry<S, H>[] = store.map((x) => ({ key: x.key, at: x.at, from: "store" as const, s: x.s }));
  const seen = new Set(out.map((e) => e.key));
  for (const r of history) {
    if (known.has(r.key) || seen.has(r.key)) continue;
    if (hiddenFromRecent({ cwd: r.cwd ?? "", missing: !!r.missing })) continue;
    seen.add(r.key);
    out.push({ key: r.key, at: r.last_ms, from: "history", r });
  }
  return out.sort((a, b) => b.at - a.at || (a.key < b.key ? -1 : a.key > b.key ? 1 : 0));
}

/** How many entries to show: `wanted`, and never fewer than reach the last store session (those always show). */
export function recentCut(entries: { from: string }[], wanted: number): number {
  let last = -1;
  for (let i = entries.length - 1; i >= 0; i--)
    if (entries[i].from === "store") {
      last = i;
      break;
    }
  return Math.min(entries.length, Math.max(wanted, last + 1));
}

/** History rows (not in the store) the list needs loaded to show `wanted` rows in all. */
export function historyNeeded(storeRows: number, wanted: number): number {
  return Math.max(0, wanted - storeRows);
}

/**
 * A fresh History answer with the objects of the previous one kept where nothing shown changed (memoised rows then
 * skip the re-render, and nothing flickers).
 */
export function reuseRows<H extends { key: string; last_ms: number; title: string; missing: boolean; cwd: string }>(old: H[], next: H[]): H[] {
  const by = new Map(old.map((r) => [r.key, r]));
  return next.map((r) => {
    const o = by.get(r.key);
    return o && o.last_ms === r.last_ms && o.title === r.title && o.missing === r.missing && o.cwd === r.cwd ? o : r;
  });
}

/** Appends a page, skipping keys already loaded (the index can shift between pages). */
export function appendRows<H extends { key: string }>(old: H[], page: H[]): H[] {
  const have = new Set(old.map((r) => r.key));
  return [...old, ...page.filter((r) => !have.has(r.key))];
}

/** The Working strip: needs-you first (newest first), then working (longest running first). */
export function workingOrder<T extends { key: string; needs: boolean; since: number }>(items: T[]): T[] {
  return [...items].sort((a, b) => (a.needs !== b.needs ? (a.needs ? -1 : 1) : a.needs ? b.since - a.since : a.since - b.since) || (a.key < b.key ? -1 : 1));
}

// ---------- the project badge ----------

/** "conqr-android-wt" -> "CA", "pocket_ledger" -> "PL", "atlasApi" -> "AA", "coool" -> "C". */
export function badgeInitials(name: string): string {
  const words = name
    .replace(/([a-z0-9])([A-Z])/g, "$1 $2")
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  if (words.length === 0) return (name.trim()[0] ?? "?").toUpperCase();
  const first = [...words[0]][0];
  if (words.length === 1) return first.toUpperCase();
  return (first + [...words[1]][0]).toUpperCase();
}

/** A hue (0-359) from the project path: the same path always gets the same colour. FNV-1a. */
export function badgeHue(path: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < path.length; i++) {
    h ^= path.charCodeAt(i);
    h = Math.imul(h, 0x01000193) >>> 0;
  }
  return h % 360;
}

// ---------- short words ----------

/** "now", "7m", "2h", "3d", "5w", "2y": the age at the right of a row. */
export function shortAge(ms: number, now: number): string {
  const s = Math.max(0, Math.floor((now - ms) / 1000));
  if (s < 45) return "now";
  if (s < 3600) return `${Math.max(1, Math.round(s / 60))}m`;
  if (s < 86_400) return `${Math.floor(s / 3600)}h`;
  const d = Math.floor(s / 86_400);
  if (d < 14) return `${d}d`;
  if (d < 365) return `${Math.floor(d / 7)}w`;
  return `${Math.floor(d / 365)}y`;
}

/** How long a chat whose agent has answered stays under "Active" once its answer was read. */
export const ACTIVE_MS = 30 * 60_000;

export type Group = "needs" | "working" | "active" | "rest";

/**
 * Where a chat stands in Recent. Working: its agent, or a helper of its own, runs now. Active: it is open in a tab
 * (ended by a restart or not), or its agent has answered and that is unread or recent. A shell left running (a dev
 * server) is no work of the agent's: `jobsOnly` chats count as answered. Earlier: the rest.
 */
export function groupFor(c: { needs: boolean; status: string; jobsOnly: boolean; open: boolean; unseen: boolean; last: number }, now: number): Group {
  if (c.needs) return "needs";
  if ((c.status === "busy" && !c.jobsOnly) || c.status === "starting") return "working";
  if (c.open) return "active";
  return c.status !== "ended" && (c.unseen || now - c.last < ACTIVE_MS) ? "active" : "rest";
}

/**
 * When the running turn began, or null when none runs. A coool chat knows its own turns; a transcript's start is only
 * a stand-in for one it doesn't, and between turns (only background work runs) it is an old turn's.
 */
export function turnBegan(own: { turnStart: number | null } | null | undefined, background: boolean, transcript: number | null | undefined): number | null {
  if (own) return own.turnStart;
  return background ? null : (transcript ?? null);
}

/** How long a turn has run: "18s", "4m", "1h 5m". */
export function workingFor(ms: number): string {
  const s = Math.max(0, Math.floor(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m`;
  const h = Math.floor(m / 60);
  return m % 60 ? `${h}h ${m % 60}m` : `${h}h`;
}

/** The last two folders of a path, `~` for home: "conqr-android-wt/build14", "~/notes". */
export function shortPath(cwd: string, home: string): string {
  const p = cwd.replace(/\/+$/, "");
  const h = home.replace(/\/+$/, "");
  if (h && p === h) return "~";
  const parts = p.split("/").filter(Boolean);
  if (parts.length <= 1) return p || "/";
  const two = parts.slice(-2).join("/");
  return h && p === `${h}/${parts[parts.length - 1]}` ? `~/${parts[parts.length - 1]}` : two;
}
