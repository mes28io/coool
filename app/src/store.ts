// The one store. Backend events are the only source of truth for sessions;
// everything else here is UI state (tabs, splits, theme, overlays).

import { adoptOwners, leaveBare, modeOf, NO_MODES, readKeys, withMode, type AppMode, type ChatModes, type ModeOwner } from "./lib/design/chatModes";
import { designLeaf } from "./lib/design/modeRules";
import { markHelpers, type HelperInfo } from "./lib/ladderHelpers";
import { create } from "zustand";
import type { ChatInfo, Environment, PlanUsages, Provider, PtyInfo, Session, Snapshot } from "./lib/types";
import { sessionKey } from "./lib/types";
import { api, isTauri } from "./lib/backend";
import type { Away } from "./lib/away";
import type { HistoryFilters } from "./lib/history";
import { byAgent } from "./lib/historyRules";
import { markOnce } from "./lib/perfCount";
import { layoutMode, useLayout } from "./lib/layout";
import { SIDEBAR_DEFAULT, SIDEBAR_MAX, SIDEBAR_MIN, sidebarKeys, type LayoutMode } from "./lib/layoutRules";

export type Target = { kind: "session"; key: string } | { kind: "pty"; id: number } | { kind: "chat"; id: number };
export type Leaf = { type: "leaf"; id: string; target: Target | null };
export type Split = { type: "split"; id: string; dir: "row" | "col"; a: Node; b: Node; ratio: number };
export type Node = Leaf | Split;
export interface Tab {
  id: string;
  root: Node;
  focus: string;
}
export type ViewMode = "activity" | "terminal";
/** The app's two modes (APP_SPEC "Design mode"): the chat workspace, or the full-bleed design canvas on the focused chat. */
export type { AppMode };
const DESIGN_CHATS_KEY = "coool.designChats";
const readChatModes = (): ChatModes => {
  try {
    // Until 0.13.3 one mode for the whole window.
    localStorage.removeItem("coool.mode");
    return { ...NO_MODES, keys: readKeys(localStorage.getItem(DESIGN_CHATS_KEY)) };
  } catch {
    return NO_MODES;
  }
};
export type ThemePref = "system" | "dark" | "light";
/** The sidebar's list: one flat list by latest activity (the default), or sessions grouped under project folders. */
export type SidebarView = "recent" | "projects";
export type Sheet =
  | null
  | { kind: "new"; cwd?: string; provider?: Provider; prompt?: string }
  /** The project book (components/ProjectBook.tsx), at one of its pages. */
  | { kind: "book"; project: string; tab: import("./lib/projectBook").BookTab }
  | { kind: "quit"; running: number; keep?: number }
  | { kind: "stop"; label: string; managed: number | null; pid: number | null; chat?: number | null }
  /** Restart a chat while its turn runs (CHAT_SPEC "Restart"): asked first. `message`: sent once it is back. */
  | { kind: "restart"; chat: number; provider: Provider; message: string };

/** What a browser tab shows (components/BrowserPanel.tsx). */
export type BrowserPage =
  /** A web page (http/https), in a native child webview. `n` changes on every load asked for, so asking for the same URL again loads it again. */
  | { kind: "web"; url: string; n: number }
  /** A new tab: an address field and the pages this chat mentions. */
  | { kind: "start" };
export interface BrowserTab {
  /** Agent open request, or zero for an agent page's child tab. */
  agent?: number;
  id: number;
  page: BrowserPage;
  /** Where the page has got to and its title, as it last reported (kept when its webview is closed). */
  url?: string;
  title?: string;
}
/** A session's browser panel: its tabs in order, and the id of the one showing. */
export interface BrowserTabs {
  /** Independent of active. A missing target never authorizes a fallback to active. */
  current?: number;
  tabs: BrowserTab[];
  active: number;
}
export type RightPanelKind = "agents" | "models" | "browser" | "device" | "mac" | "view3d" | "context" | "changes";

/** The full-screen Settings page's categories, in order (components/SettingsPage.tsx). */
export const SETTINGS_SECTIONS = ["general", "ladder", "notifications", "voice", "appearance", "shortcuts", "providers", "platform", "devices", "remote", "git", "connections", "storage", "usage", "insights", "about"] as const;
export type SettingsSection = (typeof SETTINGS_SECTIONS)[number];

/**
 * When the UI saw a session's status / current tool change. `observed` is
 * false for values that were already set when the app first saw the session:
 * those times are estimates (from `updated`) and must not be shown as precise.
 */
export interface Since {
  status: string;
  current: string | null;
  statusAt: number;
  currentAt: number;
  observed: boolean;
  currentObserved: boolean;
}

export interface Toast {
  id: number;
  text: string;
  tone: "info" | "error" | "done";
  /** One button on the toast (the sidebar's Undo); pressing it runs this and dismisses the toast. */
  action?: { label: string; run: () => void };
}

const MAX_PANES = 4;
// Not from 0: tabs put back after a reload (lib/life.ts) keep the ids an earlier page gave them.
let uid = Date.now() % 1_000_000_000;
const nid = (p: string) => `${p}${++uid}`;

export const targetId = (t: Target) => (t.kind === "session" ? `s:${t.key}` : t.kind === "pty" ? `p:${t.id}` : `c:${t.id}`);
const sameTarget = (a: Target | null, b: Target) => !!a && targetId(a) === targetId(b);

export function leaves(n: Node): Leaf[] {
  return n.type === "leaf" ? [n] : [...leaves(n.a), ...leaves(n.b)];
}
function mapNode(n: Node, f: (l: Leaf) => Node): Node {
  if (n.type === "leaf") return f(n);
  return { ...n, a: mapNode(n.a, f), b: mapNode(n.b, f) };
}
function removeLeaf(n: Node, id: string): Node | null {
  if (n.type === "leaf") return n.id === id ? null : n;
  const a = removeLeaf(n.a, id);
  const b = removeLeaf(n.b, id);
  if (!a) return b;
  if (!b) return a;
  return { ...n, a, b };
}

