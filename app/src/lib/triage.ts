// Settle, snooze and archive (APP_SPEC "Sidebar", "Clearing Recent"): the marks per session key, kept in localStorage
// (`coool.triage`, bounded by lib/triageRules.ts `pruneMarks`), the auto-settle setting (`coool.autoSettle`), the
// actions with their Undo toast and undo stack, the places of the store's sessions, and the keys (E settle, H snooze,
// ⌘Z undo outside text fields). The rules themselves are pure: lib/triageRules.ts.

import { offerMenuUndo } from "./menuUndo";
import { useEffect, useMemo } from "react";
import { create } from "zustand";
import { leaves, useStore } from "../store";
import { api } from "./backend";
import { chatNeeds, chatStatus, useChats } from "./chat";
import { useClock } from "./clock";
import { showMenu, type MenuEntry } from "./contextMenu";
import { displayTitle, projectOf } from "./format";
import type { HistoryRow } from "./history";
import { attention, useChatDigest, type Attention, type ChatDigest } from "./live";
import { keysCaptured } from "./macKeys";
import { isTyping } from "./questionKeys";
import {
  AUTO_CHOICES,
  AUTO_DEFAULT,
  placeOf,
  popUndo,
  pruneMarks,
  pushUndo,
  reconcile,
  setMark,
  snoozeChoices,
  snoozeUntil,
  triageItems,
  UNDO_MS,
  untilWords,
  type AutoDays,
  type Facts,
  type Mark,
  type Marks,
  type Place,
  type Snap,
  type SnoozeChoice,
  type UndoEntry,
} from "./triageRules";
import { sessionKey, type Session } from "./types";

export * from "./triageRules";

const KEY = "coool.triage";
const AUTO_KEY = "coool.autoSettle";

function readMarks(): Marks {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) || "null");
    return v && typeof v.marks === "object" && v.marks ? (v.marks as Marks) : {};
  } catch {
    return {};
  }
}
function readAuto(): AutoDays {
  try {
    const raw = localStorage.getItem(AUTO_KEY);
    const v = Number(raw);
    return raw !== null && (AUTO_CHOICES as readonly number[]).includes(v) ? (v as AutoDays) : AUTO_DEFAULT;
  } catch {
    return AUTO_DEFAULT;
  }
}

interface TriageState {
  marks: Marks;
  /** This run only. */
  undo: UndoEntry[];
  auto: AutoDays;
}

export const useTriage = create<TriageState>(() => ({ marks: readMarks(), undo: [], auto: readAuto() }));

function setMarks(marks: Marks) {
  if (marks === useTriage.getState().marks) return;
  useTriage.setState({ marks });
  try {
    localStorage.setItem(KEY, JSON.stringify({ v: 1, marks }));
  } catch {
    /* private mode: lasts for this window */
  }
}

/** Settings > General: auto-settle after 3, 7 or 14 days, or off (0). */
export function setAutoSettle(d: AutoDays) {
  useTriage.setState({ auto: d });
  try {
    localStorage.setItem(AUTO_KEY, String(d));
  } catch {}
}

/** The browser mock's preview: some marks when nothing is stored yet. */
export function seedTriage(marks: Marks) {
  try {
    if (localStorage.getItem(KEY) !== null) return;
  } catch {
    return;
  }
  setMarks(marks);
}

// ---------- what is known about a chat ----------

/** A chat the actions work on: its key, what is known now, and enough to list it later. */
export interface Subject {
  key: string;
  facts: Facts;
  snap: Snap;
  title: string;
}

/** When each coool chat's last turn failed, as one string (cheap to compare): "id=ts,". */
function failedSig(chats: ReturnType<typeof useChats.getState>["chats"]): string {
  let out = "";
  for (const c of Object.values(chats)) {
    for (let i = c.items.length - 1; i >= 0; i--) {
      const it = c.items[i];
      if (it.kind !== "turn") continue;
      if (it.failed) out += `${c.id}=${it.ts},`;
      break;
    }
  }
  return out;
}
const parseFailed = (sig: string) => new Map(sig.split(",").filter(Boolean).map((p) => p.split("=").map(Number) as [number, number]));