function readPref(): ThemePref {
  try {
    const v = localStorage.getItem("coool.theme");
    if (v === "dark" || v === "light") return v;
  } catch {}
  return "system";
}
const systemTheme = () => (matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark");
function agentOpen(cur: BrowserTabs, tab: BrowserTab): BrowserTabs {
  return { tabs: [...cur.tabs, tab], active: cur.tabs.length ? cur.active : tab.id, current: tab.id };
}

let browserOpens = 0;
let browserTabIds = 0;
const webTab = (id: number, url: string): BrowserTab => ({ id, page: { kind: "web", url, n: ++browserOpens }, url });
/** Remembered tabs, as new loads (their webviews were closed). */
const reviveTabs = (t: BrowserTabs | undefined): BrowserTabs | undefined =>
  t && t.tabs.length ? { ...t, tabs: t.tabs.map((x) => (x.page.kind === "web" ? { ...x, page: { ...x.page, n: ++browserOpens } } : x)) } : undefined;
const BROWSER_DEFAULT = 600;
/** The browser panel's narrowest; the pane's chat keeps at least `BROWSER_CHAT_MIN` beside it. */
export const BROWSER_MIN = 360;
export const BROWSER_CHAT_MIN = 320;
/** The Context panel's least width (its editor needs room for a line of Markdown). */
export const CONTEXT_MIN = 320;
const clampBrowser = (w: number) => Math.round(Math.min(1600, Math.max(BROWSER_MIN, w)));
const DEVICE_DEFAULT = 400;
/** The iPhone panel's narrowest (the chat keeps `BROWSER_CHAT_MIN` beside it too) and widest. */
export const DEVICE_MIN = 340;
export const DEVICE_MAX = 720;
const clampDevice = (w: number) => Math.round(Math.min(DEVICE_MAX, Math.max(DEVICE_MIN, w)));
const MAC_DEFAULT = 640;
/** The Mac panel's narrowest (the chat keeps `BROWSER_CHAT_MIN` beside it too). */
export const MAC_MIN = 420;
const clampMac = (w: number) => Math.round(Math.min(1600, Math.max(MAC_MIN, w)));
const VIEW3D_DEFAULT = 560;
/** The 3D panel's narrowest (the chat keeps `BROWSER_CHAT_MIN` beside it too). */
export const VIEW3D_MIN = 360;
const clampView3d = (w: number) => Math.round(Math.min(1600, Math.max(VIEW3D_MIN, w)));
const CHANGES_DEFAULT = 620;
/** The Changes panel's narrowest (the chat keeps `BROWSER_CHAT_MIN` beside it). */
export const CHANGES_MIN = 400;
const clampChanges = (w: number) => Math.round(Math.min(1600, Math.max(CHANGES_MIN, w)));

function readSettingsLast(): SettingsSection {
  try {
    const v = localStorage.getItem("coool.settingsSection");
    if (v && v !== "usage" && (SETTINGS_SECTIONS as readonly string[]).includes(v)) return v as SettingsSection;
  } catch {}
  return "general";
}

function readSidebarOpen(mode: LayoutMode) {
  try {
    return localStorage.getItem(sidebarKeys(mode).open) !== "0";
  } catch {
    return true;
  }
}
const readSidebarWidth = (mode: LayoutMode) => Math.round(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, readNum(sidebarKeys(mode).width, SIDEBAR_DEFAULT[mode]))));

function readNum(k: string, d: number) {
  try {
    const v = Number(localStorage.getItem(k));
    return Number.isFinite(v) && v > 0 ? v : d;
  } catch {
    return d;
  }
}

interface State {
  /** A real sessions payload has arrived (until then: skeletons, never the empty state). */
  ready: boolean;
  /** Backend is still parsing transcripts in the background (Snapshot.loading). */
  loading: boolean;
  /**
   * Sessions the UI lists: everything except runs other tools / agents started,
   * unless `showAutomation` is on. A live automation run flagged "Needs you" is
   * listed anyway, so nothing that waits on the person is hidden.
   */
  sessions: Session[];
  /** Every session the backend reported (for resolving open tabs). */
  allSessions: Session[];
  /** Runs agents and other tools started (`byAgent`) left out of `sessions` right now. */
  hiddenAutomation: number;
  /** Settings: "Show runs started by agents or other tools" (persisted by the backend). */
  showAutomation: boolean;
  setShowAutomation(v: boolean): void;
  pending: number[];
  ptys: Record<number, PtyInfo>;
  /** pty id -> session key, remembered after the PTY exits. */
  ptyOwner: Record<number, string>;
  /** session key -> most recent pty id that ran it. */
  sessionPty: Record<string, number>;
  exited: Record<number, boolean>;
  env: Environment | null;
  usage: PlanUsages;
  /**
   * The full-content "Needs you" page (components/needs/NeedsPage.tsx), opened by the rail's bell: it lies over the
   * sheet like Settings (sidebar and panes stay mounted underneath). `needsPick` is the session key to select first.
   * Opening a session, switching tabs or opening Settings closes it.
   */
  needsPage: boolean;
  needsPick: string | null;
  openNeeds(pick?: string | null): void;
  closeNeeds(): void;
  /**
   * The History page (components/HistoryPage.tsx): every past session on this Mac, searchable. It lies over the sheet
   * like the Needs you page. `filters` are applied when it opens (`seq` changes with every open, so a second open with
   * other filters, e.g. a project's "Show N more", applies them to the page already up). Opening a session closes it.
   */
  history: { filters: Partial<HistoryFilters>; seq: number } | null;
  openHistory(filters?: Partial<HistoryFilters>): void;
  closeHistory(): void;
  /**
   * The full-screen Settings page, open on this category; null = the app (sidebar and panes stay mounted underneath,
   * untouched). Opening a session or switching tabs closes it.
   */
  /** The mode of the chat on screen; each chat has its own (`chatModes`), this one follows. Set only by `setAppMode` and the subscription below the store. */
  appMode: AppMode;
  /** Puts the chat on screen in that mode. */
  setAppMode(m: AppMode): void;
  chatModes: ChatModes;
  /** A chat's mode without showing it (a new chat, before it opens). */
  setChatAppMode(chat: number, m: AppMode): void;
  settings: SettingsSection | null;
  /** The category Settings opens on: the last one shown other than Usage (Usage has its own rail button); persisted. */
  settingsLast: SettingsSection;
  /** Open the page on `section`, or on the remembered category. */
  openSettings(section?: SettingsSection): void;
  closeSettings(): void;
  chatInfos: Record<number, ChatInfo>;
  /** chat id -> session key, once discovery linked them (Session.chat). */
  chatOwner: Record<number, string>;
  /** Running chats with no session yet. */
  pendingChats: number[];
  since: Record<string, Since>;

  /** Which finished turns the person has looked at: `base` covers everything older, `m` is session key -> its `updated` when last seen. */
  seen: Seen;
  /** Record that the person has seen this session as of `updated` (never moves backwards). */
  markSeen(key: string, updated: number): void;
  /**
   * The person has these on screen now (session keys, or APP_SEEN for the app window): refreshes their
   * wall-clock `seen.at`, and when one comes back after AWAY_GAP_MS off screen, records that absence in `away`.
   */
  touchSeen(keys: string[]): void;
  /** This visit's absence per key (session key, or APP_SEEN): what "While you were away" reads. Not persisted. */
  away: Record<string, Away>;
  /** "Got it": fold that key's away card or strip for this visit. */
  foldAway(key: string): void;

  tabs: Tab[];
  activeTab: string | null;
  modes: Record<string, ViewMode>;

  themePref: ThemePref;
  theme: "dark" | "light";
  palette: boolean;
  sheet: Sheet;
  toasts: Toast[];
  sidebarWidth: number;
  sidebarOpen: boolean;
  /** Sidebar projects folded to one line, by project path (persisted). */
  collapsed: Record<string, true>;
  /**
   * Extra ended chats revealed past the resting cap, by project path. This run
   * only, never persisted, and cleared whenever the project is collapsed or
   * expanded: a project always opens in its short version.
   */
  revealed: Record<string, number>;
  /** A session's nested block (subagents + jobs) opened or folded by the person, by session key; this run only. Absent = automatic. */
  kidsOpen: Record<string, boolean>;
  setKidsOpen(key: string, open: boolean): void;
  /** A subagent to scroll to and open in its session's activity view (stamped; stale after a few seconds). */
  agentFocus: { id: string; at: number } | null;
  focusAgent(id: string): void;
  /** The right side panel per session (key: session key, or `chat:<id>`): one at a time, set by the person or by the Agents panel's first auto-open; kept (lib/panelKeep.ts). Absent = never opened. */
  rightPanel: Record<string, RightPanelKind | "closed">;
  setRightPanel(key: string, v: RightPanelKind | "closed"): void;
  /** Width of the right panel (min 300, max 440); kept. */
  agentsWidth: number;
  setAgentsWidth(w: number): void;
  /** The Context panel's width (it has an editor, so it is wider than Jobs / Models). */
  contextWidth: number;
  setContextWidth(w: number): void;
  /** Per session (same keys as `rightPanel`): the browser panel's tabs; kept (lib/panelKeep.ts). Absent = no browser open. */
  browser: Record<string, BrowserTabs>;
  /**
   * Opens a page in that session's browser panel (and shows the panel, replacing Jobs / Models): a web page goes to
   * the tab already on that URL, else into the showing tab if it is a new-tab view, else a new tab after `after` (or
   * the showing one); `fresh` always makes a new tab. `start`: a new tab with the start view.
   */
  openBrowser(key: string, page: { kind: "web"; url: string } | { kind: "start" }, opts?: { after?: number; fresh?: boolean; agent?: number }): void;
  /** Loads `url` in that tab (the address field, the start view). */
  navigateBrowserTab(key: string, tab: number, url: string): void;
  selectBrowserTab(key: string, tab: number): void;
  /** Closes a tab (the caller closes its webview); the last one closes the browser like `closeBrowser`. */
  closeBrowserTab(key: string, tab: number): void;
  /** What a tab's page reported (where it is, its title). */
  noteBrowserTab(key: string, tab: number, url: string, title: string): void;
  /** The browser's own close: forgets its tabs (the panel closes their webviews) but remembers them in `lastBrowser`. */
  closeBrowser(key: string): void;
  /** Shows the remembered tabs again (fresh webviews), or a start view when there are none. */
  restoreBrowser(key: string): void;
  /** Per session: the tabs the browser had when it was last closed (URLs, titles, the active one; the header's globe restores them); kept too. */
  lastBrowser: Record<string, BrowserTabs>;
  /** Width of the browser panel (wider than the others; persisted). The pane may clamp it. */
  browserWidth: number;
  setBrowserWidth(w: number): void;
  /** Per session (same keys as `rightPanel`): the simulator its iPhone panel shows; kept too. */
  device: Record<string, { udid: string }>;
  setDevice(key: string, udid: string): void;
  /** Width of the iPhone panel (persisted). The pane may clamp it. */
  deviceWidth: number;
  setDeviceWidth(w: number): void;
  /** Width of the Mac panel (persisted). The pane may clamp it. */
  macWidth: number;
  setMacWidth(w: number): void;
  /** Width of the 3D panel (persisted). The pane may clamp it. */
  view3dWidth: number;
  setView3dWidth(w: number): void;
  /** Width of the Changes panel beside the chat (persisted); a diff wants room, split view from ~760. */
  changesWidth: number;
  setChangesWidth(w: number): void;
  toggleCollapsed(project: string): void;
  setRevealed(project: string, n: number): void;

  setSnapshot(s: Snapshot): void;
  /** Sessions whose chat goes on in another one (lib/threads.ts): not listed. */
  behind: ReadonlySet<string>;
  setBehind(keys: ReadonlySet<string>): void;
  /** The side panels open beside chat `from` stay open beside `to`, which carries it on. */
  handPanels(from: string, to: string): void;
  setEnv(e: Environment): void;
  markExited(id: number): void;
  open(t: Target, opts?: { newTab?: boolean }): void;
  focusPane(tab: string, leaf: string): void;
  setPaneTarget(leaf: string, t: Target): void;
  split(dir: "row" | "col"): void;
  closePane(leaf: string): void;
  closeTab(tab: string): void;
  closeFocused(): void;
  activate(tab: string | null): void;
  activateIndex(i: number): void;
  reorder(ids: string[]): void;
  setRatio(split: string, r: number): void;
  setMode(target: Target, m: ViewMode): void;
  /** Remember a PTY for a session before the next snapshot links it. */
  notePty(key: string, id: number): void;
  setThemePref(p: ThemePref): void;
  toggleTheme(): void;
  setSystemTheme(): void;
  setPalette(v: boolean): void;
  setSheet(s: Sheet): void;
  /** `opts.ms` overrides how long it stays. */
  toast(text: string, tone?: Toast["tone"], opts?: { action?: Toast["action"]; ms?: number }): void;
  dismissToast(id: number): void;
  setSidebarWidth(w: number): void;
  toggleSidebar(): void;
  /** Recent (flat, newest activity first) or Projects (folders); persisted. */
  sidebarView: SidebarView;
  setSidebarView(v: SidebarView): void;
  /** The Recent view's pinned Working strip folded to its header; persisted. */
  /** The project Home shows (its colour is the room's, App.tsx). This run only. */
  homeProject: string | null;
}

export interface Seen {
  base: number;
  m: Record<string, number>;
  /** Key -> when the person last had it on screen (wall clock, epoch ms): session keys and APP_SEEN. */
  at?: Record<string, number>;
}
/** The `seen.at` / `away` key for the app window itself (Mission control's "While you were away"). */
export const APP_SEEN = "@app";
/** Off screen at least this long counts as an absence (whether it is worth a card is lib/away.ts's call). */
const AWAY_GAP_MS = 90_000;
/** `seen.at` is refreshed at most this often per key (App.tsx touches every 30 s while in view). */
const TOUCH_MS = 15_000;
const SEEN_KEY = "coool.seen";
const SEEN_TTL = 30 * 24 * 3600_000;
function readSeen(): Seen {
  const now = Date.now();
  // First run: whatever is already idle counts as seen. (The browser mock has no history, so everything starts unseen.)
  let out: Seen = { base: isTauri ? now : 0, m: {} };
  try {
    const raw = localStorage.getItem(SEEN_KEY);
    if (raw) {
      const v = JSON.parse(raw) as Partial<Seen>;
      if (v && typeof v.base === "number" && v.m && typeof v.m === "object") {
        const cutoff = now - SEEN_TTL;
        const m: Record<string, number> = {};
        for (const [k, t] of Object.entries(v.m)) if (typeof t === "number" && t >= cutoff) m[k] = t;
        const at: Record<string, number> = {};
        for (const [k, t] of Object.entries(v.at ?? {})) if (typeof t === "number" && t >= cutoff) at[k] = t;
        // Dropped entries were all older than the cutoff, so lifting the baseline keeps them seen.
        out = { base: isTauri ? Math.max(v.base, cutoff) : v.base, m, at };
      }
    } else localStorage.setItem(SEEN_KEY, JSON.stringify(out));
  } catch {
    /* storage unavailable: seen lasts for this run */
  }
  return out;
}
/** When the chat last had real activity (a prompt, a reply, a turn end): what unread compares against. `updated` is the transcript file's mtime, which other tools also bump. */
export const seenAt = (s: { last_event?: number | null; updated: number }) => s.last_event ?? s.updated;
/** True while the session finished a turn the person has not looked at yet. */
export const isUnseen = (seen: Seen, key: string, updated: number) => updated > (seen.m[key] ?? seen.base);