export function factsOfSession(s: Session, a: Attention, failed?: ReadonlyMap<number, number>): Facts {
  return { needs: !!a.needs, busy: a.status === "busy", act: s.last_event ?? s.updated, prompt: s.last_prompt ?? null, failedAt: s.chat != null ? (failed?.get(s.chat) ?? null) : null };
}

const snapOf = (s: Session): Snap => ({ t: displayTitle(s), p: projectOf(s) || s.cwd, c: s.cwd, v: s.provider });

export function subjectOfSession(s: Session, a: Attention): Subject {
  return { key: sessionKey(s), facts: factsOfSession(s, a, parseFailed(failedSig(useChats.getState().chats))), snap: snapOf(s), title: displayTitle(s) };
}

export function factsOfRow(r: HistoryRow): Facts {
  return { needs: false, busy: false, act: r.last_ms };
}

export function subjectOfRow(r: HistoryRow): Subject {
  const title = r.title || r.prompt || r.cwd;
  return { key: r.key, facts: factsOfRow(r), snap: { t: title, p: r.project || r.cwd, c: r.cwd, v: r.provider }, title };
}

/** A History-shaped row from a mark's snapshot (a chat in neither the store nor the loaded History rows). */
export function rowOfMark(key: string, m: Mark): HistoryRow {
  const i = key.indexOf(":");
  return {
    key,
    provider: m.snap.v as HistoryRow["provider"],
    id: key.slice(i + 1),
    cwd: m.snap.c,
    project: m.snap.p,
    title: m.snap.t,
    prompt: "",
    model: "",
    where: "coool",
    via: "",
    started_ms: m.act,
    last_ms: m.act,
    prompts: 0,
    compactions: 0,
    edits: 0,
    files: [],
    bytes: 0,
    missing: false,
    archived: false,
    by: "person",
  };
}

/** History rows the Recent view has loaded, by key (so a key alone, from the keyboard, finds its row). */
const rows = new Map<string, HistoryRow>();
export function noteRows(list: HistoryRow[]) {
  rows.clear();
  for (const r of list) rows.set(r.key, r);
}

function digestNow(): ChatDigest {
  const st = useChats.getState();
  const d: ChatDigest = { needs: {}, status: {} };
  for (const c of Object.values(st.chats)) {
    if (!c.ready && !c.items.length) continue;
    d.status[c.id] = !c.running && st.handoff[c.id] ? "idle" : chatStatus(c);
    const n = chatNeeds(c);
    if (n) d.needs[c.id] = n;
  }
  return d;
}

/** The subject for a key: the store's session, else a loaded History row, else its mark's snapshot. */
export function subjectOfKey(key: string): Subject | null {
  const s = useStore.getState().allSessions.find((x) => sessionKey(x) === key);
  if (s) return subjectOfSession(s, attention(s, digestNow()));
  const r = rows.get(key);
  if (r) return subjectOfRow(r);
  const m = useTriage.getState().marks[key];
  return m ? { key, facts: { needs: false, busy: false, act: m.act }, snap: m.snap, title: m.snap.t } : null;
}

export function placeNow(sub: Subject): Place {
  const t = useTriage.getState();
  return placeOf(t.marks[sub.key], sub.facts, Date.now(), t.auto);
}

// ---------- actions ----------

let lastToast: number | null = null;
const short = (t: string) => (t.length > 40 ? `${t.slice(0, 39)}…` : t);

function apply(key: string, next: Mark | null, text: string) {
  const t = useTriage.getState();
  const prev = t.marks[key] ?? null;
  setMarks(setMark(t.marks, key, next));
  useTriage.setState({ undo: pushUndo(useTriage.getState().undo, { key, prev, next }) });
  const st = useStore.getState();
  if (lastToast !== null) st.dismissToast(lastToast);
  st.toast(text, "info", { action: { label: "Undo", run: () => void undoLast() }, ms: UNDO_MS });
  lastToast = useStore.getState().toasts.at(-1)?.id ?? null;
}