const COLLAPSED_KEY = "coool.collapsedProjects";
const SIDEBAR_VIEW_KEY = "coool.sidebarView";

function readSidebarView(): SidebarView {
  try {
    return localStorage.getItem(SIDEBAR_VIEW_KEY) === "projects" ? "projects" : "recent";
  } catch {
    return "recent";
  }
}

function readCollapsed(): Record<string, true> {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(COLLAPSED_KEY) || "[]");
    const out: Record<string, true> = {};
    if (Array.isArray(v)) for (const p of v) if (typeof p === "string") out[p] = true;
    return out;
  } catch {
    return {};
  }
}

/** Swap pty / chat targets for the session they turned into, once the backend linked them. */
function normalizeTabs(tabs: Tab[], owner: Record<number, string>, chatOwner: Record<number, string>): Tab[] {
  let changed = false;
  const next = tabs.map((tab) => {
    const root = mapNode(tab.root, (l) => {
      if (l.target?.kind === "pty" && owner[l.target.id]) {
        changed = true;
        return { ...l, target: { kind: "session", key: owner[l.target.id] } };
      }
      if (l.target?.kind === "chat" && chatOwner[l.target.id]) {
        changed = true;
        return { ...l, target: { kind: "session", key: chatOwner[l.target.id] } };
      }
      return l;
    });
    return root === tab.root ? tab : { ...tab, root };
  });
  return changed ? next : tabs;
}

let showAutomationSetAt = 0;

/** A live session blocked on the person, by what the CLI or an insight says. */
const selfNeeds = (s: Session) => (s.status !== "ended" ? (s.waiting_for ? `Waiting for you: ${s.waiting_for}` : (s.insight?.needs_you ?? null)) : null);

/**
 * Who the UI lists (see State.sessions): every session the person started
 * (in coool, a terminal, an editor, an app); runs agents and other tools started
 * (`byAgent`: `claude -p`, `codex exec`, Ladder helpers, lanes) only when the
 * setting is on, when one needs the person, or when it is a child run of a
 * listed session (then shown nested under that session, never on its own).
 */
function visibleSessions(every: Session[], showAutomation: boolean, behind: ReadonlySet<string>): { sessions: Session[]; hidden: number } {
  // A chat that moved between Claude and GPT is listed once, as the session it is in now (lib/threads.ts).
  const all = behind.size ? every.filter((s) => !behind.has(sessionKey(s))) : every;
  const top = all.filter((s) => !byAgent(s) || showAutomation || !!selfNeeds(s));
  const ids = new Set(top.filter((s) => !s.parent).map((s) => s.id));
  const isChild = (s: Session) => !!s.parent && ids.has(s.parent) && s.parent !== s.id;
  const listed = all.filter((s) => top.includes(s) || isChild(s));
  // A child's "needs you" surfaces on its parent.
  const childNeeds = new Map<string, string>();
  for (const s of listed) {
    if (!isChild(s) || s.status === "ended" || childNeeds.has(s.parent!)) continue;
    const n = s.waiting_for ? `A job is waiting for you: ${s.waiting_for}` : s.insight?.needs_you ? `A job needs you: ${s.insight.needs_you}` : null;
    if (n) childNeeds.set(s.parent!, n);
  }
  const sessions = listed.map((s) => {
    const nested = isChild(s);
    const cn = childNeeds.get(s.id) ?? null;
    if (!nested && !cn) return s;
    // Reuse the copy made last time for the same session object, so memoised rows keep skipping it.
    const prev = derived.get(s);
    if (prev && prev.nested === nested && (prev.child_needs ?? null) === cn) return prev;
    const d = { ...s, nested, child_needs: cn };
    derived.set(s, d);
    return d;
  });
  return { sessions, hidden: all.length - sessions.length };
}
const derived = new WeakMap<Session, Session>();

// Keep the previous object when a new payload carries the same content, so selectors on it don't fire.
const sameList = <T>(a: readonly T[], b: readonly T[], eq: (x: T, y: T) => boolean = Object.is) => a.length === b.length && a.every((x, i) => eq(x, b[i]));
const keepList = <T>(prev: T[], next: T[], eq?: (x: T, y: T) => boolean) => (sameList(prev, next, eq) ? prev : next);
const json = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b);
/** Per entry: an unchanged value keeps its old object; nothing changed at all keeps the old record. */
function keepRecord<V>(prev: Record<string | number, V>, next: Record<string | number, V>, eq: (a: V, b: V) => boolean = Object.is) {
  let same = Object.keys(prev).length === Object.keys(next).length;
  for (const k of Object.keys(next)) {
    if (k in prev && eq(prev[k], next[k])) next[k] = prev[k];
    else same = false;
  }
  return same ? prev : next;
}
const sameSince = (a: Since, b: Since) =>
  a.status === b.status && a.current === b.current && a.statusAt === b.statusAt && a.currentAt === b.currentAt && a.observed === b.observed && a.currentObserved === b.currentObserved;

/** Told when a panel's state moves to another key (lib/browser.ts moves its tabs' webviews along). */
const rekeyListeners = new Set<(from: string, to: string) => void>();
export function onPanelRekey(cb: (from: string, to: string) => void): () => void {
  rekeyListeners.add(cb);
  return () => rekeyListeners.delete(cb);
}

/**
 * A new chat's view keeps its right panel under `chat:<id>` until its session exists, then under the session's key.
 * Without moving them, a panel opened before that (the agent's browser on the first prompt, the iPhone) vanished
 * mid-turn and the agent's next tool found no page. Each `[from, to]` moves only when `to` has nothing of its own.
 */
export function movePanels(st: Pick<State, "rightPanel" | "browser" | "lastBrowser" | "device">, moves: [string, string][]): Partial<Pick<State, "rightPanel" | "browser" | "lastBrowser" | "device">> {
  const out: Partial<Pick<State, "rightPanel" | "browser" | "lastBrowser" | "device">> = {};
  for (const field of ["rightPanel", "browser", "lastBrowser", "device"] as const) {
    let rec: Record<string, unknown> = st[field];
    for (const [from, to] of moves) {
      if (!(from in rec) || to in rec) continue;
      rec = { ...rec, [to]: rec[from] };
      delete rec[from];
    }
    if (rec !== st[field]) (out as Record<string, unknown>)[field] = rec;
  }
  return out;
}

export const useStore = create<State>((set, get) => ({
  ready: false,
  loading: false,
  sessions: [],
  allSessions: [],
  hiddenAutomation: 0,
  behind: new Set<string>(),
  setBehind(behind) {
    const { sessions, hidden } = visibleSessions(get().allSessions, get().showAutomation, behind);
    set((st) => ({ behind, sessions: keepList(st.sessions, sessions), hiddenAutomation: hidden }));
  },
  handPanels(from, to) {
    const panels = movePanels(get(), [[from, to]]);
    if (panels.browser?.[to] || panels.lastBrowser?.[to] || panels.rightPanel?.[to]) rekeyListeners.forEach((f) => f(from, to));
    set(panels);
  },
  showAutomation: false,
  setShowAutomation(v) {
    showAutomationSetAt = Date.now();
    const { sessions, hidden } = visibleSessions(get().allSessions, v, get().behind);
    set({ showAutomation: v, sessions, hiddenAutomation: hidden });
    api()
      .setShowAutomation(v)
      .catch((e) => get().toast(`Couldn't save the setting: ${e instanceof Error ? e.message : String(e)}`, "error"));
  },
  pending: [],
  ptys: {},
  ptyOwner: {},
  sessionPty: {},
  exited: {},
  env: null,
  usage: { claude: null, codex: null },
  needsPage: false,
  needsPick: null,
  openNeeds: (pick) => set({ needsPage: true, needsPick: pick ?? null, settings: null, history: null }),
  history: null,
  openHistory: (filters) => set((s) => ({ history: { filters: filters ?? {}, seq: (s.history?.seq ?? 0) + 1 }, settings: null, needsPage: false, palette: false })),
  closeHistory: () => set({ history: null }),
  closeNeeds: () => set({ needsPage: false, needsPick: null }),
  appMode: "code",
  setAppMode: (m) => set((s) => ({ appMode: m, chatModes: withMode(s.chatModes, modeOwner(s), m) })),
  chatModes: readChatModes(),
  setChatAppMode: (chat, m) => set((s) => ({ chatModes: withMode(s.chatModes, { chat, key: s.chatOwner[chat] ?? null, place: null }, m) })),
  settings: null,
  settingsLast: readSettingsLast(),
  openSettings(section) {
    const v = section ?? get().settingsLast;
    if (v !== "usage" && v !== get().settingsLast) {
      try {
        localStorage.setItem("coool.settingsSection", v);
      } catch {}
      set({ settingsLast: v });
    }
    set({ settings: v, needsPage: false, history: null });
  },
  closeSettings: () => set({ settings: null }),
  chatInfos: {},
  chatOwner: {},
  pendingChats: [],
  since: {},
  seen: readSeen(),
  markSeen(key, updated) {
    const { seen } = get();
    if (!isUnseen(seen, key, updated)) return;
    const next: Seen = { ...seen, m: { ...seen.m, [key]: updated } };
    set({ seen: next });
    try {
      localStorage.setItem(SEEN_KEY, JSON.stringify(next));
    } catch {
      /* ignore */
    }
  },
  touchSeen(keys) {
    const { seen, away } = get();
    const now = Date.now();
    let at: Record<string, number> | null = null;
    let gone: Record<string, Away> | null = null;
    for (const k of keys) {
      const last = seen.at?.[k];
      // Back after an absence: remember it for this visit, before the mark moves.
      if (last !== undefined && now - last >= AWAY_GAP_MS) (gone ??= { ...away })[k] = { left: last, back: now };
      if (last === undefined || now - last >= TOUCH_MS) (at ??= { ...seen.at })[k] = now;
    }
    if (!at) return;
    const next: Seen = { ...seen, at };
    set(gone ? { seen: next, away: gone } : { seen: next });
    try {
      localStorage.setItem(SEEN_KEY, JSON.stringify(next));
    } catch {
      /* ignore */
    }
  },
  away: {},
  foldAway: (key) => set((s) => (s.away[key] && !s.away[key].folded ? { away: { ...s.away, [key]: { ...s.away[key], folded: true } } } : s)),
  tabs: [],
  activeTab: null,
  modes: {},
  themePref: readPref(),
  theme: readPref() === "system" ? systemTheme() : (readPref() as "dark" | "light"),
  palette: false,
  sheet: null,
  toasts: [],
  sidebarWidth: readSidebarWidth(layoutMode()),
  collapsed: readCollapsed(),
  revealed: {},
  kidsOpen: {},
  setKidsOpen: (key, open) => set((s) => ({ kidsOpen: { ...s.kidsOpen, [key]: open } })),
  agentFocus: null,
  focusAgent: (id) => set({ agentFocus: { id, at: Date.now() } }),
  rightPanel: {},
  setRightPanel: (key, v) => set((s) => ({ rightPanel: { ...s.rightPanel, [key]: v } })),
  agentsWidth: 340,
  setAgentsWidth: (w) => set({ agentsWidth: Math.round(Math.min(440, Math.max(300, w))) }),
  contextWidth: 420,
  setContextWidth: (w) => set({ contextWidth: Math.round(Math.min(760, Math.max(320, w))) }),
  browser: {},
  openBrowser: (key, page, opts) =>
    set((s) => {
      const cur = s.browser[key] ?? reviveTabs(s.lastBrowser[key]) ?? { tabs: [], active: -1 };
      if (opts?.agent != null && page.kind === "web") {
        if (cur.tabs.length >= 128) return s;
        const tab = { ...webTab(++browserTabIds, page.url), agent: opts.agent };
        const next = agentOpen(cur, tab);
        const show = !cur.tabs.length && !s.rightPanel[key];
        return { browser: { ...s.browser, [key]: next }, rightPanel: show ? { ...s.rightPanel, [key]: "browser" as const } : s.rightPanel };
      }
      const showing = cur.tabs.find((t) => t.id === cur.active);
      let next: BrowserTabs;
      const there = page.kind === "web" && !opts?.fresh ? cur.tabs.find((t) => t.page.kind === "web" && (t.url === page.url || t.page.url === page.url)) : undefined;
      if (there) next = { ...cur, active: there.id };
      else if (page.kind === "web" && !opts?.fresh && showing?.page.kind === "start") next = { ...cur, tabs: cur.tabs.map((t) => (t === showing ? webTab(t.id, page.url) : t)) };
      else {
        const tab = page.kind === "web" ? webTab(++browserTabIds, page.url) : { id: ++browserTabIds, page: { kind: "start" as const } };
        const at = cur.tabs.findIndex((t) => t.id === (opts?.after ?? cur.active));
        const tabs = [...cur.tabs];
        tabs.splice(at < 0 ? tabs.length : at + 1, 0, tab);
        next = { ...cur, tabs, active: tab.id };
      }
      return { browser: { ...s.browser, [key]: next }, rightPanel: { ...s.rightPanel, [key]: "browser" } };
    }),
  navigateBrowserTab: (key, id, url) =>
    set((s) => {
      const cur = s.browser[key];
      if (!cur) return s;
      return { browser: { ...s.browser, [key]: { ...cur, tabs: cur.tabs.map((t) => (t.id === id ? { ...webTab(id, url), agent: t.agent } : t)) } } };
    }),
  selectBrowserTab: (key, id) =>
    set((s) => {
      const cur = s.browser[key];
      if (!cur || cur.active === id || !cur.tabs.some((t) => t.id === id)) return s;
      return { browser: { ...s.browser, [key]: { ...cur, active: id } } };
    }),
  closeBrowserTab: (key, id) => {
    const cur = get().browser[key];
    if (!cur?.tabs.some((t) => t.id === id)) return;
    if (cur.tabs.length <= 1) return get().closeBrowser(key);
    set((s) => {
      const i = cur.tabs.findIndex((t) => t.id === id);
      const tabs = cur.tabs.filter((t) => t.id !== id);
      const active = cur.active === id ? tabs[Math.min(Math.max(i, 0), tabs.length - 1)].id : cur.active;
      return { browser: { ...s.browser, [key]: { ...cur, tabs, active, current: cur.current === id ? undefined : cur.current } } };
    });
  },
  noteBrowserTab: (key, id, url, title) =>
    set((s) => {
      const cur = s.browser[key];
      const t = cur?.tabs.find((x) => x.id === id);
      if (!cur || !t || (t.url === (url || t.url) && t.title === (title || t.title))) return s;
      return { browser: { ...s.browser, [key]: { ...cur, tabs: cur.tabs.map((x) => (x === t ? { ...t, url: url || t.url, title: title || t.title } : x)) } } };
    }),
  closeBrowser: (key) =>
    set((s) => {
      const browser = { ...s.browser };
      const cur = browser[key];
      delete browser[key];
      const lastBrowser = { ...s.lastBrowser };
      // Remembered at where each page had got to.
      if (cur) lastBrowser[key] = { ...cur, current: undefined, tabs: cur.tabs.map((t) => (t.page.kind === "web" ? { ...t, page: { ...t.page, url: t.url || t.page.url } } : t)) };
      return { browser, lastBrowser, rightPanel: { ...s.rightPanel, [key]: "closed" } };
    }),
  restoreBrowser: (key) =>
    set((s) => ({
      browser: { ...s.browser, [key]: reviveTabs(s.lastBrowser[key]) ?? { tabs: [{ id: ++browserTabIds, page: { kind: "start" } }], active: browserTabIds } },
      rightPanel: { ...s.rightPanel, [key]: "browser" },
    })),
  lastBrowser: {},
  browserWidth: clampBrowser(readNum("coool.browserWidth", BROWSER_DEFAULT)),
  setBrowserWidth(w) {
    const v = clampBrowser(w);
    try {
      localStorage.setItem("coool.browserWidth", String(v));
    } catch {}
    set({ browserWidth: v });
  },
  device: {},
  setDevice: (key, udid) => set((s) => (s.device[key]?.udid === udid ? s : { device: { ...s.device, [key]: { udid } } })),
  deviceWidth: clampDevice(readNum("coool.deviceWidth", DEVICE_DEFAULT)),
  setDeviceWidth(w) {
    const v = clampDevice(w);
    try {
      localStorage.setItem("coool.deviceWidth", String(v));
    } catch {}
    set({ deviceWidth: v });
  },
  macWidth: clampMac(readNum("coool.macWidth", MAC_DEFAULT)),
  setMacWidth(w) {
    const v = clampMac(w);
    try {
      localStorage.setItem("coool.macWidth", String(v));
    } catch {}
    set({ macWidth: v });
  },
  view3dWidth: clampView3d(readNum("coool.view3dWidth", VIEW3D_DEFAULT)),
  setView3dWidth(w) {
    const v = clampView3d(w);
    try {
      localStorage.setItem("coool.view3dWidth", String(v));
    } catch {}
    set({ view3dWidth: v });
  },
  changesWidth: clampChanges(readNum("coool.changesWidth", CHANGES_DEFAULT)),
  setChangesWidth(w) {
    const v = clampChanges(w);
    try {
      localStorage.setItem("coool.changesWidth", String(v));
    } catch {}
    set({ changesWidth: v });
  },
  toggleCollapsed(project) {
    const collapsed = { ...get().collapsed };
    if (collapsed[project]) delete collapsed[project];
    else collapsed[project] = true;
    try {
      // Bounded: only the most recent few hundred folders are remembered.
      localStorage.setItem(COLLAPSED_KEY, JSON.stringify(Object.keys(collapsed).slice(-300)));
    } catch {}
    const revealed = { ...get().revealed };
    delete revealed[project];
    set({ collapsed, revealed });
  },
  setRevealed: (project, n) => set((s) => ({ revealed: { ...s.revealed, [project]: Math.max(0, n) } })),
  sidebarOpen: readSidebarOpen(layoutMode()),

  setSnapshot(snap) {
    const st = get();
    markOnce("coool-ready");
    if (!snap.loading) markOnce("coool-loaded");
    const ptyOwner = { ...st.ptyOwner };
    const sessionPty = { ...st.sessionPty };
    for (const s of snap.sessions) {
      if (s.managed !== null) {
        ptyOwner[s.managed] = sessionKey(s);
        sessionPty[sessionKey(s)] = s.managed;
      }
    }
    const ptys: Record<number, PtyInfo> = { ...st.ptys };
    for (const p of snap.ptys ?? []) ptys[p.id] = p;
    const chatOwner = { ...st.chatOwner };
    for (const s of snap.sessions) if (s.chat != null) chatOwner[s.chat] = sessionKey(s);
    const chatInfos: Record<number, ChatInfo> = { ...st.chatInfos };
    for (const c of snap.chats ?? []) chatInfos[c.id] = c;
    const linkedChats = new Set(snap.sessions.map((s) => s.chat).filter((c) => c != null));
    const pendingChats = (snap.chats ?? []).filter((c) => c.running && !linkedChats.has(c.id)).map((c) => c.id);
    // Status / tool change times as observed here (see Since).
    const now = Date.now();
    const since: Record<string, Since> = {};
    const first = !st.ready;
    for (const s of snap.sessions) {
      const k = sessionKey(s);
      const prev = st.since[k];
      if (!prev) {
        // First sight: we don't know when it started; `updated` (last transcript write) is the best guess.
        const guess = Math.min(now, s.updated || now);
        since[k] = { status: s.status, current: s.current, statusAt: guess, currentAt: guess, observed: !first, currentObserved: !first };
      } else {
        const sc = prev.status !== s.status;
        const cc = prev.current !== s.current;
        since[k] = {
          status: s.status,
          current: s.current,
          statusAt: sc ? now : prev.statusAt,
          currentAt: cc || sc ? now : prev.currentAt,
          observed: sc ? true : prev.observed,
          currentObserved: cc || sc ? true : prev.currentObserved,
        };
      }
    }
    // Keep terminal mode as the default for anything coool launched.
    const modes = { ...st.modes };
    for (const [pid, key] of Object.entries(ptyOwner)) {
      const pm = modes[`p:${pid}`];
      if (pm && !modes[`s:${key}`]) modes[`s:${key}`] = pm;
    }
    // A payload built before a local change of the setting still carries the old value.
    const showAutomation = Date.now() - showAutomationSetAt < 3000 ? st.showAutomation : !!snap.show_automation;
    // Ladder helpers (another chat's `spawn`) nest under their caller's session, in the sidebar and the Jobs panel.
    const helpers: Record<number, HelperInfo | null | undefined> = {};
    for (const c of Object.values(chatInfos)) if (c.helper) helpers[c.id] = c.helper;
    const sessionsIn = markHelpers(snap.sessions, helpers, (c) => chatOwner[c]?.split(":").slice(1).join(":") || null);
    const vis = visibleSessions(sessionsIn, showAutomation, st.behind);
    const usage = { claude: snap.usage?.claude ?? null, codex: snap.usage?.codex ?? null };
    const keptPtyOwner = keepRecord(st.ptyOwner, ptyOwner);
    const keptChatOwner = keepRecord(st.chatOwner, chatOwner);
    // A chat that just got its session: its view's panels move from `chat:<id>` to the session's key.
    const moves: [string, string][] = Object.entries(chatOwner)
      .filter(([c, k]) => st.chatOwner[Number(c)] !== k)
      .map(([c, k]) => [`chat:${c}`, k]);
    const panels = movePanels(st, moves);
    // The webviews first, so a panel rendering under the new key finds its tabs' views instead of opening new ones. The 3D
    // panel's page (a `view3d` right panel, nothing in `browser`) goes along too, else its page is closed and made again
    // and announces its selection and pins a second time (the chips just sent come back).
    for (const [from, to] of moves) if (panels.browser?.[to] || panels.lastBrowser?.[to] || panels.rightPanel?.[to]) rekeyListeners.forEach((f) => f(from, to));
    set({
      ...panels,
      ready: true,
      loading: !!snap.loading,
      sessions: keepList(st.sessions, vis.sessions),
      allSessions: keepList(st.allSessions, sessionsIn),
      hiddenAutomation: vis.hidden,
      showAutomation,
      pending: keepList(st.pending, snap.pending),
      ptys: keepRecord(st.ptys, ptys, json),
      ptyOwner: keptPtyOwner,
      sessionPty: keepRecord(st.sessionPty, sessionPty),
      modes: keepRecord(st.modes, modes),
      chatOwner: keptChatOwner,
      chatInfos: keepRecord(st.chatInfos, chatInfos, json),
      pendingChats: keepList(st.pendingChats, pendingChats),
      since: keepRecord(st.since, since, sameSince),
      usage: json(st.usage, usage) ? st.usage : usage,
      tabs: normalizeTabs(st.tabs, keptPtyOwner, keptChatOwner),
    });
  },
  setEnv: (env) => set({ env }),
  markExited: (id) => set((s) => ({ exited: { ...s.exited, [id]: true } })),

  open(t, opts) {
    if (get().settings || get().needsPage || get().history) set({ settings: null, needsPage: false, history: null });
    const { tabs, activeTab } = get();
    let target = t;
    if (t.kind === "pty" && get().ptyOwner[t.id]) target = { kind: "session", key: get().ptyOwner[t.id] };
    if (t.kind === "chat" && get().chatOwner[t.id]) target = { kind: "session", key: get().chatOwner[t.id] };
    if (target.kind === "session") {
      const s = get().sessions.find((x) => sessionKey(x) === (target as { key: string }).key);
      if (s) get().markSeen(sessionKey(s), seenAt(s));
    }
    // Already visible somewhere: go there.
    for (const tab of tabs) {
      const hit = leaves(tab.root).find((l) => sameTarget(l.target, target));
      if (hit) return set({ activeTab: tab.id, tabs: tabs.map((x) => (x.id === tab.id ? { ...x, focus: hit.id } : x)) });
    }
    // An empty pane is waiting for a session: fill it.
    const cur = tabs.find((x) => x.id === activeTab);
    const empty = cur && !opts?.newTab ? leaves(cur.root).find((l) => l.id === cur.focus && !l.target) : undefined;
    if (cur && empty) {
      return set({
        tabs: tabs.map((x) => (x.id === cur.id ? { ...x, root: mapNode(x.root, (l) => (l.id === empty.id ? { ...l, target } : l)) } : x)),
      });
    }
    const leaf: Leaf = { type: "leaf", id: nid("pane"), target };
    const tab: Tab = { id: nid("tab"), root: leaf, focus: leaf.id };
    const i = tabs.findIndex((x) => x.id === activeTab);
    const next = [...tabs];
    next.splice(i < 0 ? next.length : i + 1, 0, tab);
    set({ tabs: next, activeTab: tab.id });
  },
  focusPane: (tab, leaf) =>
    set((s) => {
      const tabs = s.tabs.map((x) => (x.id === tab ? { ...x, focus: leaf } : x));
      if (tab !== s.activeTab || s.appMode !== "code") return { tabs };
      // A press on another pane of a split in Code mode is using that chat there: the canvas mustn't cover the split
      // under the press (the click would be lost).
      const owner = modeOwner({ ...s, tabs });
      return owner.chat !== null && modeOf(s.chatModes, owner) === "design" ? { tabs, chatModes: withMode(s.chatModes, owner, "code") } : { tabs };
    }),
  setPaneTarget: (leafId, t) =>
    set((s) => ({
      tabs: s.tabs.map((x) => ({ ...x, root: mapNode(x.root, (l) => (l.id === leafId ? { ...l, target: t } : l)) })),
    })),
  split(dir) {
    const { tabs, activeTab } = get();
    const tab = tabs.find((x) => x.id === activeTab);
    if (!tab) return get().toast("Open a session first, then split it");
    if (leaves(tab.root).length >= MAX_PANES) return get().toast(`Up to ${MAX_PANES} panes per tab`);
    const fresh: Leaf = { type: "leaf", id: nid("pane"), target: null };
    const root = mapNode(tab.root, (l) => (l.id === tab.focus ? { type: "split", id: nid("split"), dir, a: l, b: fresh, ratio: 0.5 } : l));
    set({ tabs: tabs.map((x) => (x.id === tab.id ? { ...x, root, focus: fresh.id } : x)) });
  },
  closePane(leafId) {
    const { tabs } = get();
    const tab = tabs.find((x) => leaves(x.root).some((l) => l.id === leafId));
    if (!tab) return;
    const root = removeLeaf(tab.root, leafId);
    if (!root) return get().closeTab(tab.id);
    const focus = tab.focus === leafId ? leaves(root)[0].id : tab.focus;
    set({ tabs: tabs.map((x) => (x.id === tab.id ? { ...x, root, focus } : x)) });
  },
  closeTab(id) {
    const { tabs, activeTab } = get();
    const i = tabs.findIndex((x) => x.id === id);
    if (i < 0) return;
    const next = tabs.filter((x) => x.id !== id);
    const act = activeTab === id ? (next[i] ?? next[i - 1] ?? null)?.id ?? null : activeTab;
    set({ tabs: next, activeTab: act });
  },
  closeFocused() {
    const { tabs, activeTab } = get();
    const tab = tabs.find((x) => x.id === activeTab);
    if (!tab) return;
    if (tab.root.type === "split") get().closePane(tab.focus);
    else get().closeTab(tab.id);
  },
  activate: (tab) => set({ activeTab: tab, settings: null, needsPage: false, history: null }),
  activateIndex(i) {
    const { tabs } = get();
    const t = i === 8 ? tabs[tabs.length - 1] : tabs[i];
    if (t) set({ activeTab: t.id, settings: null, needsPage: false, history: null });
  },
  reorder(ids) {
    const by = new Map(get().tabs.map((t) => [t.id, t]));
    set({ tabs: ids.map((id) => by.get(id)!).filter(Boolean) });
  },
  setRatio: (id, r) =>
    set((s) => ({
      tabs: s.tabs.map((t) => {
        const walk = (n: Node): Node => (n.type === "leaf" ? n : n.id === id ? { ...n, ratio: r } : { ...n, a: walk(n.a), b: walk(n.b) });
        return { ...t, root: walk(t.root) };
      }),
    })),
  setMode: (t, m) => set((s) => ({ modes: { ...s.modes, [targetId(t)]: m } })),
  notePty: (key, id) => set((s) => ({ sessionPty: { ...s.sessionPty, [key]: id }, ptyOwner: { ...s.ptyOwner, [id]: key } })),

  setThemePref(p) {
    try {
      if (p === "system") localStorage.removeItem("coool.theme");
      else localStorage.setItem("coool.theme", p);
    } catch {}
    set({ themePref: p, theme: p === "system" ? systemTheme() : p });
  },
  toggleTheme() {
    get().setThemePref(get().theme === "dark" ? "light" : "dark");
  },
  setSystemTheme() {
    if (get().themePref === "system") set({ theme: systemTheme() });
  },
  setPalette: (v) => set({ palette: v }),
  setSheet: (sheet) => set({ sheet }),
  toast(text, tone = "info", opts) {
    const id = ++uid;
    set((s) => ({ toasts: [...s.toasts.slice(-2), { id, text, tone, action: opts?.action }] }));
    setTimeout(() => get().dismissToast(id), opts?.ms ?? (tone === "error" ? 6000 : tone === "done" ? 5000 : 3200));
  },
  dismissToast: (id) => set((s) => ({ toasts: s.toasts.filter((t) => t.id !== id) })),
  toggleSidebar() {
    const v = !get().sidebarOpen;
    try {
      // Remembered per arrangement (lib/layout.ts): hiding it on the portrait screen leaves landscape's as it was.
      localStorage.setItem(sidebarKeys(layoutMode()).open, v ? "1" : "0");
    } catch {}
    set({ sidebarOpen: v });
  },
  sidebarView: readSidebarView(),
  setSidebarView(v) {
    try {
      localStorage.setItem(SIDEBAR_VIEW_KEY, v);
    } catch {}
    set({ sidebarView: v });
  },
  homeProject: null,
  setSidebarWidth(w) {
    const v = Math.round(Math.min(SIDEBAR_MAX, Math.max(SIDEBAR_MIN, w)));
    try {
      localStorage.setItem(sidebarKeys(layoutMode()).width, String(v));
    } catch {}
    set({ sidebarWidth: v });
  },
}));