const base = (sub: Subject) => ({ at: Date.now(), act: sub.facts.act, prompt: sub.facts.prompt, snap: sub.snap });

/** Done with this chat: it leaves Recent (History keeps it; the Settled line lists it). */
export function settle(sub: Subject) {
  if (sub.facts.needs) return void useStore.getState().toast("It needs you first", "info");
  apply(sub.key, { k: "settled", ...base(sub) }, `Settled “${short(sub.title)}”`);
}

/** Settled and also off the Settled line: only History lists it. */
export function archive(sub: Subject) {
  if (sub.facts.needs) return void useStore.getState().toast("It needs you first", "info");
  apply(sub.key, { k: "archived", ...base(sub) }, `Archived “${short(sub.title)}”`);
}

export function snooze(sub: Subject, c: SnoozeChoice) {
  if (sub.facts.needs) return void useStore.getState().toast("It needs you first", "info");
  const now = Date.now();
  const until = snoozeUntil(c, now);
  apply(sub.key, { k: "snoozed", ...base(sub), until, busy: sub.facts.busy }, `Snoozed ${untilWords(until, now)}`);
}

/** Back in Recent (move back, wake now, unarchive): kept from auto-settling for a while. */
export function bringBack(sub: Subject) {
  apply(sub.key, { k: "back", ...base(sub) }, "Back in Recent");
}

/** Undoes the last settle, snooze or archive of this run. */
export function undoLast(): boolean {
  const t = useTriage.getState();
  const { entry, rest } = popUndo(t.undo, t.marks);
  useTriage.setState({ undo: rest });
  if (!entry) return false;
  setMarks(setMark(useTriage.getState().marks, entry.key, entry.prev));
  if (lastToast !== null) useStore.getState().dismissToast(lastToast);
  lastToast = null;
  return true;
}

/** The settle / snooze / archive items for a chat's right-click menu. */
export function triageMenu(sub: Subject | null): MenuEntry[] {
  if (!sub) return [];
  return triageItems({
    place: placeNow(sub),
    needs: sub.facts.needs,
    now: Date.now(),
    a: { settle: () => settle(sub), archive: () => archive(sub), back: () => bringBack(sub), snooze: (c) => snooze(sub, c) },
  }) as MenuEntry[];
}

/** The snooze choices alone (the H key). */
export function snoozeMenu(sub: Subject): MenuEntry[] {
  return snoozeChoices(Date.now()).map((x) => ({ label: x.label, action: () => snooze(sub, x.c) }));
}

/** Bounds the marks (see `pruneMarks`); the Recent view calls it with what it knows. */
export function pruneTriage(present: (key: string) => boolean, coveredSince: number | null) {
  const t = useTriage.getState();
  setMarks(pruneMarks(t.marks, Date.now(), present, coveredSince));
}

/** Woken marks become "back" marks; holding ones follow their chat. */
export function reconcileTriage(facts: ReadonlyMap<string, Facts>) {
  const t = useTriage.getState();
  setMarks(reconcile(t.marks, facts, Date.now()));
}

// ---------- the store's sessions ----------

/** The current minute (places change with time: snoozes end, auto-settle). */
export const useMinute = () => useClock((now) => Math.floor(now / 60_000));

/**
 * Each top-level store session's place now, plus the facts it was judged on. Also keeps the marks in step with the
 * store (woken marks end), so a settled chat that needs the person comes back wherever it is listed.
 */