// Crossing between landscape and portrait swaps in that arrangement's sidebar (open or not, its width).
useLayout.subscribe((s, p) => {
  if (s.mode !== p.mode) useStore.setState({ sidebarOpen: readSidebarOpen(s.mode), sidebarWidth: readSidebarWidth(s.mode) });
});

/** Whose mode the window shows now: the focused pane's (lib/design/chatModes.ts). */
export function modeOwner(st: State): ModeOwner {
  const tab = st.tabs.find((t) => t.id === st.activeTab);
  const leaf = tab && leaves(tab.root).find((l) => l.id === tab.focus);
  if (!leaf) return { chat: null, key: null, place: tab?.id ?? null };
  const r = resolveTarget(leaf.target, st);
  const key = leaf.target?.kind === "session" ? leaf.target.key : r.session ? sessionKey(r.session) : r.chat !== null ? (st.chatOwner[r.chat] ?? null) : null;
  return { chat: r.chat, key, place: `${leaf.id}/${leaf.target ? targetId(leaf.target) : ""}` };
}

/** The chat Design mode shows, or would show: the focused pane's, else another one's in the tab (DesignMode's own rule). */
export function designChat(st: State): number | null {
  const tab = st.tabs.find((t) => t.id === st.activeTab);
  if (!tab) return null;
  return designLeaf(leaves(tab.root).map((l) => ({ id: l.id, chat: resolveTarget(l.target, st).chat })), tab.focus)?.chat ?? null;
}

// Another chat on screen: its own mode (APP_SPEC "Design mode"). In the store's own turn, before React draws, so the
// other chat never shows in the wrong mode for a frame.
useStore.subscribe((s, p) => {
  if (s.chatModes !== p.chatModes && s.chatModes.keys !== p.chatModes.keys) {
    try {
      localStorage.setItem(DESIGN_CHATS_KEY, JSON.stringify(s.chatModes.keys));
    } catch {}
  }
  if (s.tabs === p.tabs && s.activeTab === p.activeTab && s.allSessions === p.allSessions && s.chatOwner === p.chatOwner && s.chatModes === p.chatModes) return;
  const owner = modeOwner(s);
  const chatModes = leaveBare(s.chatOwner === p.chatOwner ? s.chatModes : adoptOwners(s.chatModes, s.chatOwner, p.chatOwner), owner);
  const appMode = modeOf(chatModes, owner);
  if (appMode !== s.appMode || chatModes !== s.chatModes) useStore.setState({ appMode, chatModes });
});

// ---------- derived helpers ----------

export interface Resolved {
  session: Session | null;
  /** PTY id whose terminal belongs to this target (running or exited). */
  pty: number | null;
  /** Launched by coool as a PTY but no transcript yet. */
  starting: PtyInfo | null;
  /** Chat id driving this target, if any. */
  chat: number | null;
  /** Chat started by coool with no session yet. */
  startingChat: ChatInfo | null;
}