export function useStorePlaces(digest: ChatDigest): { places: Map<string, Place>; facts: Map<string, Facts> } {
  const sessions = useStore((s) => s.sessions);
  const marks = useTriage((t) => t.marks);
  const auto = useTriage((t) => t.auto);
  const minute = useMinute();
  const failed = useChats((st) => failedSig(st.chats));
  const out = useMemo(() => {
    const f = parseFailed(failed);
    const facts = new Map<string, Facts>();
    const places = new Map<string, Place>();
    const now = minute * 60_000 + 59_999;
    for (const s of sessions) {
      if (s.nested) continue;
      const key = sessionKey(s);
      const x = factsOfSession(s, attention(s, digest), f);
      facts.set(key, x);
      places.set(key, placeOf(marks[key], x, Math.max(now, Date.now()), auto));
    }
    return { places, facts };
  }, [sessions, marks, auto, minute, failed, digest]);
  useEffect(() => reconcileTriage(out.facts), [out.facts]);
  return out;
}

/** Store session keys the sidebar leaves out (settled, archived, snoozed), as a stable set. */
export function useHiddenKeys(): Set<string> {
  const digest = useChatDigest();
  const { places } = useStorePlaces(digest);
  const sig = useMemo(() => {
    const out: string[] = [];
    for (const [k, p] of places) if (p !== "recent") out.push(k);
    return out.sort().join("\n");
  }, [places]);
  return useMemo(() => new Set(sig ? sig.split("\n") : []), [sig]);
}

// ---------- keys ----------

/** The session in the focused pane of the active tab, if any. */
function openKey(): string | null {
  const st = useStore.getState();
  const tab = st.tabs.find((t) => t.id === st.activeTab);
  if (!tab) return null;
  const leaf = leaves(tab.root).find((l) => l.id === tab.focus);
  return leaf?.target?.kind === "session" ? leaf.target.key : null;
}

/** The chat E and H act on: the focused sidebar row, else the open chat. */
function keyTarget(): string | null {
  const el = document.activeElement;
  const row = el instanceof Element ? el.closest("[data-session-row]") : null;
  return row?.getAttribute("data-session-row") || openKey();
}

const overlayUp = () => {
  const st = useStore.getState();
  return st.settings !== null || st.needsPage || st.history !== null || st.palette || st.sheet !== null;
};

/**
 * E settles and H snoozes (a menu of times) the selected row or the open chat; ⌘Z undoes the last of them. Never
 * while typing in a field (the key is text there), with a device panel holding the keys, or under an overlay.
 */
export function useTriageKeys() {
  useEffect(() => {
    const on = (e: KeyboardEvent) => {
      if (e.defaultPrevented || e.isComposing || e.altKey || keysCaptured(e) || isTyping(document.activeElement as HTMLElement | null) || overlayUp()) return;
      const mod = e.metaKey || e.ctrlKey;
      const k = e.key.toLowerCase();
      if (mod && !e.shiftKey && k === "z") {
        if (!useTriage.getState().undo.length) return;
        e.preventDefault();
        undoLast();
        return;
      }
      if (mod || e.shiftKey || e.repeat || (k !== "e" && k !== "h")) return;
      const key = keyTarget();
      const sub = key ? subjectOfKey(key) : null;
      if (!sub) return;
      e.preventDefault();
      if (k === "e") {
        const p = placeNow(sub);
        if (p === "recent") settle(sub);
        else if (p === "settled" || p === "auto") bringBack(sub);
        else settle(sub);
      } else void showMenu(snoozeMenu(sub));
    };
    window.addEventListener("keydown", on);
    // ⌘Z is the Edit menu's (its key equivalent comes before the page): the menu asks the page, which takes it for the
    // last settle or snooze under the same conditions as the key above, and otherwise hands it back as the native undo
    // (a text field's, in whichever webview has the focus).
    const off = api().onMenuUndo?.(() => {
      const el = document.activeElement as HTMLElement | null;
      if (offerMenuUndo(false)) return;
      if (document.hasFocus() && useTriage.getState().undo.length && !isTyping(el) && !overlayUp()) undoLast();
      else void api().editUndo?.();
    });
    const offRedo = api().onMenuRedo?.(() => {
      if (!offerMenuUndo(true)) void api().editRedo?.();
    });
    return () => {
      window.removeEventListener("keydown", on);
      off?.();
      offRedo?.();
    };
  }, []);
}