const NONE: Resolved = { session: null, pty: null, starting: null, chat: null, startingChat: null };

export function resolveTarget(t: Target | null, st: Pick<State, "allSessions" | "ptyOwner" | "sessionPty" | "ptys" | "chatOwner" | "chatInfos">): Resolved {
  if (!t) return NONE;
  const key = t.kind === "session" ? t.key : t.kind === "pty" ? st.ptyOwner[t.id] : st.chatOwner[t.id];
  if (key) {
    // Every session, so a tab stays open on a run that the setting now hides.
    const session = st.allSessions.find((s) => sessionKey(s) === key) ?? null;
    const pty = session?.managed ?? st.sessionPty[key] ?? (t.kind === "pty" ? t.id : null);
    const chat = session?.chat ?? (t.kind === "chat" ? t.id : null);
    return { session, pty, starting: null, chat, startingChat: null };
  }
  if (t.kind === "pty") return { ...NONE, pty: t.id, starting: st.ptys[t.id] ?? null };
  if (t.kind === "chat") return { ...NONE, chat: t.id, startingChat: st.chatInfos[t.id] ?? null };
  return NONE;
}

/** Panels kept from before (lib/panelKeep.ts): under what is open already, their tabs with numbers of this page. */
export function revivePanels(k: Pick<State, "rightPanel" | "browser" | "lastBrowser" | "device"> & { agentsWidth?: number; contextWidth?: number }) {
  const fresh = (all: Record<string, BrowserTabs>) =>
    Object.fromEntries(
      Object.entries(all).map(([key, b]) => {
        const ids = new Map(b.tabs.map((t) => [t.id, ++browserTabIds]));
        const tabs = b.tabs.map((t) => ({ ...t, id: ids.get(t.id)!, page: t.page.kind === "web" ? { ...t.page, n: ++browserOpens } : t.page }));
        return [key, { tabs, active: ids.get(b.active) ?? tabs[0].id }];
      }),
    );
  const browser = fresh(k.browser);
  const lastBrowser = fresh(k.lastBrowser);
  useStore.setState((s) => ({
    rightPanel: { ...k.rightPanel, ...s.rightPanel },
    browser: { ...browser, ...s.browser },
    lastBrowser: { ...lastBrowser, ...s.lastBrowser },
    device: { ...k.device, ...s.device },
  }));
  if (k.agentsWidth) useStore.getState().setAgentsWidth(k.agentsWidth);
  if (k.contextWidth) useStore.getState().setContextWidth(k.contextWidth);
}
